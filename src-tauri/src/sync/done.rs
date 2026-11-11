//! What was completed today: Todoist's own list of completed tasks, which
//! counts what was done anywhere (the web app, the phone), together with the
//! tasks completed from this widget, which also stand in for that list when
//! Todoist will not give it. Restoring takes a completion back in Todoist.
//!
//! "Today" is decided by the page, with the same rule as its Today view; this
//! side lists the last day and a half, which holds today in any time zone.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager};

use super::actions::why;
use super::{emit, now_ms, sentence, task_data, Auth, Inner, SyncEngine, Touched, DATA_EVENT};
use crate::store::{ClosedHere, Snapshot};
use crate::todoist::{ApiError, Command, CompletedTask, DueInput, Refusals, Task};

pub(super) const DONE_EVENT: &str = "done-today";

/// How far back the list reaches. The page keeps what falls on its own
/// today, which began at most a day and an hour (daylight saving) ago.
const LOOK_BACK_MS: u64 = 36 * 60 * 60 * 1000;
/// And how far ahead, for a PC whose clock is a little behind Todoist's.
const LOOK_AHEAD_MS: u64 = 60 * 60 * 1000;
/// A completion from this widget and one in Todoist's list are the same one
/// when they are this close in time.
const SAME_COMPLETION_MS: u64 = 10 * 60 * 1000;
/// Todoist is not asked for the list more often than this.
const MIN_GAP: Duration = Duration::from_secs(15);
/// It is asked again at least this often, for completions the syncs gave no sign of.
pub(super) const MAX_AGE: Duration = Duration::from_secs(10 * 60);

/// What is known about today's completions, kept by the sync engine.
#[derive(Default)]
pub(super) struct Done {
    /// Todoist's list as last read, and when it was asked for (Unix ms).
    listed: Option<(Vec<CompletedTask>, u64)>,
    /// Why the list could not be read the last time it was asked for.
    problem: Option<Problem>,
    /// Restores on their way: left out of the list until Todoist has answered.
    restoring: HashSet<String>,
    /// Completions taken back from here, by task id and completion time. They
    /// stay out of the list even while Todoist's copy of it still has them.
    restored: Vec<(String, u64)>,
    fetching: bool,
    fetched: Option<Instant>,
    /// The list was asked for while it was being read: read it once more.
    again: bool,
    /// A read is waiting to start.
    queued: bool,
}

impl Done {
    /// Whether the list is due to be read again by now.
    pub(super) fn is_stale(&self) -> bool {
        self.fetched.is_none_or(|at| at.elapsed() >= MAX_AGE)
    }
}

enum Problem {
    /// Todoist refused, which can be the plan: only what was completed here
    /// can be listed. The text says what Todoist said.
    Refused(String),
    /// Todoist could not be reached. The list from before stands, if any.
    Unreachable(String),
}

/// Today's completions, for the page. Mirrors `DoneToday` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoneToday {
    /// Newest first. The page keeps those that fall on its today.
    pub items: Vec<DoneEntry>,
    pub source: DoneSource,
    /// Why the list is not, or not quite, Todoist's, as a sentence for the user.
    pub problem: Option<String>,
    /// When Todoist's list was read, if Todoist could not be reached since (Unix ms).
    pub stale_since: Option<u64>,
    /// False until Todoist has been asked once: there is no count to show yet.
    pub ready: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DoneSource {
    /// Todoist's list: what was completed anywhere.
    Todoist,
    /// Only what was completed from this widget, because Todoist's list could not be read.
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
    /// The task's name, as Todoist holds it.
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
    /// Completed for good: `item_uncomplete`. The task as it was, to show again at once.
    Uncomplete(Task),
    /// A repeating task: back to the date that was done. The task as it was before.
    BackTo(Task),
}

struct Listed {
    entry: DoneEntry,
    restore: Option<Restore>,
}

