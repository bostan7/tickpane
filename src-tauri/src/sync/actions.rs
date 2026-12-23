//! What the user does to tasks from the widget: ticking them off, adding them
//! and editing them. Each change shows at once and is then sent to the
//! source, whose answer replaces the guess. The source stays the only source
//! of truth.
//!
//! While nothing waits in the queue (`queue`), a change goes out at once, as
//! it always has; one that cannot reach the source for a reason that may
//! pass joins the queue instead of being taken back. While something waits,
//! a change joins the queue behind it, to keep the order: so does one made
//! while nothing waited, when something waits by the time it would go out.
//!
//! A change on its way shows in the snapshot (a `Preview`) until the source
//! answers. A change made meanwhile is worked out over it; should the first
//! not get through, what it showed is taken back field by field, leaving
//! what the later one shows, which then builds on the value from before.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde::{Deserialize, Deserializer, Serialize};
use tauri::{AppHandle, Manager, Runtime};
use uuid::Uuid;

use super::queue::{self, Queued};
use super::{emit, now_ms, sentence, task_data, Auth, FilterResult, Inner, Lane, Session, SyncEngine, Touched, DATA_EVENT};
use crate::source::model::{ApiError, DueInput, Refusals, SyncDelta, Task, FULL_SYNC_TOKEN};
use crate::source::{Change, Descriptions, NewTask, SourceKind};
use crate::store::Snapshot;

/// A timer may fire a hair early; a close this near its time is sent anyway.
const TIMER_SLACK: Duration = Duration::from_millis(100);
pub(super) const NOTICE_EVENT: &str = "task-notice";
/// How many changes go into one request when several tasks are changed at
/// once. Todoist takes up to 100 commands, and a change can need two.
pub(super) const BATCH: usize = 50;
/// Why a change was not made: the widget was put to another source or
/// account between the change and its sending.
const MOVED_ON: &str = "The widget was switched to another source or account before this could be sent.";

/// What became of changes sent at once (`run_direct`).
pub(super) enum Outcome {
    /// The source answered; it refused these.
    Answered(Refusals),
    /// They wait in the queue, which `wait` put them in: `tried` when they
    /// were sent and did not get through, else they were not sent at all,
    /// because changes made before them were waiting by then.
    Waiting { tried: bool },
}

/// A change on its way to the source that shows in the snapshot before the
/// source has answered. The changes made after it were worked out over it.
pub(super) struct Preview {
    /// Its place in the order changes are made (`Queued::seq`).
    seq: u64,
    /// Each task it changed, as it was and as it shows.
    changed: Vec<(Task, Task)>,
    /// A completed task it put back among the open ones (a restore).
    inserted: Option<Task>,
}

impl Preview {
    fn touches(&self, id: &str) -> bool {
        self.inserted.as_ref().is_some_and(|task| task.id == id) || self.changed.iter().any(|(before, _)| before.id == id)
    }
}

/// Puts back in `task` each field that `before` → `after` changed and that
/// still shows `after`'s value. Returns whether any was put back.
fn revert(task: &mut Task, before: &Task, after: &Task) -> bool {
    let mut any = false;
    macro_rules! fields {
        ($($field:ident),*) => {$(
            if before.$field != after.$field && task.$field == after.$field {
                task.$field = before.$field.clone();
                any = true;
            }
        )*};
    }
    fields!(content, description, project_id, section_id, parent_id, child_order, day_order, priority, due, labels, checked, is_deleted);
    any
}

impl Inner {
    /// What a change on its way shows, kept until the source answers.
    pub(super) fn previewed(&mut self, seq: u64, changed: Vec<(Task, Task)>, inserted: Option<Task>) {
        if !changed.is_empty() || inserted.is_some() {
            self.previews.push(Preview { seq, changed, inserted });
        }
    }

    /// The source has the change: what it shows is the source's now.
    pub(super) fn landed(&mut self, seq: u64) {
        self.previews.retain(|each| each.seq != seq);
    }

    /// Takes back what a change showed, field by field. A field that a change
    /// made after it, still on its way, has changed again stays as that one
    /// shows it, and that change now builds on the value from before, which
    /// is what the source still has. Tasks in `except` are left as they are:
    /// the source's answer described them. Returns whether anything changed.
    pub(super) fn take_back(&mut self, seq: u64, except: &HashSet<String>) -> bool {
        let Some(index) = self.previews.iter().position(|each| each.seq == seq) else {
            return false;
        };
        let gone = self.previews.remove(index);
        let mut any = false;
        if let Some(task) = &gone.inserted {
            // A later change was made on top of it: the queue shows them both.
            let built_on = self.previews.iter().any(|each| each.seq > seq && each.touches(&task.id));
            if !except.contains(&task.id) && self.snapshot.tasks.get(&task.id).is_some_and(|now| now == task || built_on) {
                self.snapshot.tasks.remove(&task.id);
                any = true;
            }
        }
        for (before, after) in &gone.changed {
            if !except.contains(&before.id) {
                if let Some(now) = self.snapshot.tasks.get_mut(&before.id) {
                    any |= revert(now, before, after);
                }
            }
            for later in self.previews.iter_mut().filter(|each| each.seq > seq) {
                for (was, shows) in later.changed.iter_mut().filter(|(was, _)| was.id == before.id) {
                    revert(was, before, after);
                    revert(shows, before, after);
                }
            }
        }
        any
    }
}

/// A change to one task, as the page sends it. Fields that are left out stay as they are.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskEdit {
    pub id: String,
    #[serde(default)]
    pub content: Option<String>,
    /// As Todoist stores it: 1 (normal) to 4 (urgent, "P1" in the apps).
    #[serde(default)]
    pub priority: Option<u8>,
    /// `null` removes the date.
    #[serde(default, deserialize_with = "present")]
    pub due: Option<Option<DueInput>>,
    /// Moves the task to the top level of this project.
    #[serde(default)]
    pub project_id: Option<String>,
    /// The new description; the pages send it only for a source with `edit_descriptions`.
    #[serde(default)]
    pub description: Option<String>,
    /// The task's source. Left out, the change goes to the shown source that
    /// holds the task (`SyncEngine::route`).
    #[serde(default)]
    pub source: Option<SourceKind>,
}

/// A task that one of several changes did not reach, for the page to name.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Unchanged {
    pub id: String,
    /// The task's name, as the source holds it. Empty if the task is not known any more.
    pub name: String,
    /// Why, as a sentence for the user.
    pub reason: String,
}

/// One of several changes on its way to the source.
struct Planned {
    id: String,
    /// The task's name, for the message if the change does not go through.
    name: String,
    /// The task as it showed when the change was made.
    task: Task,
    changes: Vec<Change>,
    /// The place of its first change in the order changes are made; the
    /// others follow. Its preview, if it shows one, goes by this too.
    seq: u64,
    /// When it was made, in Unix milliseconds.
    made_at: u64,
}

impl Planned {
    fn unchanged(&self, reason: String) -> Unchanged {
        Unchanged { id: self.id.clone(), name: self.name.clone(), reason }
    }

    /// Set if the source refused any part of this change.
    fn refusal(&self, refused: &Refusals) -> Option<Unchanged> {
        let reason = self.changes.iter().find_map(|change| refused.get(change.id()))?;
        Some(self.unchanged(sentence(reason)))
    }
}

/// A ticked task as the page sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ClosingTask {
    pub id: String,
    /// The source has not been told yet, so Undo still works.
    pub undoable: bool,
}

/// A completion made here that the source has confirmed, as the page sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ClosedTask {
    pub id: String,
    /// When, in Unix ms: a repeating task has one for each time it was done.
    pub at: u64,
}

/// Tells the page that tasks it had hidden as done are back, or that a
/// change waiting to be sent was not made, and why.
#[derive(Clone, Serialize)]
pub(super) struct Notice {
    /// The names of the tasks, as the source holds them.
    pub(super) tasks: Vec<String>,
    pub(super) reason: String,
}

/// One ticked task on its way to being completed.
struct Closing {
    task_id: String,
    /// Made when the task is ticked and reused for every attempt, so that no
    /// attempt can complete a repeating task twice.
    change: Change,
    stage: Stage,
    /// Its place in the order changes are made: taken when it was ticked.
    seq: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// The source has not been told, so Undo still works. Holds when to tell it.
    Waiting(Instant),
    /// The close is on its way to the source.
    Sending,
    /// The source has completed a repeating task, but its answer did not say
    /// when the task is next due. It stays out of sight until a sync does.
    Confirmed,
}

/// The ticked tasks that are not back in the lists yet, oldest first.
#[derive(Default)]
pub(super) struct Closings(Vec<Closing>);

impl Closings {
    /// Returns false if the task was already ticked.
    fn add(&mut self, task_id: &str, send_at: Instant, seq: u64) -> bool {
        if self.0.iter().any(|closing| closing.task_id == task_id) {
            return false;
        }
        self.0.push(Closing { task_id: task_id.to_string(), change: Change::close(task_id), stage: Stage::Waiting(send_at), seq });
        true
    }

