//! What was completed today: the source's own list of completed tasks, which
//! counts what was done anywhere (the web app, the phone), together with the
//! tasks completed from this widget, which also stand in for that list when
//! the source will not give it. Restoring takes a completion back in the source.
//!
//! "Today" is decided by the page, with the same rule as its Today view; this
//! side lists the last day and a half, which holds today in any time zone.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime};

use super::actions::{why, Outcome};
use super::queue::{self, Queued};
use super::{emit, now_ms, sentence, task_data, Auth, Inner, Lane, SyncEngine, Touched, DATA_EVENT};
use crate::source::model::{ApiError, CompletedTask, DueInput, Refusals, Task};
use crate::source::{Change, SourceKind};
use crate::store::ClosedHere;

pub(super) const DONE_EVENT: &str = "done-today";

/// How far back the list reaches. The page keeps what falls on its own
/// today, which began at most a day and an hour (daylight saving) ago.
const LOOK_BACK_MS: u64 = 36 * 60 * 60 * 1000;
/// And how far ahead, for a PC whose clock is a little behind the source's.
const LOOK_AHEAD_MS: u64 = 60 * 60 * 1000;
/// A completion from this widget and one in the source's list are the same one
/// when they are this close in time.
const SAME_COMPLETION_MS: u64 = 10 * 60 * 1000;
/// It is asked again at least this often, for completions the syncs gave no sign of.
pub(super) const MAX_AGE: Duration = Duration::from_secs(10 * 60);

/// What is known about today's completions, kept by each lane.
#[derive(Default)]
pub(super) struct Done {
    /// The source whose completions these are, which the texts name.
    source: SourceKind,
    /// The source's list as last read, and when it was asked for (Unix ms).
    listed: Option<(Vec<CompletedTask>, u64)>,
    /// Why the list could not be read the last time it was asked for.
    problem: Option<Problem>,
    /// Restores on their way: left out of the list until the source has answered.
    restoring: HashSet<String>,
    /// Completions taken back from here, by task id and completion time. They
    /// stay out of the list even while the source's copy of it still has them.
    restored: Vec<(String, u64)>,
    fetching: bool,
    fetched: Option<Instant>,
    /// The list was asked for while it was being read: read it once more.
    again: bool,
    /// A read is waiting to start.
    queued: bool,
}

impl Done {
    pub(super) fn for_source(source: SourceKind) -> Done {
        Done { source, ..Done::default() }
    }

    /// Whether the list is due to be read again by now.
    pub(super) fn is_stale(&self) -> bool {
        self.fetched.is_none_or(|at| at.elapsed() >= MAX_AGE)
    }

    /// The tasks in the source's list of completed ones, as last read.
    pub(super) fn completed(&self) -> impl Iterator<Item = &Task> {
        self.listed.iter().flat_map(|(list, _)| list.iter().map(|each| &each.task))
    }
}

enum Problem {
    /// The source refused, which can be the plan: only what was completed here
    /// can be listed. The text says what the source said.
    Refused(String),
    /// The source could not be reached. The list from before stands, if any.
    Unreachable(String),
}

/// Today's completions, for the page. Mirrors `DoneToday` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoneToday {
    /// Newest first. The page keeps those that fall on its today.
    pub items: Vec<DoneEntry>,
    pub source: DoneSource,
    /// Why the list is not, or not quite, the source's, as a sentence for the user.
    pub problem: Option<String>,
    /// When the source's list was read, if the source could not be reached since (Unix ms).
    pub stale_since: Option<u64>,
    /// False until the source has been asked once: there is no count to show yet.
    pub ready: bool,
    /// The source the list was read for (its lane's): the done history files
    /// it under that one, and the page tells the lists of several sources apart by it.
    pub source_kind: SourceKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DoneSource {
    /// The source's list: what was completed anywhere.
    Source,
    /// Only what was completed from this widget, because the source's list could not be read.
    Widget,
}

/// One completion.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoneEntry {
    /// The task's id and the time it was completed, which tell this completion
    /// from another of the same repeating task.
    pub key: String,
    pub id: String,
    /// The task's name, as the source holds it.
    pub content: String,
    pub project_id: Option<String>,
    /// When it was completed, in Unix milliseconds.
    pub completed_at: u64,
    pub repeats: bool,
    /// Why it cannot be restored from here, as a sentence; `None` when it can.
    pub no_restore: Option<String>,
}

