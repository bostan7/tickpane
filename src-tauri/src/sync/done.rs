//! What was completed today: the source's own list of completed tasks, which
//! counts what was done anywhere (the web app, the phone), together with the
//! tasks completed from this widget, which also stand in for that list when
//! the source will not give it. Restoring takes a completion back in the source.
//!
//! "Today" is decided by the page, with the same rule as its Today view; this
//! side lists the last day and a half, which holds today in any time zone.

use std::collections::{BTreeMap, HashMap, HashSet};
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
/// A completion from this widget and one in the source's list can be the same
/// one when they are this close in time.
const SAME_COMPLETION_MS: u64 = 10 * 60 * 1000;
/// What the source has as completed this much later than a restore was made
/// here was completed after it, even if the source's clock is a little ahead.
const CLOCKS_APART_MS: u64 = 60 * 1000;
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
    /// Restores on their way, by the key of the completion each takes back,
    /// which is left out of the list until the source has answered.
    restoring: BTreeMap<String, TakenBack>,
    /// Completions taken back from here. They stay out of the list even while
    /// the source's copy of it still has them.
    restored: Vec<Restored>,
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

    /// Takes in the source's list, asked for at `asked` (Unix ms).
    fn read(&mut self, list: Vec<CompletedTask>, asked: u64) {
        self.listed = Some((list, asked));
        self.problem = None;
    }
}

/// The one completion that a restore made here takes back.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TakenBack {
    /// The task's id.
    pub id: String,
    /// When it was completed (`Listed::at`, Unix ms). Not known for a restore
    /// in a queue file written before that was kept.
    pub at: Option<u64>,
    /// When it was noted here (`ClosedHere::at`), if it was completed here and
    /// that is known: a queue file of 1.0.1 or before does not say it.
    pub noted: Option<u64>,
    /// When the restore was made (Unix ms). What was completed after that is
    /// another completion.
    pub made: u64,
    /// Whether the task repeats, and so can have several completions at once.
    pub repeats: bool,
}

impl TakenBack {
    /// Its place among the completions from here, if it is one of them, leaving
    /// out those that other restores take back (`gone`). Where it is not known
    /// when it was noted, it is the closest in time, made before the restore.
    fn place(&self, closed_here: &[ClosedHere], gone: &HashSet<usize>) -> Option<usize> {
        let at = self.noted.or(self.at).unwrap_or(self.made);
        closed_here
            .iter()
            .enumerate()
            .filter(|(index, each)| each.task.id == self.id && !gone.contains(index))
            .filter(|(_, each)| match (self.noted, self.at) {
                (Some(noted), _) => each.at == noted,
                (None, Some(at)) => each.at <= self.made && each.at.abs_diff(at) <= SAME_COMPLETION_MS,
                (None, None) => each.at <= self.made,
            })
            .min_by_key(|(_, each)| each.at.abs_diff(at))
            .map(|(index, _)| index)
    }

    /// It, to be looked for in the source's list. `noted` is when it was noted
    /// here, if it was.
    fn known(&self, noted: Option<u64>) -> Known<'_> {
        let at = self.at.unwrap_or(self.made);
        let (from, to) = match (self.at, noted) {
            // It was listed with the time noted here: the source's own is close to that.
            (Some(at), Some(noted)) if at == noted => around(at),
            // With the source's own: it is there at that very time, or not any longer.
            (Some(at), _) => (at, at),
            (None, _) => (0, u64::MAX),
        };
        let to = to.min(at.max(self.made + CLOCKS_APART_MS));
        Known { id: &self.id, here: None, noted: noted.unwrap_or(at), at, from, to, lost: false }
    }
}

/// The times that a completion noted at `at` can have in the source's list.
fn around(at: u64) -> (u64, u64) {
    (at.saturating_sub(SAME_COMPLETION_MS), at + SAME_COMPLETION_MS)
}

/// A completion that the source has taken back.
struct Restored {
    taken: TakenBack,
    /// When it was noted here, if it was.
    noted: Option<u64>,
    /// When the source's answer had come (Unix ms).
    confirmed: u64,
}