    /// Whether the task is ticked and on its way out.
    pub(super) fn contains(&self, task_id: &str) -> bool {
        self.0.iter().any(|closing| closing.task_id == task_id)
    }

    /// Drops every task the source has not been told about. Returns how many.
    fn undo(&mut self) -> usize {
        let before = self.0.len();
        self.0.retain(|closing| !matches!(closing.stage, Stage::Waiting(_)));
        before - self.0.len()
    }

    /// Marks the tasks whose wait is over as being sent, and returns them
    /// with their changes and their places in the order.
    fn start_due(&mut self, now: Instant) -> Vec<(String, Change, u64)> {
        let mut due = Vec::new();
        for closing in &mut self.0 {
            if matches!(closing.stage, Stage::Waiting(at) if at <= now) {
                closing.stage = Stage::Sending;
                due.push((closing.task_id.clone(), closing.change.clone(), closing.seq));
            }
        }
        due
    }

    /// Forgets the task a change was for, once that change is settled either way.
    fn finish(&mut self, change_id: &str) -> Option<String> {
        let index = self.0.iter().position(|closing| closing.change.id() == change_id)?;
        Some(self.0.remove(index).task_id)
    }

    /// Keeps a completed repeating task out of sight until the next sync brings its new date.
    fn confirm(&mut self, change_id: &str) {
        if let Some(closing) = self.0.iter_mut().find(|closing| closing.change.id() == change_id) {
            closing.stage = Stage::Confirmed;
        }
    }

    /// The same for a repeating task whose completion was sent from the queue.
    pub(super) fn hold_confirmed(&mut self, task_id: &str, change: Change) {
        if !self.contains(task_id) {
            self.0.push(Closing { task_id: task_id.to_string(), change, stage: Stage::Confirmed, seq: 0 });
        }
    }

    /// Takes out every ticked task the source has not confirmed, with its
    /// change and its place in the order, oldest first: those still in their
    /// Undo window and those on their way.
    pub(super) fn take_unconfirmed(&mut self) -> Vec<(String, Change, u64)> {
        let (open, kept): (Vec<Closing>, Vec<Closing>) = std::mem::take(&mut self.0).into_iter().partition(|closing| closing.stage != Stage::Confirmed);
        self.0 = kept;
        open.into_iter().map(|closing| (closing.task_id, closing.change, closing.seq)).collect()
    }

    /// A sync has come in: the tasks that were only waiting for one can show
    /// again. Returns whether there were any.
    pub(super) fn release_confirmed(&mut self) -> bool {
        let before = self.0.len();
        self.0.retain(|closing| closing.stage != Stage::Confirmed);
        before != self.0.len()
    }

    /// The tasks the source has not confirmed as done, with their changes.
    fn unconfirmed(&self) -> Vec<(String, Change)> {
        let open = self.0.iter().filter(|closing| closing.stage != Stage::Confirmed);
        open.map(|closing| (closing.task_id.clone(), closing.change.clone())).collect()
    }