const REPEATS_ELSEWHERE: &str =
    "It repeats, and it was completed outside this widget, so the date that was done is not known here. Restore it in Todoist.";
const REPEATS_AGAIN: &str = "It was completed again after this. Only its latest completion can be taken back here.";

/// What the list holds now: Todoist's, with the completions from here that it
/// does not have yet, or only the completions from here.
fn listing(done: &Done, closed_here: &[ClosedHere], open: &HashMap<String, Task>, now: u64) -> (DoneToday, Vec<Listed>) {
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
        if done.restoring.contains(&key) || done.restored.iter().any(|(id, when)| *id == task.id && when.abs_diff(at) <= SAME_COMPLETION_MS) {
            continue;
        }
        let restore = match (repeats, here) {
            (false, _) => Some(Restore::Uncomplete(here.map_or(task.clone(), |each| each.task.clone()))),
            (true, Some(each)) => Some(Restore::BackTo(each.task.clone())),
            (true, None) => None,
        };
        let no_restore = restore.is_none().then(|| REPEATS_ELSEWHERE.to_string());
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
        (Some(Problem::Unreachable(reason)), Some((_, read_at))) => (DoneSource::Todoist, Some(reason.clone()), Some(*read_at)),
        (Some(Problem::Unreachable(reason)), None) => (DoneSource::Widget, Some(reason.clone()), None),
        (None, _) => (DoneSource::Todoist, None, None),
    };
    let ready = done.listed.is_some() || done.problem.is_some();
    let view = DoneToday { items: listed.iter().map(|each| each.entry.clone()).collect(), source, problem, stale_since, ready };
    (view, listed)
}

fn view_of(inner: &Inner, now: u64) -> DoneToday {
    listing(&inner.done, &inner.snapshot.closed_here, &inner.snapshot.tasks, now).0
}

/// What a restore showed before Todoist answered, to take back if it does not go through.
enum Shown {
    /// The task was not among the open ones and was put back in.
    Inserted(Task),
    /// The task's date was put back: as it was, and as it shows.
    Changed(Task, Task),
}

/// Takes back what `restore` showed, unless the answer already describes the
/// task or it has changed since. Returns whether anything changed.
fn unshow(snapshot: &mut Snapshot, shown: &Option<Shown>, except: &HashSet<String>) -> bool {
    match shown {
        Some(Shown::Inserted(task)) if !except.contains(&task.id) && snapshot.tasks.get(&task.id) == Some(task) => {
            snapshot.tasks.remove(&task.id);
            true
        }
        Some(Shown::Changed(before, after)) if !except.contains(&before.id) && snapshot.tasks.get(&before.id) == Some(after) => {
            snapshot.tasks.insert(before.id.clone(), before.clone());
            true
        }
        _ => false,
    }
}

/// Why Todoist's list could not be used, as a sentence for the user.
fn refusal(status: u16, message: &str) -> String {
    let said = message.trim().trim_end_matches('.');
    let first = format!("Todoist did not give its list of completed tasks ({said}, {status}).");
    if status == 403 {
        format!("{first} Some Todoist plans do not include it.")
    } else {
        first
    }
}

impl SyncEngine {
    /// What was completed lately, for the page, which keeps today's.
    pub fn done_today(&self) -> DoneToday {
        view_of(&self.lock(), now_ms())
    }

    /// Has Todoist's list of completed tasks read again, unless it was read a
    /// moment ago, in which case it is read once that moment has passed.
    pub fn refresh_done(&self, app: &AppHandle) {
        self.want_done(app);
    }