impl Restored {
    /// Whether to look for it in the source's list, asked for at `asked` (Unix ms).
    fn may_be_listed(&self, asked: u64, closed_here: &[ClosedHere]) -> bool {
        // The source can go on listing a completion of a repeating task that it
        // has taken back. A task that does not repeat is either open or done:
        // if it is in a list asked for after that, it was completed once more,
        // maybe at the very same time, as not every source keeps the seconds.
        // But such a list can be behind, and once the task is completed here
        // again, the old completion would show beside the new one.
        let again = || closed_here.iter().any(|each| each.task.id == self.taken.id && each.at > self.taken.made);
        self.taken.repeats || self.confirmed >= asked || again()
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
    /// When it was noted here, if it was completed here.
    noted: Option<u64>,
    /// The time that tells it from the task's other completions: the one it
    /// is listed at. But while the source's list lacks one of those from
    /// here, which of them it has is only likely, and the time noted here is
    /// the one to go by.
    at: u64,
}

impl Listed {
    /// What a restore of it, made at `made`, takes back.
    fn taken_back(&self, made: u64) -> TakenBack {
        let repeats = matches!(self.restore, Some(Restore::BackTo(_)));
        TakenBack { id: self.entry.id.clone(), at: Some(self.at), noted: self.noted, made, repeats }
    }
}

/// A completion known here, to be found in the source's list.
struct Known<'a> {
    /// The task's id.
    id: &'a str,
    /// Its place among the completions from here, or `None` for one taken back.
    here: Option<usize>,
    /// When it was completed, by this PC's clock.
    noted: u64,
    /// The time to look for, and those between which it can be.
    at: u64,
    from: u64,
    to: u64,
    /// It is not shown at all unless it is found.
    lost: bool,
}

/// What finding, or not finding, completions costs: first of all those that
/// would not be shown, then all that are not found, then how far apart in
/// time the found ones are.
type Cost = (usize, usize, u64);

impl Known<'_> {
    /// The cost with it as the one that the source has at `at`, if it can be that one.
    fn found_at(&self, at: u64, rest: Cost) -> Option<Cost> {
        (self.from..=self.to).contains(&at).then(|| (rest.0, rest.1, rest.2 + self.at.abs_diff(at)))
    }

    /// The cost with it not in the list.
    fn not_found(&self, rest: Cost) -> Cost {
        (rest.0 + usize::from(self.lost), rest.1 + 1, rest.2)
    }
}