/// How one completion is taken back.
#[derive(Clone, Debug, PartialEq)]
enum Restore {
    /// Completed for good: uncompleted. The task as it was, to show again at once.
    Uncomplete(Task),
    /// A repeating task: back to the date that was done. The task as it was before.
    BackTo(Task),
}

struct Listed {
    entry: DoneEntry,
    restore: Option<Restore>,
}

/// Why an earlier completion of a repeating task cannot be restored from here.
const REPEATS_AGAIN: &str = "It was completed again after this. Only its latest completion can be taken back here.";

/// What the list holds now: the source's, with the completions from here that
/// it does not have yet, or only the completions from here. Those that a
/// restore waiting in the queue takes back (`waiting`: the task's id and,
/// when known, the completion's time) are left out while it waits, and are
/// listed again should it be discarded or dropped.
fn listing(done: &Done, closed_here: &[ClosedHere], open: &HashMap<String, Task>, waiting: &[(String, Option<u64>)], now: u64) -> (DoneToday, Vec<Listed>) {
    let since = now.saturating_sub(LOOK_BACK_MS);
    let refused = matches!(done.problem, Some(Problem::Refused(_)));
    let mut found: Vec<(Task, u64, Option<&ClosedHere>)> = Vec::new();

    match (&done.listed, refused) {
        (Some((list, read_at)), false) => {
            let mut matched: HashSet<usize> = HashSet::new();
            for item in list {
                let Some(at) = item.completed_at else { continue };
                // The completion from here that this is, if it is one: the closest in time.
                let here = closed_here
                    .iter()
                    .enumerate()
                    .filter(|(index, each)| each.task.id == item.task.id && !matched.contains(index) && each.at.abs_diff(at) <= SAME_COMPLETION_MS)
                    .min_by_key(|(_, each)| each.at.abs_diff(at));
                if let Some((index, _)) = here {
                    matched.insert(index);
                }
                found.push((item.task.clone(), at, here.map(|(_, each)| each)));
            }
            // Completed here after the list was read, or not in it yet. One from
            // well before the reading that is not in it was taken back elsewhere.
            for (index, each) in closed_here.iter().enumerate() {
                if !matched.contains(&index) && each.at >= since && each.at + SAME_COMPLETION_MS >= *read_at {
                    found.push((each.task.clone(), each.at, Some(each)));
                }
            }
        }
        _ => {
            for each in closed_here.iter().filter(|each| each.at >= since) {
                found.push((each.task.clone(), each.at, Some(each)));
            }
        }
    }

    let mut listed: Vec<Listed> = Vec::new();
    for (task, at, here) in found {
        let key = format!("{}@{at}", task.id);
        let open_now = open.get(&task.id);
        let repeats = [Some(&task), open_now, here.map(|each| &each.task)]
            .into_iter()
            .flatten()
            .any(|each| each.due.as_ref().is_some_and(|due| due.is_recurring));
        // Open again although it does not repeat: it was brought back elsewhere.
        if !repeats && open_now.is_some() {
            continue;
        }
        let same = |id: &String, when: Option<u64>| *id == task.id && when.is_none_or(|when| when.abs_diff(at) <= SAME_COMPLETION_MS);
        if done.restoring.contains(&key) || done.restored.iter().any(|(id, when)| same(id, Some(*when))) || waiting.iter().any(|(id, when)| same(id, *when)) {
            continue;
        }
        let restore = match (repeats, here) {
            (false, _) => Some(Restore::Uncomplete(here.map_or(task.clone(), |each| each.task.clone()))),
            (true, Some(each)) => Some(Restore::BackTo(each.task.clone())),
            (true, None) => None,
        };
        let no_restore = restore.is_none().then(|| done.source.repeats_elsewhere());
        let entry = DoneEntry { key, id: task.id.clone(), content: task.content.clone(), project_id: task.project_id.clone(), completed_at: at, repeats, no_restore };
        listed.push(Listed { entry, restore });
    }

    listed.sort_by(|a, b| b.entry.completed_at.cmp(&a.entry.completed_at).then_with(|| a.entry.key.cmp(&b.entry.key)));
    // Of a repeating task done more than once, only the latest completion can be taken back.
    let mut latest: HashSet<String> = HashSet::new();
    for each in &mut listed {
        if each.entry.repeats && !latest.insert(each.entry.id.clone()) && each.restore.is_some() {
            each.restore = None;
            each.entry.no_restore = Some(REPEATS_AGAIN.to_string());
        }
    }

    let (source, problem, stale_since) = match (&done.problem, &done.listed) {
        (Some(Problem::Refused(reason)), _) => (DoneSource::Widget, Some(reason.clone()), None),
        (Some(Problem::Unreachable(reason)), Some((_, read_at))) => (DoneSource::Source, Some(reason.clone()), Some(*read_at)),
        (Some(Problem::Unreachable(reason)), None) => (DoneSource::Widget, Some(reason.clone()), None),
        (None, _) => (DoneSource::Source, None, None),
    };
    let ready = done.listed.is_some() || done.problem.is_some();
    let view = DoneToday { items: listed.iter().map(|each| each.entry.clone()).collect(), source, problem, stale_since, ready, source_kind: done.source };
    (view, listed)
}