    /// How many ticked tasks the source has not confirmed as done.
    pub(super) fn unconfirmed_count(&self) -> usize {
        self.0.iter().filter(|closing| closing.stage != Stage::Confirmed).count()
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn view(&self) -> Vec<ClosingTask> {
        self.0
            .iter()
            .map(|closing| ClosingTask { id: closing.task_id.clone(), undoable: matches!(closing.stage, Stage::Waiting(_)) })
            .collect()
    }
}

/// A close that has been handed to a request.
struct Sent {
    task_id: String,
    change: Change,
    /// The task's name, for the message if it comes back.
    name: String,
    /// The task and its subtasks: what a finished one-off task takes along.
    tree: Vec<String>,
    /// The task as it was when it was sent: what "done today" lists, and the
    /// date a repeating task goes back to if the completion is taken back.
    before: Option<Task>,
    /// Its place in the order changes are made: taken when it was ticked.
    seq: u64,
}

impl Lane {
    /// Hides a task as done and tells the source a few seconds later, unless
    /// `undo_complete` comes first.
    pub fn complete<R: Runtime>(&self, app: &AppHandle<R>, task_id: String) -> Result<(), String> {
        let undo_window = self.timings.undo_window;
        let data = {
            let mut inner = self.lock();
            let session = connected(&inner)?;
            if queue::is_temp(&task_id) {
                return Err(queue::still_waiting(session.kind));
            }
            // Its place in the order is when it was ticked, not when it is sent.
            let seq = inner.reserve(1);
            if !inner.closing.add(&task_id, Instant::now() + undo_window, seq) {
                return Ok(());
            }
            task_data(&inner)
        };
        emit(app, DATA_EVENT, data);

        let (app, kind) = (app.clone(), self.kind);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(undo_window).await;
            app.state::<SyncEngine>().lane(kind).send_closes(&app).await;
        });
        Ok(())
    }

    /// Whether the widget holds this task: in the snapshot, or in the filter result on show.
    pub fn has_task(&self, id: &str) -> bool {
        find_task(&self.lock(), id).is_some()
    }

    /// A task's name as it shows (a change waiting counts), for naming it
    /// when a change to it is not made. Empty if the task is not known.
    pub fn task_name(&self, id: &str) -> String {
        queue::shown_task(&self.lock(), id).map(|task| task.content).unwrap_or_default()
    }

    /// Brings back every ticked task that the source has not been told about yet.
    pub fn undo_complete<R: Runtime>(&self, app: &AppHandle<R>) {
        let data = {
            let mut inner = self.lock();
            if inner.closing.undo() == 0 {
                return;
            }
            task_data(&inner)
        };
        emit(app, DATA_EVENT, data);
    }

    /// Tells the source about the ticked tasks whose Undo window has passed,
    /// or, while changes wait in the queue, puts them behind those.
    async fn send_closes<R: Runtime>(&self, app: &AppHandle<R>) {
        let (session, sent, data) = {
            let mut inner = self.lock();
            let Some(session) = inner.session() else {
                return;
            };
            let due = inner.closing.start_due(Instant::now() + TIMER_SLACK);
            if due.is_empty() {
                return;
            }
            if !inner.queue.is_empty() {
                let now = now_ms();
                let mut items = Vec::new();
                for (task_id, change, seq) in due {
                    inner.closing.finish(change.id());
                    let base = queue::shown_task(&inner, &task_id);
                    items.push(Queued::change(change, base, None, now).ordered(seq));
                }
                Lane::enqueue(&mut inner, items, None);
                let data = task_data(&inner);
                drop(inner);
                self.queued(app, data);
                return;
            }
            let sent: Vec<Sent> = due
                .into_iter()
                .map(|(task_id, change, seq)| {
                    let before = find_task(&inner, &task_id).cloned();
                    let name = before.as_ref().map(|task| task.content.clone()).unwrap_or_default();
                    let mut tree = inner.snapshot.descendants(&task_id);
                    tree.push(task_id.clone());
                    Sent { task_id, change, name, tree, before, seq }
                })
                .collect();
            (session, sent, task_data(&inner))
        };
        // Past the Undo window: the page takes the offer away.
        emit(app, DATA_EVENT, data);

        let changes: Vec<Change> = sent.iter().map(|each| each.change.clone()).collect();
        let settle = |inner: &mut Inner, refused: &Refusals, mentioned: &HashSet<String>| {
            settle_closes(inner, &sent, refused, mentioned)
        };
        // They wait in the queue, out of sight as ticked tasks, under the
        // same change ids, and go out after the next sync.
        let wait = |inner: &mut Inner, error: Option<&ApiError>| {
            let now = now_ms();
            let words = error.map(|error| sentence(&error.describe(session.kind)));
            let mut items = Vec::new();
            for each in &sent {
                // Not waiting any more: the queue has it already (the app is ending).
                if inner.closing.finish(each.change.id()).is_none() {
                    continue;
                }
                let mut item = Queued::change(each.change.clone(), each.before.clone(), None, now).ordered(each.seq);
                if let Some(words) = &words {
                    item.failed(words.clone(), now);
                }
                items.push(item);
            }
            if error.is_some() {
                inner.queue_blocked = true;
            }
            Lane::enqueue(inner, items, error);
        };
        let answer = match self.run_direct(app, &session, &changes, settle, wait).await {
            Ok(Outcome::Waiting { tried }) => {
                self.after_waiting(app, tried);
                return;
            }
            Ok(Outcome::Answered(refused)) => Ok(refused),
            Err(error) => Err(error),
        };
        // Another source or account by now: switching and disconnecting have
        // already sent or dropped what was ticked.
        if !self.holds(&session) {
            return;
        }

        let (back, reason): (Vec<&Sent>, String) = match answer {
            Ok(refused) => {
                let inner = self.lock();
                // A refused task that is gone anyway was finished or deleted elsewhere: nothing to say.
                let back: Vec<&Sent> = sent
                    .iter()
                    .filter(|each| refused.contains_key(each.change.id()) && find_task(&inner, &each.task_id).is_some())
                    .collect();
                let reason = back.first().and_then(|each| refused.get(each.change.id())).map(|reason| sentence(reason));
                (back, reason.unwrap_or_default())
            }
            Err(error) => {
                // Nothing was confirmed, so the tasks come back.
                let data = {
                    let mut inner = self.lock();
                    for each in &sent {
                        inner.closing.finish(each.change.id());
                    }
                    task_data(&inner)
                };
                emit(app, DATA_EVENT, data);
                (sent.iter().collect(), why(&error, session.kind))
            }
        };
        if !back.is_empty() {
            let tasks = back.iter().map(|each| each.name.clone()).collect();
            emit(app, NOTICE_EVENT, Notice { tasks, reason });
        }
    }

    /// Changes a task: shows the change at once, sends it, and takes it back if
    /// it is refused. One that cannot reach the source for now waits in the
    /// queue, and shows meanwhile. The error is a message for the user.
    pub async fn update<R: Runtime>(&self, app: &AppHandle<R>, edit: TaskEdit) -> Result<(), String> {
        let (session, task, changes, seq, made_at, data) = {
            let mut inner = self.lock();
            let session = connected(&inner)?;
            if queue::is_temp(&edit.id) {
                return Err(queue::still_waiting(session.kind));
            }
            let gone = || format!("That task is no longer in {}.", session.kind.name());
            // Against the task as it shows: a change waiting to be sent counts,
            // and so does one on its way (it shows in the snapshot).
            let task = queue::shown_task(&inner, &edit.id).ok_or_else(gone)?;
            let changes = changes_for(&task, &edit)?;
            if let Some(reason) = move_refused(&changes, session.kind) {
                return Err(format!("Not changed. {reason}"));
            }
            if changes.is_empty() {
                return Ok(());
            }
            // Its place in the order, taken now: the moment the user made it.
            let (seq, made_at) = (inner.reserve(changes.len()), now_ms());
            if !inner.queue.is_empty() {
                Lane::enqueue(&mut inner, queued_changes(&task, &changes, made_at, seq), None);
                let data = task_data(&inner);
                drop(inner);
                self.queued(app, data);
                return Ok(());
            }
            let changed = preview_edit(&mut inner.snapshot, &edit);
            inner.previewed(seq, changed, None);
            (session, task, changes, seq, made_at, task_data(&inner))
        };
        emit(app, DATA_EVENT, data);

        let settle = |inner: &mut Inner, refused: &Refusals, mentioned: &HashSet<String>| {
            let mut touched = Touched::default();
            if !refused.is_empty() {
                // The source's answer already holds the truth for the tasks it mentions.
                inner.take_back(seq, mentioned);
            } else {
                inner.landed(seq);
                if !mentioned.contains(&edit.id) {
                    // The guess stays on show until a sync brings the real thing.
                    touched.stale = true;
                }
            }
            touched
        };
        // Should it not get through for now, or should changes made before it
        // wait to be sent by then, it joins the queue, which shows it.
        let wait = |inner: &mut Inner, error: Option<&ApiError>| {
            // The snapshot goes back to what the source said.
            inner.take_back(seq, &HashSet::new());
            let mut items = queued_changes(&task, &changes, made_at, seq);
            if let Some(error) = error {
                failed(&mut items, error, session.kind);
                inner.queue_blocked = true;
            }
            Lane::enqueue(inner, items, error);
        };
        match self.run_direct(app, &session, &changes, settle, wait).await {
            Ok(Outcome::Answered(refused)) => match changes.iter().find(|change| refused.contains_key(change.id())) {
                None => Ok(()),
                Some(change) => Err(refused_words(&refused, change.id(), session.kind)),
            },
            Ok(Outcome::Waiting { tried }) => {
                self.after_waiting(app, tried);
                Ok(())
            }
            Err(error) => {
                let data = {
                    let mut inner = self.lock();
                    // What is on show is another account's by now.
                    let held = inner.holds(&session);
                    (held && inner.take_back(seq, &HashSet::new())).then(|| task_data(&inner))
                };
                if let Some(data) = data {
                    emit(app, DATA_EVENT, data);
                }
                Err(format!("Not saved. {}", self.why_for(&session, &error)))
            }
        }
    }

    /// Changes several tasks in one go, such as moving every overdue task to
    /// today. Each change shows at once and they are sent together. Those that
    /// are refused are put back and returned with the reason, so the page can
    /// name them; those that cannot reach the source for now wait in the
    /// queue. The error is for when nothing could be tried.
    pub async fn update_many<R: Runtime>(&self, app: &AppHandle<R>, edits: Vec<TaskEdit>) -> Result<Vec<Unchanged>, String> {
        let mut unchanged: Vec<Unchanged> = Vec::new();
        let (session, planned, data) = {
            let mut inner = self.lock();
            let session = connected(&inner)?;
            let waiting = !inner.queue.is_empty();
            let mut planned: Vec<Planned> = Vec::new();
            for edit in &edits {
                match plan(&mut inner, edit, !waiting) {
                    Ok(Some(change)) => planned.push(change),
                    Ok(None) => {}
                    Err(stopped) => unchanged.push(stopped),
                }
            }
            if waiting && !planned.is_empty() {
                let items = planned.iter().flat_map(|each| queued_changes(&each.task, &each.changes, each.made_at, each.seq)).collect();
                Lane::enqueue(&mut inner, items, None);
                let data = task_data(&inner);
                drop(inner);
                self.queued(app, data);
                return Ok(unchanged);
            }
            (session, planned, task_data(&inner))
        };
        if planned.is_empty() {
            return Ok(unchanged);
        }
        emit(app, DATA_EVENT, data);

        for (number, batch) in planned.chunks(BATCH).enumerate() {
            // This request and those after it.
            let rest = &planned[number * BATCH..];
            let changes: Vec<Change> = batch.iter().flat_map(|each| each.changes.iter().cloned()).collect();
            let settle = |inner: &mut Inner, refused: &Refusals, mentioned: &HashSet<String>| {
                settle_edits(inner, batch, refused, mentioned)
            };
            // This request and the rest wait in the queue, in order, rather
            // than be tried over a connection that has just failed.
            let wait = |inner: &mut Inner, error: Option<&ApiError>| {
                let mut items = Vec::new();
                for (index, each) in rest.iter().enumerate() {
                    inner.take_back(each.seq, &HashSet::new());
                    let mut queued = queued_changes(&each.task, &each.changes, each.made_at, each.seq);
                    // Only this request was tried; the rest was not sent at all.
                    if let Some(error) = error.filter(|_| index < batch.len()) {
                        failed(&mut queued, error, session.kind);
                    }
                    items.extend(queued);
                }
                if error.is_some() {
                    inner.queue_blocked = true;
                }
                Lane::enqueue(inner, items, error);
            };
            match self.run_direct(app, &session, &changes, settle, wait).await {
                Ok(Outcome::Answered(refused)) => unchanged.extend(batch.iter().filter_map(|each| each.refusal(&refused))),
                Ok(Outcome::Waiting { tried }) => {
                    self.after_waiting(app, tried);
                    break;
                }
                Err(error) => {
                    // Nothing in this request is known to have taken effect,
                    // and the rest is not tried over a connection that has just failed.
                    let data = {
                        let mut inner = self.lock();
                        let mut any = false;
                        if inner.holds(&session) {
                            for each in rest {
                                any |= inner.take_back(each.seq, &HashSet::new());
                            }
                        }
                        any.then(|| task_data(&inner))
                    };
                    if let Some(data) = data {
                        emit(app, DATA_EVENT, data);
                    }
                    let reason = self.why_for(&session, &error);
                    unchanged.extend(rest.iter().map(|each| each.unchanged(reason.clone())));
                    break;
                }
            }
        }
        Ok(unchanged)
    }

    /// Adds a task. A source that reads the text (Todoist's Quick Add) takes
    /// the date, project, priority and labels out of it and leaves `due` and
    /// `project_id` aside; another takes those as given, with the priority
    /// (1 to 4) and the labels the quick-add parser read. Returns the task as
    /// the source made it, when it says, or, when the add waits in the queue,
    /// the temporary task that shows meanwhile (its id starts with
    /// `queue::TEMP_PREFIX`). The error is a message for the user.
    pub async fn add_with<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        text: String,
        due: Option<DueInput>,
        project_id: Option<String>,
        priority: Option<u8>,
        labels: Vec<String>,
    ) -> Result<Option<Task>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Type a task first.".to_string());
        }
        let session = connected(&self.lock())?;
        let source = self.sources.get(session.kind);
        if !source.capabilities().natural_language_add && due.as_ref().is_some_and(|due| !looks_like_a_date(&due.date)) {
            return Err("That date could not be read.".to_string());
        }
        let task = NewTask { text: text.to_string(), due, project_id, priority, labels };
        // Made once, and sent with every attempt to add this task.
        let key = Uuid::new_v4().to_string();
        let (seq, known) = {
            let mut inner = self.lock();
            // Its place in the order, taken now: the moment the user made it.
            let seq = inner.reserve(1);
            if !inner.queue.is_empty() {
                Lane::enqueue(&mut inner, vec![Queued::add(&key, task, now_ms()).ordered(seq)], None);
                let data = task_data(&inner);
                drop(inner);
                let temporary = temporary_in(&data, &key);
                self.queued(app, data);
                return Ok(temporary);
            }
            // Its first attempt: the tasks it cannot be, should the answer be lost.
            (seq, queue::known_now(&inner, &task.text))
        };

        let first_try = now_ms();
        match source.add(&session.token, task.clone(), &key).await {
            Ok(added) => {
                let data = {
                    let mut inner = self.lock();
                    let same_account = inner.holds(&session);
                    if let Some(task) = added.as_ref().filter(|_| same_account) {
                        // No add after it may take this task for its own.
                        queue::record_added(&mut inner, &task.id);
                    }
                    match &added {
                        Some(task) if same_account && inner.snapshot.is_loaded() && !task.checked && !task.is_deleted => {
                            inner.snapshot.tasks.insert(task.id.clone(), task.clone());
                            Some(task_data(&inner))
                        }
                        _ => None,
                    }
                };
                if let Some(data) = data {
                    emit(app, DATA_EVENT, data);
                }
                // The sync brings whatever the answer leaves out, such as a label
                // the text created, saves the cache and runs the filter again.
                self.refresh();
                Ok(added)
            }
            Err(error) => {
                // It may get through later: it joins the queue, in the same
                // step as the look that its tasks are still on show, so that
                // it cannot join the queue of tasks that have just left.
                let mut waiting = None;
                if queue::passes(&error) {
                    let mut inner = self.lock();
                    if inner.holds(&session) {
                        // Nor any task an add made while this one was on its way.
                        let mut known = known;
                        for id in &inner.added {
                            if !known.contains(id) {
                                known.push(id.clone());
                            }
                        }
                        known.sort();
                        let mut item = Queued::add(&key, task, first_try).ordered(seq).knowing(known);
                        item.failed(sentence(&error.describe(session.kind)), first_try);
                        // The request may have arrived without its answer coming back.
                        item.uncertain = true;
                        inner.queue_blocked = true;
                        Lane::enqueue(&mut inner, vec![item], Some(&error));
                        waiting = Some(task_data(&inner));
                    }
                }
                if let Some(data) = waiting {
                    let temporary = temporary_in(&data, &key);
                    self.queued_after_failure(app, data);
                    return Ok(temporary);
                }
                match &error {
                    ApiError::Unauthorized => self.token_rejected(app, &session),
                    ApiError::Setup(message) => self.setup_needed(app, &session, message),
                    _ => {}
                }
                Err(format!("Not added. {}", why(&error, session.kind)))
            }
        }
    }

    /// A task's description: the one it came with, for a source that sends
    /// descriptions with the tasks, or the one the source gives when asked.
    /// The error is a message for the user.
    pub async fn description<R: Runtime>(&self, app: &AppHandle<R>, id: &str) -> Result<Option<String>, String> {
        let (session, with_task) = {
            let inner = self.lock();
            let session = connected(&inner)?;
            let gone = || format!("That task is no longer in {}.", session.kind.name());
            // As it shows: notes changed while the source could not be reached count.
            let task = queue::shown_task(&inner, id).ok_or_else(gone)?;
            (session, task.description)
        };
        let source = self.sources.get(session.kind);
        if source.capabilities().descriptions == Descriptions::Inline {
            return Ok(Some(with_task).filter(|text| !text.is_empty()));
        }
        source.description(&session.token, id).await.map_err(|error| {
            match &error {
                ApiError::Unauthorized => self.token_rejected(app, &session),
                ApiError::Setup(message) => self.setup_needed(app, &session, message),
                _ => {}
            }
            format!("The description could not be read. {}", why(&error, session.kind))
        })
    }

    /// Tells the source at once about every ticked task it has not confirmed,
    /// and gives up after a few seconds. Returns how many ticked tasks could
    /// not be sent; they are kept, ticked, for another attempt. One the
    /// source refused counts as sent: the source has had its say. A task
    /// ticked while they are on their way stays ticked, for the next send.
    pub(super) async fn send_waiting_closes(&self) -> usize {
        let (session, pending) = {
            let inner = self.lock();
            let Some(session) = inner.session() else {
                return 0;
            };
            (session, inner.closing.unconfirmed())
        };
        if pending.is_empty() {
            return 0;
        }
        // Changes already on their way go out again under the same ids, which is harmless.
        let changes: Vec<Change> = pending.iter().map(|(_, change)| change.clone()).collect();
        let source = self.sources.get(session.kind);
        match tokio::time::timeout(self.timings.exit_timeout, source.send(&session.token, &changes)).await {
            Ok(Ok(refused)) => {
                let mut inner = self.lock();
                if !inner.holds(&session) {
                    return 0;
                }
                let now = now_ms();
                for (task_id, change) in &pending {
                    // Done with, whatever the answer. Only the ones sent: one
                    // ticked meanwhile is still to be sent.
                    inner.closing.finish(change.id());
                    if refused.contains_key(change.id()) {
                        continue;
                    }
                    // Kept for "done today", in the cache the next start reads.
                    if let Some(before) = inner.snapshot.tasks.get(task_id).cloned() {
                        inner.snapshot.record_close(before, now);
                    }
                    // A finished one-off task should not be in the cache the next start
                    // shows. A repeating one stays, and gets its new date from the first sync.
                    if !repeats(inner.snapshot.tasks.get(task_id)) {
                        inner.snapshot.remove_tree(task_id);
                    }
                }
                0
            }
            Ok(Err(error)) => {
                eprintln!("closing: {} ticked task(s) were not completed: {}", pending.len(), error.describe(session.kind));
                pending.len()
            }
            Err(_) => {
                eprintln!("closing: gave up waiting to complete {} ticked task(s)", pending.len());
                pending.len()
            }
        }
    }

    /// Sends changes together with a sync. When the source answers, the answer
    /// is folded in and `settle` updates whatever was waiting on the changes, in
    /// one step. Returns the changes the source refused. Nothing is sent once
    /// `session` is no longer the one the tasks on show belong to.
    pub(super) async fn run<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        session: &Session,
        changes: &[Change],
        settle: impl FnOnce(&mut Inner, &Refusals, &HashSet<String>) -> Touched,
    ) -> Result<Refusals, ApiError> {
        match self.exchange(app, session, changes, settle, None::<fn(&mut Inner, Option<&ApiError>)>).await? {
            Outcome::Answered(refused) => Ok(refused),
            // Nothing joins the queue without a `wait`.
            Outcome::Waiting { .. } => Ok(Refusals::new()),
        }
    }

    /// `run` for changes the user has just made, while nothing waited in the
    /// queue. Should something wait by the time they would go out (a change
    /// made before them that did not get through), they are not sent but go
    /// behind it; should they not get through for a reason that may pass,
    /// they wait too. Either way `wait` puts them in the queue, before any
    /// change made after them can be sent.
    pub(super) async fn run_direct<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        session: &Session,
        changes: &[Change],
        settle: impl FnOnce(&mut Inner, &Refusals, &HashSet<String>) -> Touched,
        wait: impl FnOnce(&mut Inner, Option<&ApiError>),
    ) -> Result<Outcome, ApiError> {
        self.exchange(app, session, changes, settle, Some(wait)).await
    }

    /// After changes sent at once joined the queue (`Outcome::Waiting`).
    pub(super) fn after_waiting<R: Runtime>(&self, app: &AppHandle<R>, tried: bool) {
        let data = task_data(&self.lock());
        if tried {
            self.queued_after_failure(app, data);
        } else {
            self.queued(app, data);
        }
    }

    async fn exchange<R: Runtime, W: FnOnce(&mut Inner, Option<&ApiError>)>(
        &self,
        app: &AppHandle<R>,
        session: &Session,
        changes: &[Change],
        settle: impl FnOnce(&mut Inner, &Refusals, &HashSet<String>) -> Touched,
        wait: Option<W>,
    ) -> Result<Outcome, ApiError> {
        let mut wait = wait;
        let gate = self.sync_gate.lock().await;
        // Read only now: a sync that was ahead in the queue has moved the sync token on.
        let cursor = {
            let mut inner = self.lock();
            if !inner.holds(session) {
                return Err(ApiError::Network(MOVED_ON.to_string()));
            }
            connected(&inner).map_err(|_| ApiError::Unauthorized)?;
            if !inner.queue.is_empty() {
                if let Some(wait) = wait.take() {
                    wait(&mut inner, None);
                    return Ok(Outcome::Waiting { tried: false });
                }
            }
            inner.snapshot.next_sync_token().to_string()
        };

        let source = self.sources.get(session.kind);
        let (delta, refused) = match source.apply(&session.token, &cursor, changes).await {
            Ok(answer) => answer,
            Err(error) => {
                // It may get through later: it joins the queue while the gate
                // is still held, so that no change made after it goes first.
                if queue::passes(&error) {
                    if let Some(wait) = wait.take() {
                        let mut inner = self.lock();
                        if inner.holds(session) {
                            wait(&mut inner, Some(&error));
                            drop(inner);
                            drop(gate);
                            return Ok(Outcome::Waiting { tried: true });
                        }
                    }
                }
                drop(gate);
                match &error {
                    ApiError::Unauthorized => self.token_rejected(app, session),
                    ApiError::Setup(message) => self.setup_needed(app, session, message),
                    _ => {}
                }
                return Err(error);
            }
        };
        let (delta, mut stale) = incremental_only(delta, &cursor);
        // The tasks the answer describes; for these it is the truth.
        let mentioned: HashSet<String> = delta.tasks.iter().map(|task| task.id.clone()).collect();
        let run_filter = self.absorb(app, session, delta, |inner| {
            let mut touched = settle(inner, &refused, &mentioned);
            stale |= touched.stale;
            // A change counts as one even where the answer matches what was already
            // on show: the cache is saved and the filter run again.
            touched.data = true;
            touched
        });
        drop(gate);

        if run_filter == Some(true) {
            self.fetch_filter(app).await;
        }
        self.emit_status(app);
        if stale {
            self.refresh();
        }
        Ok(Outcome::Answered(refused))
    }

    /// Whether the tasks on show are still the ones `session` asked for.
    pub(super) fn holds(&self, session: &Session) -> bool {
        self.lock().holds(session)
    }

    /// Why a change did not go through, for a change made for `session`.
    pub(super) fn why_for(&self, session: &Session, error: &ApiError) -> String {
        if self.holds(session) {
            why(error, session.kind)
        } else {
            MOVED_ON.to_string()
        }
    }
}