/// Finds the completions known here in the source's list: by the place of an
/// item there, which one it is, one from here (by its place among those) or
/// one taken back (`None`). The source's times and those noted here differ a
/// little, and by how much is not known, but both have the completions of a
/// task in the order they were made: so they are paired in that order, as
/// many as can be, and as close in time as can be.
fn recognise(list: &[CompletedTask], known: Vec<Known>) -> HashMap<usize, Option<usize>> {
    let mut found = HashMap::new();
    let mut by_task: HashMap<&str, (Vec<Known>, Vec<(u64, usize)>)> = HashMap::new();
    for each in known {
        by_task.entry(each.id).or_default().0.push(each);
    }
    for (index, item) in list.iter().enumerate() {
        if let (Some(at), Some((_, items))) = (item.completed_at, by_task.get_mut(item.task.id.as_str())) {
            items.push((at, index));
        }
    }
    for (mut known, mut items) in by_task.into_values() {
        known.sort_by_key(|each| each.noted);
        items.sort_unstable();
        // The least cost for the known ones from the i-th on, among the items from the j-th on.
        let mut least = vec![vec![Cost::default(); items.len() + 1]; known.len() + 1];
        for i in (0..known.len()).rev() {
            for j in (0..=items.len()).rev() {
                let mut cost = known[i].not_found(least[i + 1][j]);
                if let Some((at, _)) = items.get(j) {
                    cost = cost.min(least[i][j + 1]);
                    cost = known[i].found_at(*at, least[i + 1][j + 1]).map_or(cost, |paired| cost.min(paired));
                }
                least[i][j] = cost;
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < known.len() && j < items.len() {
            let (at, index) = items[j];
            if known[i].found_at(at, least[i + 1][j + 1]) == Some(least[i][j]) {
                found.insert(index, known[i].here);
                (i, j) = (i + 1, j + 1);
            } else if least[i][j] == least[i][j + 1] {
                j += 1;
            } else {
                i += 1;
            }
        }
    }
    found
}

fn recurs(task: &Task) -> bool {
    task.due.as_ref().is_some_and(|due| due.is_recurring)
}

/// Why an earlier completion of a repeating task cannot be restored from here.
const REPEATS_AGAIN: &str = "It was completed again after this. Only its latest completion can be taken back here.";

/// What the list holds now: the source's, with the completions from here that
/// it does not have yet, or only the completions from here. A restore takes
/// exactly one completion out of it, and never one made after the restore.
/// What a restore waiting in the queue takes back (`waiting`) is left out
/// while it waits, and is listed again should it be discarded or dropped.
fn listing(done: &Done, closed_here: &[ClosedHere], open: &HashMap<String, Task>, waiting: &[TakenBack], now: u64) -> (DoneToday, Vec<Listed>) {
    let since = now.saturating_sub(LOOK_BACK_MS);
    let refused = matches!(done.problem, Some(Problem::Refused(_)));
    // What was taken back, each with when it was noted here, if it was. A
    // restore that waits or is on its way takes one completion from here with it.
    let asked = done.listed.as_ref().map_or(0, |(_, asked)| *asked);
    let restored = done.restored.iter().filter(|each| each.may_be_listed(asked, closed_here));
    let mut taken: Vec<(&TakenBack, Option<u64>)> = restored.map(|each| (&each.taken, each.noted)).collect();
    let mut gone: HashSet<usize> = HashSet::new();
    for each in done.restoring.values().chain(waiting) {
        let place = each.place(closed_here, &gone);
        taken.push((each, place.map(|index| closed_here[index].at).or(each.noted)));
        gone.extend(place);
    }
    // One of a task that does not repeat was taken back elsewhere if the task
    // was completed here again after it.
    let again = |index: usize| closed_here[index + 1..].iter().any(|later| later.task.id == closed_here[index].task.id);
    let standing = || closed_here.iter().enumerate().filter(|(index, each)| !gone.contains(index) && (recurs(&each.task) || !again(*index)));
    let mut found: Vec<(Task, u64, Option<&ClosedHere>)> = Vec::new();
    // The tasks with a completion from here that the source's list does not have.
    let mut lacking: HashSet<&str> = HashSet::new();

    match (&done.listed, refused) {
        (Some((list, read_at)), false) => {
            // Completed here after the list was read, or not in it yet. One from
            // well before the reading that is not in it was taken back elsewhere.
            let by_itself = |each: &ClosedHere| each.at >= since && each.at + SAME_COMPLETION_MS >= *read_at;
            let from_here = standing().map(|(index, each)| {
                let (from, to) = around(each.at);
                Known { id: &each.task.id, here: Some(index), noted: each.at, at: each.at, from, to, lost: !by_itself(each) }
            });
            let taken_back = taken.iter().map(|(each, noted)| each.known(*noted));
            let items = recognise(list, from_here.chain(taken_back).collect());
            for (index, item) in list.iter().enumerate() {
                let Some(at) = item.completed_at else { continue };
                match items.get(&index) {
                    Some(None) => {}
                    Some(Some(here)) => found.push((item.task.clone(), at, Some(&closed_here[*here]))),
                    None => found.push((item.task.clone(), at, None)),
                }
            }
            let matched: HashSet<usize> = items.into_values().flatten().collect();
            for (_, each) in standing().filter(|(index, each)| !matched.contains(index) && by_itself(each)) {
                lacking.insert(&each.task.id);
                found.push((each.task.clone(), each.at, Some(each)));
            }
        }
        _ => {
            for (_, each) in standing().filter(|(_, each)| each.at >= since) {
                found.push((each.task.clone(), each.at, Some(each)));
            }
        }
    }

    let mut listed: Vec<Listed> = Vec::new();
    for (task, at, here) in found {
        let key = format!("{}@{at}", task.id);
        let open_now = open.get(&task.id);
        let repeats = [Some(&task), open_now, here.map(|each| &each.task)].into_iter().flatten().any(recurs);
        // Open again although it does not repeat: it was brought back elsewhere.
        if !repeats && open_now.is_some() {
            continue;
        }
        let restore = match (repeats, here) {
            (false, _) => Some(Restore::Uncomplete(here.map_or(task.clone(), |each| each.task.clone()))),
            (true, Some(each)) => Some(Restore::BackTo(each.task.clone())),
            (true, None) => None,
        };
        let no_restore = restore.is_none().then(|| done.source.repeats_elsewhere());
        let entry = DoneEntry { key, id: task.id.clone(), content: task.content.clone(), project_id: task.project_id.clone(), completed_at: at, repeats, no_restore };
        let noted = here.map(|each| each.at);
        let told = noted.filter(|_| lacking.contains(task.id.as_str())).unwrap_or(at);
        listed.push(Listed { entry, restore, noted, at: told });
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

/// A completion taken back from here, once the source's answer has come
/// (`confirmed`, Unix ms): it is no longer one of those from here, and stays
/// out of the list even while the source's copy of the list still has it.
pub(super) fn restored_here(inner: &mut Inner, taken: TakenBack, confirmed: u64) {
    let closed_here = &mut inner.snapshot.closed_here;
    let noted = taken.place(closed_here, &HashSet::new()).map(|index| closed_here.remove(index).at).or(taken.noted);
    inner.done.restored.push(Restored { taken, noted, confirmed });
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
                Ok(list) => inner.done.read(list, now),
                Err(ApiError::Rejected { status, message }) => {
                    inner.done.listed = None;
                    inner.done.problem = Some(Problem::Refused(refusal(session.kind, status, &message)));
                }
                Err(error) => {
                    let reason = format!("{}'s list of completed tasks could not be read: {}", session.kind.name(), why(&error, session.kind));
                    inner.done.problem = Some(Problem::Unreachable(reason));
                }
            }
            inner.done.restored.retain(|each| each.taken.at.is_some_and(|at| now.saturating_sub(at) < LOOK_BACK_MS));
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
        let (session, change, base, show, taken, seq, data) = {
            let mut inner = self.lock();
            let session = super::actions::connected(&inner)?;
            let (_, listed) = listed_now(&inner, now);
            let found = listed.into_iter().find(|each| each.entry.key == key).ok_or("That task is no longer among the ones completed lately.")?;
            let taken = found.taken_back(now);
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
            if waiting {
                // Out of the list while it waits: the queue says which completion it takes back.
                let item = Queued::change(change, base, show, now).ordered(seq).restoring(&taken);
                Lane::enqueue(&mut inner, vec![item], None);
                let data = task_data(&inner);
                drop(inner);
                self.publish_done(app);
                self.queued(app, data);
                return Ok(());
            }
            inner.done.restoring.insert(key.clone(), taken.clone());
            (session, change, base, show, taken, seq, task_data(&inner))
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
                restored_here(inner, taken.clone(), now_ms());
                if !mentioned.contains(&taken.id) {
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
            let mut item = Queued::change(change.clone(), base.clone(), show.clone(), now).ordered(seq).restoring(&taken);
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

    /// A completion that a restore made just now takes back.
    fn taken(id: &str, at: Option<u64>) -> TakenBack {
        TakenBack { id: id.to_string(), at, noted: None, made: NOW, repeats: false }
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
    fn what_the_source_lists_stays_listed_whatever_was_completed_here_later() {
        let of = |id: &str, view: &DoneToday| -> Vec<u64> { view.items.iter().filter(|each| each.id == id).map(|each| each.completed_at).collect() };
        // This PC's clock is an hour ahead, so nothing says that these two are the same completion.
        let (noted, listed_at) = (NOW - 20 * 60_000, NOW - 20 * 60_000 - HOUR);
        // And "b" repeated when it was done this morning, on the phone, which the source no longer says.
        let (morning, later) = (NOW - 5 * HOUR, NOW - HOUR);
        let list = vec![completed("a", listed_at, json!({})), completed("b", morning, json!({})), completed("b", later, json!({}))];
        let closed = [here("a", noted, json!({})), here("b", later + 300, json!({}))];
        let view = listed(&Done { listed: Some((list, NOW)), ..Done::default() }, &closed, &[]);
        assert_eq!((of("a", &view), of("b", &view)), (vec![listed_at], vec![later, morning]));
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
        done.restoring.insert(format!("a@{}", NOW - HOUR), taken("a", Some(NOW - HOUR)));
        // Todoist's copy of the list can still hold one taken back a moment ago, and
        // have another time for it than the one noted here, which it was listed with.
        let noted = Some(NOW - 2 * HOUR + 1_000);
        done.restored.push(Restored { taken: TakenBack { noted, ..taken("b", noted) }, noted, confirmed: NOW });
        assert!(listed(&done, &[], &[]).items.is_empty());
    }

    /// What the source's list of completed tasks is like when it is read.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Reads {
        /// As it is, with the source's times.
        Now,
        /// The same, with the times in whole minutes.
        Minutes,
        /// As it is, but going on with what was taken back.
        ForEver,
        /// As it was that many steps before.
        Late(usize),
        /// Not to be had: only what was completed here is known.
        Refused,
    }

    /// One task that is completed and restored over and over, as the source
    /// has it and as it is known here.
    struct Play<'a> {
        reads: Reads,
        repeats: bool,
        /// Its restores wait in the queue before they are sent.
        queued: bool,
        /// The task for its first date, its second, and so on.
        dates: &'a [Task],
        now: u64,
        /// How far the source's clock is ahead, in ms.
        ahead: i64,
        /// What is played, for the messages.
        what: String,
        /// What stands, oldest first: when it was completed by the source's
        /// clock, and by this PC's if it was completed here.
        stands: Vec<(u64, Option<u64>)>,
        /// What the source lists.
        lists: Vec<u64>,
        /// What the source listed at the start and after each step.
        was: Vec<Vec<u64>>,
        inner: Inner,
    }

    impl Play<'_> {
        /// How long an answer takes.
        const ANSWER: u64 = 300;

        fn new(reads: Reads, dates: &[Task], queued: bool, ahead: i64) -> Play<'_> {
            let repeats = recurs(&dates[0]);
            let mut inner = Inner::new(Some("token".into()), crate::store::Snapshot::default(), None);
            if reads == Reads::Refused {
                inner.done.problem = Some(Problem::Refused("Refused.".into()));
            }
            Play { reads, repeats, queued, dates, now: NOW, ahead, what: String::new(), stands: Vec::new(), lists: Vec::new(), was: vec![Vec::new()], inner }
        }

        /// The source's list is read, `lists` being what it is like then.
        fn read(&mut self, lists: &[u64]) {
            if self.reads != Reads::Refused {
                let list = lists.iter().map(|at| CompletedTask { task: self.dates[0].clone(), completed_at: Some(*at) }).collect();
                self.inner.done.read(list, self.now + 2 * Play::ANSWER);
            }
        }

        /// Has the restore wait in the queue. Returns what is known of it when it is sent.
        fn waited(&mut self, taken: &TakenBack) -> TakenBack {
            let change = match &self.dates[0].due {
                Some(due) => Change::uncomplete_occurrence("a", &DueInput::from_due(due)),
                None => Change::uncomplete("a"),
            };
            // By way of the queue's file.
            let item = serde_json::to_value(Queued::change(change, None, None, self.now).restoring(taken)).unwrap();
            self.inner.queue = vec![serde_json::from_value(item).unwrap()];
            // What it takes back is out of the list already, and nothing else is.
            assert_eq!(listed_now(&self.inner, self.now).0.items.len() + 1, self.stands.len(), "{}, waiting", self.what);
            queue::waiting_restores(&std::mem::take(&mut self.inner.queue)).remove(0)
        }

        /// Completes it (h: here, e: elsewhere) or restores its latest
        /// completion (r: here, b: elsewhere), and has the list read. False if
        /// that cannot be done now.
        fn step(&mut self, step: char) -> bool {
            if step == 'b' {
                // (Of a repeating task it is not known until ten minutes later.)
                if self.repeats || self.stands.is_empty() {
                    return false;
                }
                self.stands.clear();
                self.lists.clear();
            } else if step == 'r' {
                let (_, listed) = listed_now(&self.inner, self.now);
                let Some(found) = listed.iter().find(|each| each.restore.is_some()) else { return false };
                if let Some(Restore::BackTo(back)) = &found.restore {
                    // The date that was done last. (With some done elsewhere, clocks that are
                    // apart can let one of those pass for one from here.)
                    let last = self.stands.len() - 1;
                    assert!(self.inner.snapshot.closed_here.len() < self.stands.len() || *back == self.dates[last], "{}: back to {:?}, not {last}", self.what, back.due);
                }
                let mut taken = found.taken_back(self.now);
                if self.queued {
                    taken = self.waited(&taken);
                }
                let (last, _) = self.stands.pop().unwrap();
                if self.reads != Reads::ForEver {
                    self.lists.retain(|each| *each != last);
                }
                restored_here(&mut self.inner, taken, self.now + Play::ANSWER);
            } else {
                if !self.repeats && !self.stands.is_empty() {
                    return false;
                }
                let noted = (step == 'h').then_some(self.now + Play::ANSWER);
                if let Some(noted) = noted {
                    self.inner.snapshot.record_close(self.dates[self.stands.len()].clone(), noted);
                }
                let unit = if self.reads == Reads::Minutes { 60_000 } else { 1 };
                let at = self.now.saturating_add_signed(self.ahead) / unit * unit;
                self.stands.push((at, noted));
                self.lists.push(at);
            }
            self.inner.snapshot.tasks.clear();
            if self.repeats || self.stands.is_empty() {
                self.inner.snapshot.tasks.insert("a".into(), self.dates[self.stands.len()].clone());
            }
            self.was.push(self.lists.clone());
            let behind = if let Reads::Late(steps) = self.reads { steps } else { 0 };
            let lists = self.was[(self.was.len() - 1).saturating_sub(behind)].clone();
            self.read(&lists);
            true
        }

        /// What is listed is what stands: each completion, and no other.
        fn check(&self) {
            let what = &self.what;
            let (view, _) = listed_now(&self.inner, self.now + 3 * Play::ANSWER);
            let times: Vec<u64> = view.items.iter().rev().map(|each| each.completed_at).collect();
            assert_eq!(times.len(), self.stands.len(), "{what}: {times:?} for {:?}", self.stands);
            // Each at one of its own times. (Where the list is behind, or tells those of one minute
            // apart no more, another one's can stand in its place for a while.)
            if !matches!(self.reads, Reads::Late(_) | Reads::Minutes) {
                let own = times.iter().zip(&self.stands).all(|(time, (at, noted))| time == at || Some(*time) == *noted);
                assert!(own, "{what}: {times:?} for {:?}", self.stands);
            }
        }
    }

    #[test]
    fn whatever_is_completed_and_restored_what_stands_is_listed_and_nothing_else() {
        const STEPS: usize = 5;
        let mut played = 0;
        let gaps: [(u64, i64); 7] = [(6_000, -20_000), (6_000, 0), (6_000, 20_000), (240_000, -200_000), (240_000, 200_000), (660_000, -20_000), (660_000, 20_000)];
        for reads in [Reads::Now, Reads::Minutes, Reads::ForEver, Reads::Late(1), Reads::Late(2), Reads::Refused] {
            for (repeats, queued) in [(false, false), (false, true), (true, false), (true, true)] {
                let due = |day: usize| repeats.then(|| json!({ "date": format!("2026-11-{day:02}"), "string": "every day", "is_recurring": true }));
                let dates: Vec<Task> = (1..=8).map(|day| task(json!({ "id": "a", "content": "task a", "due": due(day) }))).collect();
                // One-off tasks are listed once at most, and a time in whole minutes tells no two completions apart.
                if (reads == Reads::ForEver && !repeats) || (reads == Reads::Minutes && repeats) {
                    continue;
                }
                for (gap, ahead) in gaps {
                    // What was done or brought back elsewhere is not known before the list has it. Nor is it
                    // soon known what was brought back and done again there, with clocks that are minutes apart.
                    let has_it = !matches!(reads, Reads::Late(_) | Reads::Refused);
                    let close = !matches!(reads, Reads::Late(_)) && ahead.unsigned_abs() < CLOCKS_APART_MS;
                    let kinds = "hr".chars().chain(has_it.then_some('e')).chain(close.then_some('b'));
                    // What was completed here and is not in a list read ten minutes later counts as taken back elsewhere.
                    if reads == Reads::Late(2) && repeats && gap > SAME_COMPLETION_MS {
                        continue;
                    }
                    let mut runs = vec![String::new()];
                    while let Some(run) = runs.pop() {
                        for kind in kinds.clone() {
                            let steps = format!("{run}{kind}");
                            let mut play = Play::new(reads, &dates, queued, ahead);
                            play.what = format!("{reads:?}, repeats {repeats}, queued {queued}, {gap} ms apart, {ahead} ms ahead: {steps}");
                            let can_be = steps.chars().all(|step| {
                                play.now += gap;
                                play.step(step)
                            });
                            if !can_be {
                                continue;
                            }
                            play.check();
                            played += 1;
                            // Read once more, when nothing from here is recent any longer.
                            play.now += 11 * 60_000;
                            play.what += ", later";
                            let lists = play.lists.clone();
                            play.read(&lists);
                            play.check();
                            if steps.len() < STEPS {
                                runs.push(steps);
                            }
                        }
                    }
                }
            }
        }
        assert!(played > 5_000, "{played}");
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
        // (Listed with the time noted here, or with the source's own.)
        let noted = Some(NOW - HOUR + 2_000);
        for waiting in [TakenBack { noted, ..taken("a", noted) }, taken("a", Some(NOW - HOUR))] {
            assert_eq!(ids(&listing(&done, &[], &open, &[waiting], NOW).0), ["b"]);
        }
        // Another completion of the same task, long before, is not the one it takes back.
        let other = [taken("a", Some(NOW - 30 * HOUR))];
        assert_eq!(ids(&listing(&done, &[], &open, &other, NOW).0), ["a", "b"]);
        // Nor is one made after the restore.
        let noted = Some(NOW - HOUR - 6 * 60_000);
        let earlier = [TakenBack { noted, made: NOW - HOUR - 5 * 60_000, ..taken("a", noted) }];
        assert_eq!(ids(&listing(&done, &[], &open, &earlier, NOW).0), ["a", "b"]);
        // One from a file that did not keep the time takes back the task's completion.
        let untimed = [taken("b", None)];
        assert_eq!(ids(&listing(&done, &[], &open, &untimed, NOW).0), ["a"]);
        // Discarded or dropped: listed again, and it can be restored.
        let (view, listed) = listing(&done, &[], &open, &[], NOW);
        assert_eq!(ids(&view), ["a", "b"]);
        assert!(listed.iter().all(|each| each.restore.is_some()));
    }

    #[test]
    fn a_waiting_restore_of_the_later_of_two_completions_leaves_the_earlier_one() {
        let every_day = |date: &str| json!({ "due": { "date": date, "string": "every day", "is_recurring": true } });
        let (first, second) = (NOW - 9 * 60_000, NOW - 4 * 60_000);
        let closed = [here("a", first + 700, every_day("2026-11-11")), here("a", second + 700, every_day("2026-11-12"))];
        let list = vec![completed("a", second, every_day("2026-11-13")), completed("a", first, every_day("2026-11-13"))];
        let waiting = [TakenBack { made: NOW - 60_000, repeats: true, ..taken("a", Some(second)) }];
        let left = |done: &Done| -> Vec<(u64, bool)> {
            let (_, listed) = listing(done, &closed, &HashMap::new(), &waiting, NOW);
            // Back to the date that was done first.
            assert!(listed.iter().all(|each| matches!(&each.restore, Some(Restore::BackTo(task)) if task.due.as_ref().unwrap().date == "2026-11-11")));
            listed.iter().map(|each| (each.entry.completed_at, each.entry.repeats)).collect()
        };
        assert_eq!(left(&Done { listed: Some((list, NOW)), ..Done::default() }), [(first, true)]);
        // With only the completions from here to go by, too.
        assert_eq!(left(&Done { problem: Some(Problem::Refused("Refused.".into())), ..Done::default() }), [(first + 700, true)]);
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