fn view_of(inner: &Inner, now: u64) -> DoneToday {
    listed_now(inner, now).0
}

fn listed_now(inner: &Inner, now: u64) -> (DoneToday, Vec<Listed>) {
    let waiting = queue::waiting_restores(&inner.queue);
    listing(&inner.done, &inner.snapshot.closed_here, &inner.snapshot.tasks, &waiting, now)
}

/// A completion taken back from here, once the source has it: it stays out
/// of the list, even while the source's copy of the list still has it.
pub(super) fn restored_here(inner: &mut Inner, id: &str, completed_at: u64) {
    inner.done.restored.push((id.to_string(), completed_at));
    inner.snapshot.closed_here.retain(|each| !(each.task.id == id && each.at.abs_diff(completed_at) <= SAME_COMPLETION_MS));
}

/// Why the source's list could not be used, as a sentence for the user.
fn refusal(source: SourceKind, status: u16, message: &str) -> String {
    let said = message.trim().trim_end_matches('.');
    let name = source.name();
    let first = format!("{name} did not give its list of completed tasks ({said}, {status}).");
    // Todoist keeps the list from some of its plans.
    if status == 403 && source == SourceKind::Todoist {
        format!("{first} Some {name} plans do not include it.")
    } else {
        first
    }
}

impl Lane {
    /// What was completed lately, for the page, which keeps today's.
    pub fn done_today(&self) -> DoneToday {
        view_of(&self.lock(), now_ms())
    }

    /// Has the source's list of completed tasks read again, unless it was read
    /// a moment ago, in which case it is read once that moment has passed.
    pub fn refresh_done<R: Runtime>(&self, app: &AppHandle<R>) {
        self.want_done(app);
    }

    /// Tells the pages what was completed lately and then, in the same turn,
    /// the done history (`SyncEngine::on_done_today`), so that both hear the
    /// lists in order and each as it is when its turn comes.
    ///
    /// The locks, in the order they are taken: the turn; the lane's own, let
    /// go before anything is sent; and in the listener the hub's shown set,
    /// let go at once, and the history's. Whoever holds the history's only
    /// writes its file and tells the pages, and asks for none of the others,
    /// so no two of them can wait for each other.
    pub(super) fn publish_done<R: Runtime>(&self, app: &AppHandle<R>) {
        let _order = self.emitting_done.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let list = self.done_today();
        emit(app, DONE_EVENT, &list);
        if let Some(listener) = self.done_listener.get() {
            listener(&list);
        }
    }

    pub(super) fn want_done<R: Runtime>(&self, app: &AppHandle<R>) {
        let gap = self.timings.done_gap;
        let wait = {
            let mut inner = self.lock();
            if inner.token.is_none() || inner.auth != Auth::Ok {
                return;
            }
            let done = &mut inner.done;
            if done.fetching {
                done.again = true;
                return;
            }
            if done.queued {
                return;
            }
            done.queued = true;
            done.fetched.map_or(Duration::ZERO, |at| gap.saturating_sub(at.elapsed()))
        };
        let (app, kind) = (app.clone(), self.kind);
        tauri::async_runtime::spawn(async move {
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            app.state::<SyncEngine>().lane(kind).fetch_done(&app).await;
        });
    }