    pub(super) fn want_done(&self, app: &AppHandle) {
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
            done.fetched.map_or(Duration::ZERO, |at| MIN_GAP.saturating_sub(at.elapsed()))
        };
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            app.state::<SyncEngine>().fetch_done(&app).await;
        });
    }

    async fn fetch_done(&self, app: &AppHandle) {
        let token = {
            let mut inner = self.lock();
            inner.done.queued = false;
            let Some(token) = inner.token.clone().filter(|_| inner.auth == Auth::Ok) else {
                return;
            };
            if inner.done.fetching {
                inner.done.again = true;
                return;
            }
            inner.done.fetching = true;
            token
        };
        let now = now_ms();
        let answer = self.client.completed_between(&token, now.saturating_sub(LOOK_BACK_MS), now + LOOK_AHEAD_MS).await;

        let rejected = matches!(answer, Err(ApiError::Unauthorized));
        let (view, again) = {
            let mut inner = self.lock();
            inner.done.fetching = false;
            inner.done.fetched = Some(Instant::now());
            // Another account by now: what was asked is not this one's.
            if inner.token.as_deref() != Some(token.as_str()) {
                return;
            }
            match answer {
                Ok(list) => {
                    inner.done.listed = Some((list, now));
                    inner.done.problem = None;
                }
                Err(ApiError::Rejected { status, message }) => {
                    inner.done.listed = None;
                    inner.done.problem = Some(Problem::Refused(refusal(status, &message)));
                }
                Err(error) => {
                    let reason = format!("Todoist's list of completed tasks could not be read: {}", why(&error));
                    inner.done.problem = Some(Problem::Unreachable(reason));
                }
            }
            inner.done.restored.retain(|(_, at)| now.saturating_sub(*at) < LOOK_BACK_MS);
            (view_of(&inner, now), std::mem::take(&mut inner.done.again))
        };
        if rejected {
            self.token_rejected(app, &token);
        }
        emit(app, DONE_EVENT, view);
        if again {
            self.want_done(app);
        }
    }

    /// Takes a completion back: the task shows again at once, and Todoist is
    /// told. A task completed for good is brought back (`item_uncomplete`); a
    /// repeating one completed from here goes back to the date that was done.
    /// The error is a message for the user, and then the task is put back as
    /// it was.
    pub async fn restore(&self, app: &AppHandle, key: String) -> Result<(), String> {
        let now = now_ms();
        let (command, shown, id, completed_at, data, view) = {
            let mut inner = self.lock();
            super::actions::connected(&inner)?;
            let (_, listed) = listing(&inner.done, &inner.snapshot.closed_here, &inner.snapshot.tasks, now);
            let found = listed.into_iter().find(|each| each.entry.key == key).ok_or("That task is no longer among the ones completed lately.")?;
            let Some(restore) = found.restore else {
                return Err(found.entry.no_restore.unwrap_or_else(|| REPEATS_ELSEWHERE.to_string()));
            };
            let (command, shown) = match restore {
                Restore::Uncomplete(mut task) => {
                    task.checked = false;
                    task.is_deleted = false;
                    let shown = (!inner.snapshot.tasks.contains_key(&task.id)).then(|| {
                        inner.snapshot.tasks.insert(task.id.clone(), task.clone());
                        Shown::Inserted(task.clone())
                    });
                    (Command::uncomplete(&task.id), shown)
                }
                Restore::BackTo(before) => {
                    let due = before.due.as_ref().map(DueInput::from_due).ok_or("The date that was done is not known.")?;
                    let shown = inner.snapshot.tasks.get(&before.id).cloned().map(|current| {
                        let mut back = current.clone();
                        back.due = before.due.clone();
                        inner.snapshot.tasks.insert(back.id.clone(), back.clone());
                        Shown::Changed(current, back)
                    });
                    (Command::uncomplete_occurrence(&before.id, &due), shown)
                }
            };
            inner.done.restoring.insert(key.clone());
            (command, shown, found.entry.id, found.entry.completed_at, task_data(&inner), view_of(&inner, now))
        };
        emit(app, DATA_EVENT, data);
        emit(app, DONE_EVENT, view);

        let settle = |inner: &mut Inner, refused: &Refusals, mentioned: &HashSet<String>| {
            let mut touched = Touched::default();
            inner.done.restoring.remove(&key);
            if refused.contains_key(command.id()) {
                unshow(&mut inner.snapshot, &shown, mentioned);
            } else {
                inner.done.restored.push((id.clone(), completed_at));
                inner.snapshot.closed_here.retain(|each| !(each.task.id == id && each.at.abs_diff(completed_at) <= SAME_COMPLETION_MS));
                if !mentioned.contains(&id) {
                    // What it shows is a guess until a sync brings the real thing.
                    touched.stale = true;
                }
            }
            touched
        };
        let outcome = self.run(app, std::slice::from_ref(&command), settle).await;
        let result = match outcome {
            Ok(refused) => match refused.get(command.id()) {
                None => Ok(()),
                Some(reason) => Err(format!("Not restored. {}", sentence(reason))),
            },
            Err(error) => {
                let data = {
                    let mut inner = self.lock();
                    inner.done.restoring.remove(&key);
                    unshow(&mut inner.snapshot, &shown, &HashSet::new()).then(|| task_data(&inner))
                };
                if let Some(data) = data {
                    emit(app, DATA_EVENT, data);
                }
                Err(format!("Not restored. {}", why(&error)))
            }
        };
        emit(app, DONE_EVENT, self.done_today());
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
        listing(done, closed, &open, NOW).0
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
        assert_eq!(view.source, DoneSource::Todoist);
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
        let done = Done { problem: Some(Problem::Refused(refusal(403, "Forbidden"))), ..Done::default() };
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
        assert_eq!(view.source, DoneSource::Todoist);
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
        let (view, listed) = listing(&done, &[], &open, NOW);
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
        let (view, listed) = listing(&done, &closed, &open, NOW);
        let by_id = |id: &str| listed.iter().find(|each| each.entry.id == id).unwrap();
        assert!(matches!(&by_id("here").restore, Some(Restore::BackTo(task)) if task.due.as_ref().unwrap().date == "2026-11-11"));
        assert!(by_id("here").entry.repeats);
        assert_eq!(by_id("phone").restore, None);
        assert_eq!(by_id("phone").entry.no_restore.as_deref(), Some(REPEATS_ELSEWHERE));
        assert_eq!(view.items.len(), 2);
    }

    #[test]
    fn of_a_repeating_task_done_twice_only_the_latest_completion_can_be_taken_back() {
        let hourly = |date: &str| json!({ "due": { "date": date, "string": "every hour", "is_recurring": true } });
        let closed = [here("h", NOW - 2 * HOUR, hourly("2026-11-11T08:00:00")), here("h", NOW - HOUR, hourly("2026-11-11T09:00:00"))];
        let done = Done { problem: Some(Problem::Refused(refusal(403, "Forbidden"))), ..Done::default() };
        let (view, listed) = listing(&done, &closed, &HashMap::new(), NOW);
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
        let mut snapshot = Snapshot::default();
        let back = task(json!({ "id": "a", "content": "task a" }));
        snapshot.tasks.insert("a".into(), back.clone());
        let shown = Some(Shown::Inserted(back.clone()));
        // The answer described the task: it holds the truth.
        assert!(!unshow(&mut snapshot, &shown, &HashSet::from(["a".to_string()])));
        assert!(unshow(&mut snapshot, &shown, &HashSet::new()));
        assert!(snapshot.tasks.is_empty());

        let (before, after) = (task(json!({ "id": "r", "content": "r", "due": { "date": "2026-11-12", "string": "every day", "is_recurring": true } })), task(json!({ "id": "r", "content": "r", "due": { "date": "2026-11-11", "string": "every day", "is_recurring": true } })));
        snapshot.tasks.insert("r".into(), after.clone());
        assert!(unshow(&mut snapshot, &Some(Shown::Changed(before.clone(), after)), &HashSet::new()));
        assert_eq!(snapshot.tasks["r"], before);
    }
}