/// Commands sent on their own are answered with `full_sync` set and no tasks at
/// all. Should the answer to commands sent with an incremental sync ever look
/// like a full sync, folding it in could empty the snapshot. Such an answer is
/// used for the command results only: the sync token stays where it was, and
/// the regular sync reads what changed. Returns the answer to fold in, and
/// whether that sync is needed.
fn incremental_only(delta: SyncDelta, asked_with: &str) -> (SyncDelta, bool) {
    if delta.full_sync && asked_with != FULL_SYNC_TOKEN {
        (SyncDelta { sync_token: asked_with.to_string(), writes_only: delta.writes_only, ..SyncDelta::default() }, true)
    } else {
        (delta, false)
    }
}

/// With the source's answer in: the confirmed tasks are done with and the refused ones come back.
fn settle_closes(inner: &mut Inner, sent: &[Sent], refused: &Refusals, mentioned: &HashSet<String>) -> Touched {
    let mut touched = Touched::default();
    let now = now_ms();
    for each in sent {
        let accepted = !refused.contains_key(each.change.id());
        // Done: kept for "done today" as it was before, whatever happens to it below.
        if let Some(before) = each.before.clone().filter(|_| accepted) {
            inner.snapshot.record_close(before, now);
        }
        if accepted && !mentioned.contains(&each.task_id) && repeats(inner.snapshot.tasks.get(&each.task_id)) {
            // The answer normally describes the task itself. Where it does not,
            // only the source knows a repeating task's next date: keep the task
            // out of sight, rather than show it at its old date, and sync again.
            inner.closing.confirm(each.change.id());
            touched.stale = true;
            continue;
        }
        // `None`: not waiting any more, for instance because another account was connected.
        if inner.closing.finish(each.change.id()).is_none() || !accepted {
            continue;
        }
        if !mentioned.contains(&each.task_id) {
            // A finished one-off task the answer does not describe can simply go.
            inner.snapshot.remove_tree(&each.task_id);
        }
        // What left the snapshot leaves the filter result too, rather than wait
        // for the filter to be run again.
        if let Some(FilterResult { tasks: Some(tasks), .. }) = &mut inner.filter {
            let before = tasks.len();
            tasks.retain(|task| !each.tree.contains(&task.id) || inner.snapshot.tasks.contains_key(&task.id));
            touched.filter |= tasks.len() != before;
        }
    }
    touched
}