    async fn fetch_done<R: Runtime>(&self, app: &AppHandle<R>) {
        let session = {
            let mut inner = self.lock();
            inner.done.queued = false;
            let Some(session) = inner.session().filter(|_| inner.auth == Auth::Ok) else {
                return;
            };
            if inner.done.fetching {
                inner.done.again = true;
                return;
            }
            inner.done.fetching = true;
            session
        };
        let now = now_ms();
        let source = self.sources.get(session.kind);
        let answer = source.completed_between(&session.token, now.saturating_sub(LOOK_BACK_MS), now + LOOK_AHEAD_MS).await;

        let rejected = matches!(answer, Err(ApiError::Unauthorized));
        let again = {
            let mut inner = self.lock();
            // Another account or source by now: what was asked is not this one's,
            // and its own `Done` has its own bookkeeping.
            if !inner.holds(&session) {
                return;
            }
            inner.done.fetching = false;
            inner.done.fetched = Some(Instant::now());
            match answer {
                Ok(list) => {
                    inner.done.listed = Some((list, now));
                    inner.done.problem = None;
                }
                Err(ApiError::Rejected { status, message }) => {
                    inner.done.listed = None;
                    inner.done.problem = Some(Problem::Refused(refusal(session.kind, status, &message)));
                }
                Err(error) => {
                    let reason = format!("{}'s list of completed tasks could not be read: {}", session.kind.name(), why(&error, session.kind));
                    inner.done.problem = Some(Problem::Unreachable(reason));
                }
            }
            inner.done.restored.retain(|(_, at)| now.saturating_sub(*at) < LOOK_BACK_MS);
            std::mem::take(&mut inner.done.again)
        };
        if rejected {
            self.token_rejected(app, &session);
        }
        self.publish_done(app);
        if again {
            self.want_done(app);
        }
    }

    /// Takes a completion back: the task shows again at once, and the source
    /// is told. A task completed for good is brought back; a repeating one
    /// completed from here goes back to the date that was done. The error is
    /// a message for the user, and then the task is put back as it was. One
    /// that cannot reach the source for now waits in the queue (`queue`),
    /// shown as restored meanwhile.
    pub async fn restore<R: Runtime>(&self, app: &AppHandle<R>, key: String) -> Result<(), String> {
        let now = now_ms();
        let (session, change, base, show, id, completed_at, seq, data) = {
            let mut inner = self.lock();
            let session = super::actions::connected(&inner)?;
            let (_, listed) = listed_now(&inner, now);
            let found = listed.into_iter().find(|each| each.entry.key == key).ok_or("That task is no longer among the ones completed lately.")?;
            let Some(restore) = found.restore else {
                return Err(found.entry.no_restore.unwrap_or_else(|| session.kind.repeats_elsewhere()));
            };
            // Behind changes already waiting, it waits too; the queue shows it.
            let waiting = !inner.queue.is_empty();
            // Its place in the order, taken now: the moment the user made it.
            let seq = inner.reserve(1);
            let (change, base, show) = match restore {
                Restore::Uncomplete(mut task) => {
                    task.checked = false;
                    task.is_deleted = false;
                    if !waiting && !inner.snapshot.tasks.contains_key(&task.id) {
                        inner.snapshot.tasks.insert(task.id.clone(), task.clone());
                        inner.previewed(seq, Vec::new(), Some(task.clone()));
                    }
                    (Change::uncomplete(&task.id), None, Some(task))
                }
                Restore::BackTo(before) => {
                    let due = before.due.as_ref().map(DueInput::from_due).ok_or("The date that was done is not known.")?;
                    let base = queue::shown_task(&inner, &before.id);
                    if let Some(current) = inner.snapshot.tasks.get(&before.id).cloned().filter(|_| !waiting) {
                        let mut back = current.clone();
                        back.due = before.due.clone();
                        inner.snapshot.tasks.insert(back.id.clone(), back.clone());
                        inner.previewed(seq, vec![(current, back)], None);
                    }
                    (Change::uncomplete_occurrence(&before.id, &due), base, None)
                }
            };
            let (id, completed_at) = (found.entry.id, found.entry.completed_at);
            if waiting {
                // Out of the list while it waits: the queue says which completion it takes back.
                let item = Queued::change(change, base, show, now).ordered(seq).restoring(completed_at);
                Lane::enqueue(&mut inner, vec![item], None);
                let data = task_data(&inner);
                drop(inner);
                self.publish_done(app);
                self.queued(app, data);
                return Ok(());
            }
            inner.done.restoring.insert(key.clone());
            (session, change, base, show, id, completed_at, seq, task_data(&inner))
        };
        emit(app, DATA_EVENT, data);
        self.publish_done(app);

        let settle = |inner: &mut Inner, refused: &Refusals, mentioned: &HashSet<String>| {
            let mut touched = Touched::default();
            inner.done.restoring.remove(&key);
            if refused.contains_key(change.id()) {
                inner.take_back(seq, mentioned);
            } else {
                inner.landed(seq);
                restored_here(inner, &id, completed_at);
                if !mentioned.contains(&id) {
                    // What it shows is a guess until a sync brings the real thing.
                    touched.stale = true;
                }
            }
            touched
        };
        // Should it not get through for now, or should changes made before it
        // wait to be sent by then, it joins the queue, which shows the restore.
        let wait = |inner: &mut Inner, error: Option<&ApiError>| {
            inner.done.restoring.remove(&key);
            // The snapshot goes back to what the source said.
            inner.take_back(seq, &HashSet::new());
            let mut item = Queued::change(change.clone(), base.clone(), show.clone(), now).ordered(seq).restoring(completed_at);
            if let Some(error) = error {
                item.failed(sentence(&error.describe(session.kind)), now_ms());
                inner.queue_blocked = true;
            }
            Lane::enqueue(inner, vec![item], error);
        };
        let outcome = self.run_direct(app, &session, std::slice::from_ref(&change), settle, wait).await;
        let result = match outcome {
            Ok(Outcome::Answered(refused)) => match refused.get(change.id()) {
                None => Ok(()),
                Some(reason) => Err(format!("Not restored. {}", sentence(reason))),
            },
            Ok(Outcome::Waiting { tried }) => {
                self.after_waiting(app, tried);
                Ok(())
            }
            Err(error) => {
                let data = {
                    let mut inner = self.lock();
                    if inner.holds(&session) {
                        inner.done.restoring.remove(&key);
                        inner.take_back(seq, &HashSet::new()).then(|| task_data(&inner))
                    } else {
                        None
                    }
                };
                if let Some(data) = data {
                    emit(app, DATA_EVENT, data);
                }
                Err(format!("Not restored. {}", self.why_for(&session, &error)))
            }
        };
        self.publish_done(app);
        if result.is_ok() {
            self.want_done(app);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const HOUR: u64 = 60 * 60 * 1000;
    const NOW: u64 = 1_762_855_200_000;

    fn task(value: Value) -> Task {
        serde_json::from_value(value).unwrap()
    }

    fn completed(id: &str, at: u64, extra: Value) -> CompletedTask {
        let mut value = json!({ "id": id, "content": format!("task {id}"), "project_id": "home" });
        if let (Some(object), Some(more)) = (value.as_object_mut(), extra.as_object()) {
            object.extend(more.clone());
        }
        CompletedTask { task: task(value), completed_at: Some(at) }
    }

    fn here(id: &str, at: u64, extra: Value) -> ClosedHere {
        ClosedHere { task: completed(id, at, extra).task, at }
    }

    fn listed(done: &Done, closed: &[ClosedHere], open: &[Task]) -> DoneToday {
        let open: HashMap<String, Task> = open.iter().map(|each| (each.id.clone(), each.clone())).collect();
        listing(done, closed, &open, &[], NOW).0
    }

    fn ids(view: &DoneToday) -> Vec<&str> {
        view.items.iter().map(|each| each.id.as_str()).collect()
    }

    #[test]
    fn todoist_s_list_comes_first_and_the_completions_from_here_fill_in() {
        let done = Done {
            listed: Some((vec![completed("a", NOW - 2 * HOUR, json!({})), completed("b", NOW - HOUR, json!({}))], NOW - 30 * 60 * 1000)),
            ..Done::default()
        };
        // "b" was completed here too, a few seconds apart from Todoist's time;
        // "c" was completed here after the list was read.
        let closed = [here("b", NOW - HOUR + 3_000, json!({})), here("c", NOW - 60_000, json!({}))];
        let view = listed(&done, &closed, &[]);
        assert_eq!(ids(&view), ["c", "b", "a"]);
        assert_eq!(view.source, DoneSource::Source);
        assert!(view.ready && view.problem.is_none());
        // Each is told from the others by its task and its time.
        assert_eq!(view.items[2].key, format!("a@{}", NOW - 2 * HOUR));
        assert!(view.items.iter().all(|each| each.no_restore.is_none()));
    }

    #[test]
    fn a_completion_from_here_that_todoist_no_longer_lists_was_taken_back_elsewhere() {
        let done = Done { listed: Some((vec![], NOW - 60_000)), ..Done::default() };
        let closed = [here("gone", NOW - 3 * HOUR, json!({}))];
        assert!(listed(&done, &closed, &[]).items.is_empty());
    }

    #[test]
    fn without_todoist_s_list_only_the_completions_from_here_are_listed_and_it_says_why() {
        let done = Done { problem: Some(Problem::Refused(refusal(SourceKind::Todoist, 403, "Forbidden"))), ..Done::default() };
        let closed = [here("a", NOW - HOUR, json!({})), here("old", NOW - 40 * HOUR, json!({}))];
        let view = listed(&done, &closed, &[]);
        assert_eq!(ids(&view), ["a"]);
        assert_eq!(view.source, DoneSource::Widget);
        let problem = view.problem.unwrap();
        assert!(problem.contains("403") && problem.contains("plans"), "{problem}");
        assert!(view.ready);
        // Before Todoist has been asked at all there is no count to show.
        assert!(!listed(&Done::default(), &closed, &[]).ready);
    }

    #[test]
    fn when_todoist_cannot_be_reached_the_last_list_stands_and_says_how_old_it_is() {
        let done = Done {
            listed: Some((vec![completed("a", NOW - HOUR, json!({}))], NOW - 20 * 60 * 1000)),
            problem: Some(Problem::Unreachable("Todoist could not be reached.".into())),
            ..Done::default()
        };
        let view = listed(&done, &[], &[]);
        assert_eq!(ids(&view), ["a"]);
        assert_eq!(view.source, DoneSource::Source);
        assert_eq!(view.stale_since, Some(NOW - 20 * 60 * 1000));
        // With nothing read before, only what was done here.
        let never = Done { problem: Some(Problem::Unreachable("Todoist could not be reached.".into())), ..Done::default() };
        assert_eq!(listed(&never, &[here("b", NOW - HOUR, json!({}))], &[]).source, DoneSource::Widget);
    }

    #[test]
    fn a_task_completed_for_good_can_be_restored_and_one_open_again_is_left_out() {
        let done = Done { listed: Some((vec![completed("a", NOW - HOUR, json!({})), completed("b", NOW - HOUR, json!({}))], NOW)), ..Done::default() };
        let open_again = task(json!({ "id": "b", "content": "task b", "project_id": "home" }));
        let open: HashMap<String, Task> = HashMap::from([("b".to_string(), open_again)]);
        let (view, listed) = listing(&done, &[], &open, &[], NOW);
        assert_eq!(ids(&view), ["a"]);
        assert!(matches!(&listed[0].restore, Some(Restore::Uncomplete(task)) if task.id == "a"));
    }

    #[test]
    fn a_repeating_task_goes_back_to_the_date_that_was_done_only_when_it_was_done_here() {
        let every_day = |date: &str| json!({ "due": { "date": date, "string": "every day", "is_recurring": true } });
        let done = Done {
            listed: Some((vec![completed("here", NOW - HOUR, every_day("2026-11-12")), completed("phone", NOW - HOUR, every_day("2026-11-12"))], NOW)),
            ..Done::default()
        };
        // The widget remembers the date it was done for; the phone's completion has no such record.
        let closed = [here("here", NOW - HOUR + 2_000, every_day("2026-11-11"))];
        let open = [
            task(json!({ "id": "here", "content": "task here", "due": { "date": "2026-11-12", "string": "every day", "is_recurring": true } })),
            task(json!({ "id": "phone", "content": "task phone", "due": { "date": "2026-11-12", "string": "every day", "is_recurring": true } })),
        ];
        let open: HashMap<String, Task> = open.iter().map(|each| (each.id.clone(), each.clone())).collect();
        let (view, listed) = listing(&done, &closed, &open, &[], NOW);
        let by_id = |id: &str| listed.iter().find(|each| each.entry.id == id).unwrap();
        assert!(matches!(&by_id("here").restore, Some(Restore::BackTo(task)) if task.due.as_ref().unwrap().date == "2026-11-11"));
        assert!(by_id("here").entry.repeats);
        assert_eq!(by_id("phone").restore, None);
        assert_eq!(by_id("phone").entry.no_restore.as_deref(), Some(SourceKind::Todoist.repeats_elsewhere().as_str()));
        assert_eq!(view.items.len(), 2);
    }

    #[test]
    fn of_a_repeating_task_done_twice_only_the_latest_completion_can_be_taken_back() {
        let hourly = |date: &str| json!({ "due": { "date": date, "string": "every hour", "is_recurring": true } });
        let closed = [here("h", NOW - 2 * HOUR, hourly("2026-11-11T08:00:00")), here("h", NOW - HOUR, hourly("2026-11-11T09:00:00"))];
        let done = Done { problem: Some(Problem::Refused(refusal(SourceKind::Todoist, 403, "Forbidden"))), ..Done::default() };
        let (view, listed) = listing(&done, &closed, &HashMap::new(), &[], NOW);
        assert_eq!(view.items.len(), 2);
        assert!(matches!(&listed[0].restore, Some(Restore::BackTo(task)) if task.due.as_ref().unwrap().date == "2026-11-11T09:00:00"));
        assert_eq!(listed[1].restore, None);
        assert_eq!(listed[1].entry.no_restore.as_deref(), Some(REPEATS_AGAIN));
    }

    #[test]
    fn what_is_being_restored_or_was_restored_from_here_is_left_out() {
        let mut done = Done { listed: Some((vec![completed("a", NOW - HOUR, json!({})), completed("b", NOW - 2 * HOUR, json!({}))], NOW)), ..Done::default() };
        done.restoring.insert(format!("a@{}", NOW - HOUR));
        // Todoist's copy of the list can still hold one taken back a moment ago.
        done.restored.push(("b".to_string(), NOW - 2 * HOUR + 1_000));
        assert!(listed(&done, &[], &[]).items.is_empty());
    }

    #[test]
    fn what_a_restore_showed_is_taken_back_only_while_it_is_still_on_show() {
        let mut inner = Inner::new(Some("token".into()), crate::store::Snapshot::default(), None);
        let back = task(json!({ "id": "a", "content": "task a" }));
        inner.snapshot.tasks.insert("a".into(), back.clone());
        inner.previewed(1, Vec::new(), Some(back.clone()));
        // The answer described the task: it holds the truth.
        assert!(!inner.take_back(1, &HashSet::from(["a".to_string()])));
        assert!(inner.snapshot.tasks.contains_key("a"));
        inner.previewed(2, Vec::new(), Some(back.clone()));
        assert!(inner.take_back(2, &HashSet::new()));
        assert!(inner.snapshot.tasks.is_empty());
        // Taken back once only.
        assert!(!inner.take_back(2, &HashSet::new()));

        let (before, after) = (task(json!({ "id": "r", "content": "r", "due": { "date": "2026-11-12", "string": "every day", "is_recurring": true } })), task(json!({ "id": "r", "content": "r", "due": { "date": "2026-11-11", "string": "every day", "is_recurring": true } })));
        inner.snapshot.tasks.insert("r".into(), after.clone());
        inner.previewed(3, vec![(before.clone(), after)], None);
        assert!(inner.take_back(3, &HashSet::new()));
        assert_eq!(inner.snapshot.tasks["r"], before);

        // A task put back that a later change on its way has edited goes too:
        // that change was made on top of the restore, which the queue shows.
        inner.snapshot.tasks.insert("a".into(), back.clone());
        inner.previewed(4, Vec::new(), Some(back.clone()));
        let mut renamed = back.clone();
        renamed.content = "task a, renamed".into();
        inner.snapshot.tasks.insert("a".into(), renamed.clone());
        inner.previewed(5, vec![(back, renamed)], None);
        assert!(inner.take_back(4, &HashSet::new()));
        assert!(!inner.snapshot.tasks.contains_key("a"));
        assert!(!inner.take_back(5, &HashSet::new()));
    }

    #[test]
    fn a_completion_a_waiting_restore_takes_back_is_left_out_until_that_restore_is_gone() {
        let done = Done { listed: Some((vec![completed("a", NOW - HOUR, json!({})), completed("b", NOW - 2 * HOUR, json!({}))], NOW)), ..Done::default() };
        let open = HashMap::new();
        let waiting = [("a".to_string(), Some(NOW - HOUR + 2_000))];
        assert_eq!(ids(&listing(&done, &[], &open, &waiting, NOW).0), ["b"]);
        // Another completion of the same task, long before, is not the one it takes back.
        let other = [("a".to_string(), Some(NOW - 30 * HOUR))];
        assert_eq!(ids(&listing(&done, &[], &open, &other, NOW).0), ["a", "b"]);
        // One from a file that did not keep the time takes back the task's completion.
        let untimed = [("b".to_string(), None)];
        assert_eq!(ids(&listing(&done, &[], &open, &untimed, NOW).0), ["a"]);
        // Discarded or dropped: listed again, and it can be restored.
        let (view, listed) = listing(&done, &[], &open, &[], NOW);
        assert_eq!(ids(&view), ["a", "b"]);
        assert!(listed.iter().all(|each| each.restore.is_some()));
    }

    #[test]
    fn the_texts_name_the_source_and_todoist_s_are_as_they_were() {
        assert_eq!(
            SourceKind::Todoist.repeats_elsewhere(),
            "It repeats, and it was completed outside this widget, so the date that was done is not known here. Restore it in Todoist."
        );
        for (source, name) in [(SourceKind::Notion, "Notion"), (SourceKind::GoogleTasks, "Google Tasks"), (SourceKind::MicrosoftTodo, "Microsoft To Do")] {
            assert_eq!(source.repeats_elsewhere(), SourceKind::Todoist.repeats_elsewhere().replace("Todoist", name));
        }
        // Notes are no app, and the widget may have completed it itself, before another folder was chosen.
        assert_eq!(SourceKind::Markdown.repeats_elsewhere(), "It repeats, and which date was done is not known here. Take it back in the note itself.");
        assert_eq!(
            refusal(SourceKind::Todoist, 403, "Forbidden."),
            "Todoist did not give its list of completed tasks (Forbidden, 403). Some Todoist plans do not include it."
        );
        assert_eq!(refusal(SourceKind::Todoist, 400, "Bad request"), "Todoist did not give its list of completed tasks (Bad request, 400).");
        // The plans are Todoist's.
        assert_eq!(refusal(SourceKind::Notion, 403, "Forbidden"), "Notion did not give its list of completed tasks (Forbidden, 403).");
        // The page reads "source" for a list the service gave.
        assert_eq!(serde_json::to_value(DoneSource::Source).unwrap(), "source");
        assert_eq!(serde_json::to_value(DoneSource::Widget).unwrap(), "widget");
        // A done list of another source names it, or says it in the source's own words.
        let every_day = json!({ "due": { "date": "2026-11-12", "string": "every day", "is_recurring": true } });
        for (source, ending) in [(SourceKind::Notion, "Restore it in Notion."), (SourceKind::Markdown, "Take it back in the note itself.")] {
            let elsewhere = Done { listed: Some((vec![completed("r", NOW - HOUR, every_day.clone())], NOW)), ..Done::for_source(source) };
            let view = listed(&elsewhere, &[], &[]);
            assert!(view.items[0].no_restore.as_deref().unwrap().ends_with(ending));
        }
    }
}