/// Works out one of several changes against the task as it shows and, with
/// `preview`, shows it at once in the snapshot (a change that joins the queue
/// shows from there). `Ok(None)` when the task is already as asked; `Err`
/// says why the change cannot be made at all.
fn plan(inner: &mut Inner, edit: &TaskEdit, preview: bool) -> Result<Option<Planned>, Unchanged> {
    if queue::is_temp(&edit.id) {
        let name = queue::overlay(&inner.snapshot.tasks, &inner.snapshot.projects, &inner.queue).tasks.remove(&edit.id).map(|task| task.content).unwrap_or_default();
        return Err(Unchanged { id: edit.id.clone(), name, reason: queue::still_waiting(inner.source) });
    }
    let Some(task) = queue::shown_task(inner, &edit.id) else {
        let reason = format!("It is no longer in {}.", inner.source.name());
        return Err(Unchanged { id: edit.id.clone(), name: String::new(), reason });
    };
    let changes = match changes_for(&task, edit) {
        Ok(changes) if changes.is_empty() => return Ok(None),
        Ok(changes) => match move_refused(&changes, inner.source) {
            Some(reason) => return Err(Unchanged { id: task.id, name: task.content, reason: reason.to_string() }),
            None => changes,
        },
        Err(reason) => return Err(Unchanged { id: task.id, name: task.content, reason }),
    };
    // Its place in the order, taken now: the moment the user made it.
    let (seq, made_at) = (inner.reserve(changes.len()), now_ms());
    if preview {
        let changed = preview_edit(&mut inner.snapshot, edit);
        inner.previewed(seq, changed, None);
    }
    Ok(Some(Planned { id: task.id.clone(), name: task.content.clone(), task, changes, seq, made_at }))
}

/// The changes of one edit as queue items, from `seq` on in the order, each
/// with the task as it showed when it was made: the edit's earlier changes
/// laid over the task.
fn queued_changes(task: &Task, changes: &[Change], made_at: u64, seq: u64) -> Vec<Queued> {
    let mut shown = task.clone();
    changes
        .iter()
        .zip(seq..)
        .map(|(change, seq)| {
            let base = shown.clone();
            queue::apply_fields(&mut shown, &change.kind);
            Queued::change(change.clone(), Some(base), None, made_at).ordered(seq)
        })
        .collect()
}

/// Each item's first attempt failed, for `error`.
fn failed(items: &mut [Queued], error: &ApiError, kind: SourceKind) {
    let (now, words) = (now_ms(), sentence(&error.describe(kind)));
    for item in items {
        item.failed(words.clone(), now);
    }
}

/// The temporary task an add waiting in the queue shows as.
fn temporary_in(data: &super::TaskData, key: &str) -> Option<Task> {
    let id = queue::temp_id(key);
    data.snapshot.tasks.iter().find(|task| task.id == id).cloned()
}

/// With the source's answer to several changes in: the refused ones are put back,
/// and a sync is asked for if the answer left out a task that was changed.
fn settle_edits(inner: &mut Inner, batch: &[Planned], refused: &Refusals, mentioned: &HashSet<String>) -> Touched {
    let mut touched = Touched::default();
    for each in batch {
        if each.changes.iter().any(|change| refused.contains_key(change.id())) {
            // The source's answer already holds the truth for the tasks it mentions.
            inner.take_back(each.seq, mentioned);
        } else {
            inner.landed(each.seq);
            if !mentioned.contains(&each.id) {
                // The guess stays on show until a sync brings the real thing.
                touched.stale = true;
            }
        }
    }
    touched
}

/// Why an edit is not made at all: it moves the task, and the source cannot
/// move tasks (`SourceKind::move_refusal`). Refused whole, before anything is
/// sent, since a rename sent beside a refused move would be half the edit.
fn move_refused(changes: &[Change], kind: SourceKind) -> Option<&'static str> {
    let moves = changes.iter().any(|change| matches!(change.kind, crate::source::ChangeKind::Move { .. }));
    kind.move_refusal().filter(|_| moves)
}

/// The changes that turn `task` into what `edit` asks for; none if it already is.
fn changes_for(task: &Task, edit: &TaskEdit) -> Result<Vec<Change>, String> {
    let content = match edit.content.as_deref().map(str::trim) {
        Some("") => return Err("A task needs a name.".to_string()),
        Some(content) if content != task.content => Some(content),
        _ => None,
    };
    let priority = edit.priority.map(|priority| priority.clamp(1, 4)).filter(|priority| *priority != task.priority);
    if let Some(Some(due)) = &edit.due {
        if !looks_like_a_date(&due.date) {
            return Err("That date could not be read.".to_string());
        }
    }
    let due = edit.due.as_ref().map(Option::as_ref);
    let description = edit.description.as_deref().filter(|description| *description != task.description);

    let mut changes: Vec<Change> = Change::update(&task.id, content, description, priority, due).into_iter().collect();
    if let Some(project_id) = edit.project_id.as_deref().filter(|id| task.project_id.as_deref() != Some(*id)) {
        changes.push(Change::move_to_project(&task.id, project_id));
    }
    Ok(changes)
}

/// Shows an edit before the source has confirmed it. Returns each task it touched
/// as it was and as it is now, so the change can be put back.
fn preview_edit(snapshot: &mut Snapshot, edit: &TaskEdit) -> Vec<(Task, Task)> {
    let Some(before) = snapshot.tasks.get(&edit.id).cloned() else {
        return Vec::new();
    };
    let mut changed: Vec<(Task, Task)> = Vec::new();
    let mut after = before.clone();
    if let Some(content) = edit.content.as_deref().map(str::trim).filter(|content| !content.is_empty()) {
        after.content = content.to_string();
    }
    if let Some(priority) = edit.priority {
        after.priority = priority.clamp(1, 4);
    }
    if let Some(due) = &edit.due {
        after.due = due.as_ref().map(DueInput::preview);
    }
    if let Some(description) = &edit.description {
        after.description = description.clone();
    }
    if let Some(project_id) = edit.project_id.as_ref().filter(|id| before.project_id.as_ref() != Some(*id)) {
        // The task becomes the last top-level task of the project, and its subtasks go with it.
        let last = snapshot
            .tasks
            .values()
            .filter(|task| task.project_id.as_ref() == Some(project_id) && task.parent_id.is_none())
            .map(|task| task.child_order)
            .max()
            .unwrap_or(0);
        after.project_id = Some(project_id.clone());
        after.section_id = None;
        after.parent_id = None;
        // A source's order may be as large as an i64 goes.
        after.child_order = last.saturating_add(1);
        for id in snapshot.descendants(&edit.id) {
            let subtask = snapshot.tasks[&id].clone();
            let mut moved = subtask.clone();
            moved.project_id = Some(project_id.clone());
            moved.section_id = None;
            changed.push((subtask, moved));
        }
    }
    changed.push((before, after));
    changed.retain(|(before, after)| before != after);
    for (_, after) in &changed {
        snapshot.tasks.insert(after.id.clone(), after.clone());
    }
    changed
}

/// Changes need a token that the source still accepts. Returns whom to send them for.
pub(super) fn connected(inner: &Inner) -> Result<Session, String> {
    match &inner.token {
        Some(token) if inner.auth == Auth::Ok => Ok(Session { kind: inner.source, token: token.clone(), generation: inner.generation }),
        _ => Err(format!("Connect your {} account first.", inner.source.name())),
    }
}

/// A task in the snapshot or, failing that, in the filter result on show.
pub(super) fn find_task<'a>(inner: &'a Inner, id: &str) -> Option<&'a Task> {
    inner.snapshot.tasks.get(id).or_else(|| {
        let tasks = inner.filter.as_ref()?.tasks.as_ref()?;
        tasks.iter().find(|task| task.id == id)
    })
}

fn repeats(task: Option<&Task>) -> bool {
    task.and_then(|task| task.due.as_ref()).is_some_and(|due| due.is_recurring)
}

/// `YYYY-MM-DD`, optionally followed by a time. Only a guard against sending nonsense.
fn looks_like_a_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    let day_ok = bytes.len() >= 10
        && bytes[..10].iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    day_ok && bytes.len() <= 32 && bytes[10..].iter().all(|byte| byte.is_ascii_digit() || b"T:.Z+-".contains(byte))
}

/// What the user is told of a refused change: one the source turned down
/// itself, before sending it, is not blamed on the service.
fn refused_words(refused: &Refusals, change_id: &str, kind: SourceKind) -> String {
    let reason = refused.get(change_id).map(|reason| sentence(reason)).unwrap_or_default();
    if refused.made_here(change_id) {
        format!("Not changed. {reason}")
    } else {
        format!("{} did not accept the change. {reason}", kind.name())
    }
}

/// Why a change did not go through, in a few words for the user, naming the source.
pub(super) fn why(error: &ApiError, kind: SourceKind) -> String {
    let name = kind.name();
    match error {
        ApiError::Unauthorized => format!("{name} no longer accepts the saved token."),
        ApiError::RateLimited(_) => format!("{name} is limiting requests. Try again in a minute."),
        ApiError::Rejected { message, .. } => sentence(message),
        ApiError::Server(_) => format!("{name} had a problem. Try again in a moment."),
        ApiError::Network(_) => format!("{name} could not be reached."),
        ApiError::Setup(message) => sentence(message),
    }
}

/// Tells a field that is absent (leave it alone) from one that is `null` (clear it).
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todoist::Command;
    use serde_json::{json, Value};

    fn task(value: Value) -> Task {
        serde_json::from_value(value).unwrap()
    }

    fn edit(value: Value) -> TaskEdit {
        serde_json::from_value(value).unwrap()
    }

    fn sent_as(changes: &[Change]) -> Vec<Value> {
        changes.iter().map(|change| serde_json::to_value(Command::from(change)).unwrap()).collect()
    }

    fn snapshot_of(tasks: Vec<Task>) -> Snapshot {
        let mut snapshot = Snapshot::default();
        snapshot.apply(SyncDelta { sync_token: "t1".into(), full_sync: true, tasks, ..SyncDelta::default() }, 100);
        snapshot
    }

    fn sent_for(task_id: &str, change: &Change, snapshot: &Snapshot) -> Sent {
        let mut tree = snapshot.descendants(task_id);
        tree.push(task_id.to_string());
        let before = snapshot.tasks.get(task_id).cloned();
        Sent { task_id: task_id.to_string(), change: change.clone(), name: task_id.to_string(), tree, before, seq: 0 }
    }

    /// An edit shown in `inner`'s snapshot as it goes out, under `seq`.
    fn shown_on_its_way(inner: &mut Inner, seq: u64, value: Value) {
        let changed = preview_edit(&mut inner.snapshot, &edit(value));
        inner.previewed(seq, changed, None);
    }

    #[test]
    fn an_edit_tells_a_missing_date_from_a_removed_one() {
        assert_eq!(edit(json!({ "id": "1" })).due, None);
        assert_eq!(edit(json!({ "id": "1", "due": null })).due, Some(None));
        let dated = edit(json!({ "id": "1", "due": { "date": "2026-11-12" }, "projectId": "p2" }));
        assert_eq!(dated.due.unwrap().unwrap().date, "2026-11-12");
        assert_eq!(dated.project_id.as_deref(), Some("p2"));
    }

    #[test]
    fn only_real_changes_become_commands() {
        let before = task(json!({ "id": "1", "content": "Call dentist", "priority": 1, "project_id": "home" }));

        let same = edit(json!({ "id": "1", "content": " Call dentist ", "priority": 1, "projectId": "home" }));
        assert!(changes_for(&before, &same).unwrap().is_empty());

        let all = edit(json!({ "id": "1", "content": "Call the dentist", "priority": 4, "due": null, "projectId": "work" }));
        let commands = sent_as(&changes_for(&before, &all).unwrap());
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0]["type"], "item_update");
        assert_eq!(commands[0]["args"], json!({ "id": "1", "content": "Call the dentist", "priority": 4, "due": null }));
        assert_eq!(commands[1]["type"], "item_move");
        assert_eq!(commands[1]["args"], json!({ "id": "1", "project_id": "work" }));

        let moved = sent_as(&changes_for(&before, &edit(json!({ "id": "1", "projectId": "work" }))).unwrap());
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0]["type"], "item_move");
    }

    #[test]
    fn a_description_is_changed_only_when_the_page_sends_another_one() {
        use crate::source::ChangeKind;
        let before = task(json!({ "id": "1", "content": "Call dentist", "description": "Ask about the bill" }));
        // An edit without one leaves it alone, as every edit did before.
        assert_eq!(edit(json!({ "id": "1", "content": "Call" })).description, None);
        assert!(changes_for(&before, &edit(json!({ "id": "1", "description": "Ask about the bill" }))).unwrap().is_empty());
        let changes = changes_for(&before, &edit(json!({ "id": "1", "description": "" }))).unwrap();
        assert_eq!(changes.len(), 1);
        match &changes[0].kind {
            ChangeKind::Update { description, content, .. } => assert_eq!((description.as_deref(), content.as_deref()), (Some(""), None)),
            other => panic!("{other:?}"),
        }
        let mut snapshot = snapshot_of(vec![before]);
        let changed = preview_edit(&mut snapshot, &edit(json!({ "id": "1", "description": "Bring the card" })));
        assert_eq!(changed.len(), 1);
        assert_eq!(snapshot.tasks["1"].description, "Bring the card");
    }

    #[test]
    fn an_empty_name_or_an_unreadable_date_is_stopped_before_sending() {
        let before = task(json!({ "id": "1", "content": "Call dentist" }));
        assert!(changes_for(&before, &edit(json!({ "id": "1", "content": "   " }))).is_err());
        assert!(changes_for(&before, &edit(json!({ "id": "1", "due": { "date": "tomorrow" } }))).is_err());
        for date in ["2026-11-12", "2026-11-12T09:00:00", "2026-11-12T08:00:00Z", "2026-11-12T09:00:00.000000"] {
            assert!(looks_like_a_date(date), "{date}");
        }
        for date in ["", "2026-11", "12/11/2026", "2026-11-12 09:00", "2026-11-12T09:00:00; drop"] {
            assert!(!looks_like_a_date(date), "{date}");
        }
    }

    #[test]
    fn an_edit_shows_at_once_and_can_be_put_back() {
        let original = task(json!({ "id": "1", "content": "Call dentist", "priority": 1, "project_id": "home" }));
        let mut inner = Inner::new(Some("token".into()), snapshot_of(vec![original.clone()]), None);
        let change = json!({ "id": "1", "content": "Call the dentist", "priority": 4, "due": { "date": "2026-11-12T09:00:00" } });

        shown_on_its_way(&mut inner, 1, change.clone());
        let shown = &inner.snapshot.tasks["1"];
        assert_eq!(shown.content, "Call the dentist");
        assert_eq!(shown.priority, 4);
        assert_eq!(shown.due.as_ref().unwrap().date, "2026-11-12T09:00:00");

        // A task the answer describes is left as the answer has it.
        assert!(!inner.take_back(1, &HashSet::from(["1".to_string()])));
        assert_eq!(inner.snapshot.tasks["1"].content, "Call the dentist");
        inner.snapshot.tasks.insert("1".into(), original.clone());

        shown_on_its_way(&mut inner, 2, change.clone());
        assert!(inner.take_back(2, &HashSet::new()));
        assert_eq!(inner.snapshot.tasks["1"], original);
        // Putting back twice does nothing.
        assert!(!inner.take_back(2, &HashSet::new()));
        // Nor does putting back a change the source has.
        shown_on_its_way(&mut inner, 3, change.clone());
        inner.landed(3);
        assert!(!inner.take_back(3, &HashSet::new()));
        assert_eq!(inner.snapshot.tasks["1"].content, "Call the dentist");

        // Over something newer, only what still shows the change is put back.
        inner.snapshot.tasks.insert("1".into(), original.clone());
        shown_on_its_way(&mut inner, 4, change);
        inner.snapshot.tasks.get_mut("1").unwrap().content = "Renamed elsewhere".into();
        assert!(inner.take_back(4, &HashSet::new()));
        let back = &inner.snapshot.tasks["1"];
        assert_eq!((back.content.as_str(), back.priority, back.due.is_none()), ("Renamed elsewhere", 1, true));
    }

    #[test]
    fn a_change_taken_back_leaves_what_a_later_one_on_its_way_shows_and_that_one_builds_on_the_value_from_before() {
        let original = task(json!({ "id": "1", "content": "Call dentist", "priority": 1, "project_id": "home" }));
        let mut inner = Inner::new(Some("token".into()), snapshot_of(vec![original.clone()]), None);
        // Renamed, and while that is on its way, given a priority.
        shown_on_its_way(&mut inner, 1, json!({ "id": "1", "content": "Call the dentist" }));
        shown_on_its_way(&mut inner, 2, json!({ "id": "1", "priority": 4 }));
        assert_eq!((inner.snapshot.tasks["1"].content.as_str(), inner.snapshot.tasks["1"].priority), ("Call the dentist", 4));

        // The rename does not get through: the name goes back, the priority stays on show.
        assert!(inner.take_back(1, &HashSet::new()));
        assert_eq!((inner.snapshot.tasks["1"].content.as_str(), inner.snapshot.tasks["1"].priority), ("Call dentist", 4));
        // Nor does the priority: the snapshot is what the source has, with neither.
        assert!(inner.take_back(2, &HashSet::new()));
        assert_eq!(inner.snapshot.tasks["1"], original);

        // The same field twice: taking back the first leaves the second's value.
        shown_on_its_way(&mut inner, 3, json!({ "id": "1", "content": "Call the dentist" }));
        shown_on_its_way(&mut inner, 4, json!({ "id": "1", "content": "Call the dentist today" }));
        assert!(!inner.take_back(3, &HashSet::new()));
        assert_eq!(inner.snapshot.tasks["1"].content, "Call the dentist today");
        assert!(inner.take_back(4, &HashSet::new()));
        assert_eq!(inner.snapshot.tasks["1"], original);
    }

    #[test]
    fn a_moved_task_goes_last_in_the_new_project_and_takes_its_subtasks() {
        let mut inner = Inner::new(
            Some("token".into()),
            snapshot_of(vec![
                task(json!({ "id": "1", "content": "parent", "project_id": "home", "section_id": "s1", "child_order": 1 })),
                task(json!({ "id": "2", "content": "child", "project_id": "home", "section_id": "s1", "parent_id": "1" })),
                task(json!({ "id": "3", "content": "already there", "project_id": "work", "child_order": 7 })),
            ]),
            None,
        );
        let changed = preview_edit(&mut inner.snapshot, &edit(json!({ "id": "1", "projectId": "work" })));
        assert_eq!(changed.len(), 2);
        inner.previewed(1, changed, None);
        let parent = &inner.snapshot.tasks["1"];
        assert_eq!((parent.project_id.as_deref(), parent.section_id.as_deref(), parent.child_order), (Some("work"), None, 8));
        let child = &inner.snapshot.tasks["2"];
        assert_eq!((child.project_id.as_deref(), child.parent_id.as_deref()), (Some("work"), Some("1")));

        assert!(inner.take_back(1, &HashSet::new()));
        assert_eq!(inner.snapshot.tasks["2"].project_id.as_deref(), Some("home"));
        let parent = &inner.snapshot.tasks["1"];
        assert_eq!((parent.project_id.as_deref(), parent.section_id.as_deref(), parent.child_order), (Some("home"), Some("s1"), 1));
    }

    #[test]
    fn a_task_moved_into_a_list_whose_last_order_is_the_largest_there_is_stays_last() {
        // The largest order there is must not overflow when a task goes after it.
        let mut snapshot = snapshot_of(vec![
            task(json!({ "id": "1", "content": "moving", "project_id": "home", "child_order": 1 })),
            task(json!({ "id": "2", "content": "already there", "project_id": "work", "child_order": i64::MAX })),
        ]);
        let changed = preview_edit(&mut snapshot, &edit(json!({ "id": "1", "projectId": "work" })));
        assert_eq!(changed.len(), 1);
        assert_eq!((snapshot.tasks["1"].project_id.as_deref(), snapshot.tasks["1"].child_order), (Some("work"), i64::MAX));
    }

    #[test]
    fn of_several_changes_the_refused_ones_are_put_back_and_named() {
        let overdue = snapshot_of(vec![
            task(json!({ "id": "1", "content": "Renew passport", "due": { "date": "2026-11-08" } })),
            task(json!({ "id": "2", "content": "Reply to Maria", "due": { "date": "2026-11-09T09:00:00" } })),
            task(json!({ "id": "3", "content": "Water the plants", "due": { "date": "2026-11-07", "string": "every day", "is_recurring": true } })),
            task(json!({ "id": "4", "content": "Due today already", "due": { "date": "2026-11-10" } })),
        ]);
        let mut inner = Inner::new(Some("token".into()), overdue, None);
        let edits = [
            edit(json!({ "id": "1", "due": { "date": "2026-11-10" } })),
            edit(json!({ "id": "2", "due": { "date": "2026-11-10T09:00:00" } })),
            edit(json!({ "id": "3", "due": { "date": "2026-11-10", "string": "every day", "is_recurring": true } })),
        ];
        let planned: Vec<Planned> = edits.iter().map(|edit| plan(&mut inner, edit, true).unwrap().unwrap()).collect();
        // All three show as moved before Todoist has answered.
        assert!(inner.snapshot.tasks.values().all(|task| task.due.as_ref().unwrap().date.starts_with("2026-11-10")));
        // One command each, and the repeating task is sent with its rule, so it goes on repeating.
        assert!(planned.iter().all(|each| each.changes.len() == 1));
        let repeating = sent_as(&planned[2].changes);
        assert_eq!(repeating[0]["args"]["due"], json!({ "date": "2026-11-10", "string": "every day", "is_recurring": true }));

        // Todoist refuses the second, describes the first in its answer and leaves the third out.
        let refused = Refusals::from([(planned[1].changes[0].id().to_string(), "Item not found".to_string())]);
        let touched = settle_edits(&mut inner, &planned, &refused, &HashSet::from(["1".to_string()]));

        assert_eq!(inner.snapshot.tasks["2"].due.as_ref().unwrap().date, "2026-11-09T09:00:00");
        assert_eq!(inner.snapshot.tasks["1"].due.as_ref().unwrap().date, "2026-11-10");
        // The third keeps its guess until a sync brings the real thing.
        assert!(touched.stale);
        assert!(inner.snapshot.tasks["3"].due.as_ref().unwrap().is_recurring);

        let failed: Vec<Unchanged> = planned.iter().filter_map(|each| each.refusal(&refused)).collect();
        assert_eq!(failed, [Unchanged { id: "2".into(), name: "Reply to Maria".into(), reason: "Item not found.".into() }]);
    }

    #[test]
    fn a_change_that_cannot_be_made_is_named_and_one_that_is_not_needed_is_skipped() {
        let mut inner = Inner::new(
            Some("token".into()),
            snapshot_of(vec![task(json!({ "id": "4", "content": "Due today already", "due": { "date": "2026-11-10" } }))]),
            None,
        );
        // Already as asked: nothing to send, and nothing to report.
        assert!(plan(&mut inner, &edit(json!({ "id": "4", "content": "Due today already" })), true).unwrap().is_none());

        let gone = plan(&mut inner, &edit(json!({ "id": "9", "due": { "date": "2026-11-10" } })), true).err().unwrap();
        assert_eq!(gone, Unchanged { id: "9".into(), name: String::new(), reason: "It is no longer in Todoist.".into() });

        let unreadable = plan(&mut inner, &edit(json!({ "id": "4", "due": { "date": "soon" } })), true).err().unwrap();
        assert_eq!(unreadable.name, "Due today already");
        assert_eq!(unreadable.reason, "That date could not be read.");
        // Neither left a mark on the snapshot.
        assert_eq!(inner.snapshot.tasks["4"].due.as_ref().unwrap().date, "2026-11-10");
    }

    #[test]
    fn an_answer_that_looks_like_a_full_sync_cannot_empty_the_snapshot() {
        let mut snapshot = snapshot_of(vec![task(json!({ "id": "1", "content": "kept" }))]);

        // What Todoist sends back for commands on their own: a full sync with nothing in it.
        let bare = SyncDelta { sync_token: "t9".into(), full_sync: true, ..SyncDelta::default() };
        let (delta, sync_again) = incremental_only(bare, "t1");
        assert!(sync_again);
        assert!(!delta.full_sync);
        snapshot.apply(delta, 200);
        assert!(snapshot.tasks.contains_key("1"));
        // The token has not moved, so the regular sync still gets everything since.
        assert_eq!(snapshot.next_sync_token(), "t1");

        // An ordinary answer is used as it is, and so is a full sync that was asked for.
        let ordinary = SyncDelta { sync_token: "t2".into(), ..SyncDelta::default() };
        assert!(!incremental_only(ordinary, "t1").1);
        let asked_for = SyncDelta { sync_token: "t2".into(), full_sync: true, ..SyncDelta::default() };
        let (delta, sync_again) = incremental_only(asked_for, FULL_SYNC_TOKEN);
        assert!(delta.full_sync && !sync_again);
    }

    #[test]
    fn ticked_tasks_wait_and_undo_only_reaches_the_ones_not_yet_sent() {
        let start = Instant::now();
        let mut closings = Closings::default();
        assert!(closings.add("1", start + Duration::from_secs(5), 1));
        assert!(!closings.add("1", start + Duration::from_secs(9), 2));
        assert!(closings.add("2", start + Duration::from_secs(7), 3));
        assert_eq!(closings.view(), [ClosingTask { id: "1".into(), undoable: true }, ClosingTask { id: "2".into(), undoable: true }]);

        assert!(closings.start_due(start + Duration::from_secs(4)).is_empty());
        let due = closings.start_due(start + Duration::from_secs(5));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0, "1");
        assert!(!closings.view()[0].undoable);
        // Not handed out twice.
        assert!(closings.start_due(start + Duration::from_secs(6)).is_empty());

        assert_eq!(closings.undo(), 1);
        assert_eq!(closings.view(), [ClosingTask { id: "1".into(), undoable: false }]);
        assert_eq!(closings.unconfirmed().len(), 1);
        assert_eq!(closings.finish(due[0].1.id()).as_deref(), Some("1"));
        assert!(closings.view().is_empty());
    }

    #[test]
    fn a_task_waiting_for_its_next_date_stays_hidden_until_a_sync_comes_in() {
        let now = Instant::now();
        let mut closings = Closings::default();
        closings.add("1", now, 1);
        closings.add("2", now + Duration::from_secs(5), 2);
        let due = closings.start_due(now);
        assert!(!closings.release_confirmed());

        closings.confirm(due[0].1.id());
        assert_eq!(closings.view()[0], ClosingTask { id: "1".into(), undoable: false });
        // Todoist already has it, so quitting need not send it again, and Undo cannot reach it.
        assert_eq!(closings.unconfirmed().iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["2"]);
        assert_eq!(closings.undo(), 1);

        assert!(closings.release_confirmed());
        assert!(closings.view().is_empty());
    }

    #[test]
    fn a_confirmed_close_is_done_with_and_a_refused_one_comes_back() {
        let snapshot = snapshot_of(vec![
            task(json!({ "id": "1", "content": "done", "project_id": "home" })),
            task(json!({ "id": "2", "content": "subtask of done", "project_id": "home", "parent_id": "1" })),
            task(json!({ "id": "3", "content": "refused", "project_id": "home" })),
        ]);
        let mut inner = Inner::new(Some("token".into()), snapshot, Some("today".into()));
        inner.filter = Some(FilterResult {
            source: SourceKind::Todoist,
            query: "today".into(),
            tasks: Some(inner.snapshot.tasks.values().cloned().collect()),
            error: None,
        });
        let now = Instant::now();
        inner.closing.add("1", now, 1);
        inner.closing.add("3", now, 2);
        let due = inner.closing.start_due(now);
        let sent: Vec<Sent> = due.iter().map(|(id, command, _)| sent_for(id, command, &inner.snapshot)).collect();

        // Todoist's answer left the tasks out, and refused the second command.
        let refused = Refusals::from([(sent[1].change.id().to_string(), "Item not found".to_string())]);
        let touched = settle_closes(&mut inner, &sent, &refused, &HashSet::new());

        assert!(inner.closing.view().is_empty());
        assert_eq!(inner.snapshot.tasks.keys().collect::<Vec<_>>(), ["3"]);
        let listed: Vec<&str> = inner.filter.as_ref().unwrap().tasks.as_ref().unwrap().iter().map(|task| task.id.as_str()).collect();
        assert_eq!(listed, ["3"]);
        assert!(touched.filter);
        assert!(!touched.stale);
        // What was done is remembered for "done today"; what was refused is not.
        let remembered: Vec<&str> = inner.snapshot.closed_here.iter().map(|each| each.task.content.as_str()).collect();
        assert_eq!(remembered, ["done"]);
    }

    #[test]
    fn a_repeating_task_is_remembered_with_the_date_that_was_done() {
        let repeating = task(json!({
            "id": "1", "content": "Water the plants", "project_id": "home",
            "due": { "date": "2026-11-09", "string": "every day", "is_recurring": true }
        }));
        let mut inner = Inner::new(Some("token".into()), snapshot_of(vec![repeating]), None);
        inner.closing.add("1", Instant::now(), 1);
        let due = inner.closing.start_due(Instant::now());
        let sent = vec![sent_for("1", &due[0].1, &inner.snapshot)];
        // The answer already moved the task on before the closes are settled.
        inner.snapshot.tasks.get_mut("1").unwrap().due.as_mut().unwrap().date = "2026-11-10".into();
        settle_closes(&mut inner, &sent, &Refusals::new(), &HashSet::from(["1".to_string()]));
        assert_eq!(inner.snapshot.closed_here.len(), 1);
        assert_eq!(inner.snapshot.closed_here[0].task.due.as_ref().unwrap().date, "2026-11-09");
        assert!(inner.closing.contains("1") == false);
    }

    #[test]
    fn a_repeating_task_waits_for_todoist_to_say_when_it_is_next_due() {
        let repeating = task(json!({
            "id": "1", "content": "Water the plants", "project_id": "home",
            "due": { "date": "2026-11-09", "string": "every day", "is_recurring": true }
        }));
        let mut inner = Inner::new(Some("token".into()), snapshot_of(vec![repeating]), None);
        let now = Instant::now();
        inner.closing.add("1", now, 1);
        let due = inner.closing.start_due(now);
        let sent = vec![sent_for("1", &due[0].1, &inner.snapshot)];

        // The answer left the task out: it must neither be removed nor show at its old date.
        let touched = settle_closes(&mut inner, &sent, &Refusals::new(), &HashSet::new());
        assert!(inner.snapshot.tasks.contains_key("1"));
        assert!(touched.stale);
        assert_eq!(inner.closing.view(), [ClosingTask { id: "1".into(), undoable: false }]);
        // The sync that follows brings the new date and lets the task show again.
        assert!(inner.closing.release_confirmed());

        // When the answer does describe the task, there is nothing to wait for.
        inner.closing.add("1", now, 2);
        let due = inner.closing.start_due(now);
        let sent = vec![sent_for("1", &due[0].1, &inner.snapshot)];
        let touched = settle_closes(&mut inner, &sent, &Refusals::new(), &HashSet::from(["1".to_string()]));
        assert!(!touched.stale);
        assert!(inner.closing.view().is_empty());
        assert!(inner.snapshot.tasks.contains_key("1"));
    }
}
