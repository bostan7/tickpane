//! What the user does to tasks from the widget: ticking them off, adding them
//! and editing them. Each change shows at once and is then sent to the
//! source, whose answer replaces the guess. The source stays the only source
//! of truth.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde::{Deserialize, Deserializer, Serialize};
use tauri::{AppHandle, Manager, Runtime};

use super::{emit, now_ms, sentence, task_data, Auth, FilterResult, Inner, Session, SyncEngine, Touched, DATA_EVENT};
use crate::source::model::{ApiError, DueInput, Refusals, SyncDelta, Task, FULL_SYNC_TOKEN};
use crate::source::{Change, Descriptions, NewTask, SourceKind};
use crate::store::Snapshot;

/// A timer may fire a hair early; a close this near its time is sent anyway.
const TIMER_SLACK: Duration = Duration::from_millis(100);
const NOTICE_EVENT: &str = "task-notice";
/// How many changes go into one request when several tasks are changed at
/// once. Todoist takes up to 100 commands, and a change can need two.
const BATCH: usize = 50;
/// Why a change was not made: the widget was put to another source or
/// account between the change and its sending.
const MOVED_ON: &str = "The widget was switched to another source or account before this could be sent.";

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
    changes: Vec<Change>,
    /// Each task the change touched, as it was and as it shows now.
    changed: Vec<(Task, Task)>,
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

/// Tells the page that tasks it had hidden as done are back, and why.
#[derive(Clone, Serialize)]
struct Notice {
    /// The names of the tasks, as the source holds them.
    tasks: Vec<String>,
    reason: String,
}

/// One ticked task on its way to being completed.
struct Closing {
    task_id: String,
    /// Made when the task is ticked and reused for every attempt, so that no
    /// attempt can complete a repeating task twice.
    change: Change,
    stage: Stage,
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
    fn add(&mut self, task_id: &str, send_at: Instant) -> bool {
        if self.0.iter().any(|closing| closing.task_id == task_id) {
            return false;
        }
        self.0.push(Closing { task_id: task_id.to_string(), change: Change::close(task_id), stage: Stage::Waiting(send_at) });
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

    /// Marks the tasks whose wait is over as being sent, and returns them with their changes.
    fn start_due(&mut self, now: Instant) -> Vec<(String, Change)> {
        let mut due = Vec::new();
        for closing in &mut self.0 {
            if matches!(closing.stage, Stage::Waiting(at) if at <= now) {
                closing.stage = Stage::Sending;
                due.push((closing.task_id.clone(), closing.change.clone()));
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
}

impl SyncEngine {
    /// Hides a task as done and tells the source a few seconds later, unless
    /// `undo_complete` comes first.
    pub fn complete<R: Runtime>(&self, app: &AppHandle<R>, task_id: String) -> Result<(), String> {
        let undo_window = self.timings.undo_window;
        let data = {
            let mut inner = self.lock();
            connected(&inner)?;
            if !inner.closing.add(&task_id, Instant::now() + undo_window) {
                return Ok(());
            }
            task_data(&inner)
        };
        emit(app, DATA_EVENT, data);

        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(undo_window).await;
            app.state::<SyncEngine>().send_closes(&app).await;
        });
        Ok(())
    }

    /// Whether the widget holds this task: in the snapshot, or in the filter result on show.
    pub fn has_task(&self, id: &str) -> bool {
        find_task(&self.lock(), id).is_some()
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

    /// Tells the source about the ticked tasks whose Undo window has passed.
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
            let sent: Vec<Sent> = due
                .into_iter()
                .map(|(task_id, change)| {
                    let before = find_task(&inner, &task_id).cloned();
                    let name = before.as_ref().map(|task| task.content.clone()).unwrap_or_default();
                    let mut tree = inner.snapshot.descendants(&task_id);
                    tree.push(task_id.clone());
                    Sent { task_id, change, name, tree, before }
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
        let mut outcome = self.run(app, &session, &changes, settle).await;
        if matches!(outcome, Err(ApiError::Network(_))) && self.holds(&session) {
            // The same change ids go out again, so an attempt that did arrive is not repeated.
            tokio::time::sleep(self.timings.retry_delay).await;
            outcome = self.run(app, &session, &changes, settle).await;
        }
        // Another source or account by now: switching and disconnecting have
        // already sent or dropped what was ticked.
        if !self.holds(&session) {
            return;
        }

        let (back, reason): (Vec<&Sent>, String) = match outcome {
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
    /// it does not go through. The error is a message for the user.
    pub async fn update<R: Runtime>(&self, app: &AppHandle<R>, edit: TaskEdit) -> Result<(), String> {
        let (session, changes, changed, data) = {
            let mut inner = self.lock();
            let session = connected(&inner)?;
            let gone = || format!("That task is no longer in {}.", session.kind.name());
            let task = find_task(&inner, &edit.id).cloned().ok_or_else(gone)?;
            let changes = changes_for(&task, &edit)?;
            if changes.is_empty() {
                return Ok(());
            }
            let changed = preview_edit(&mut inner.snapshot, &edit);
            (session, changes, changed, task_data(&inner))
        };
        emit(app, DATA_EVENT, data);

        let settle = |inner: &mut Inner, refused: &Refusals, mentioned: &HashSet<String>| {
            let mut touched = Touched::default();
            if !refused.is_empty() {
                // The source's answer already holds the truth for the tasks it mentions.
                put_back(&mut inner.snapshot, &changed, mentioned);
            } else if !mentioned.contains(&edit.id) {
                // The guess stays on show until a sync brings the real thing.
                touched.stale = true;
            }
            touched
        };
        match self.run(app, &session, &changes, settle).await {
            Ok(refused) => match changes.iter().find(|change| refused.contains_key(change.id())) {
                None => Ok(()),
                Some(change) => Err(refused_words(&refused, change.id(), session.kind)),
            },
            Err(error) => {
                let data = {
                    let mut inner = self.lock();
                    // What is on show is another account's by now.
                    let held = inner.holds(&session);
                    (held && put_back(&mut inner.snapshot, &changed, &HashSet::new())).then(|| task_data(&inner))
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
    /// do not go through are put back and returned with the reason, so the
    /// page can name them. The error is for when nothing could be tried.
    pub async fn update_many<R: Runtime>(&self, app: &AppHandle<R>, edits: Vec<TaskEdit>) -> Result<Vec<Unchanged>, String> {
        let mut unchanged: Vec<Unchanged> = Vec::new();
        let (session, planned, data) = {
            let mut inner = self.lock();
            let session = connected(&inner)?;
            let mut planned: Vec<Planned> = Vec::new();
            for edit in &edits {
                match plan(&mut inner, edit) {
                    Ok(Some(change)) => planned.push(change),
                    Ok(None) => {}
                    Err(stopped) => unchanged.push(stopped),
                }
            }
            (session, planned, task_data(&inner))
        };
        if planned.is_empty() {
            return Ok(unchanged);
        }
        emit(app, DATA_EVENT, data);

        let mut batches = planned.chunks(BATCH);
        while let Some(batch) = batches.next() {
            let changes: Vec<Change> = batch.iter().flat_map(|each| each.changes.iter().cloned()).collect();
            let settle = |inner: &mut Inner, refused: &Refusals, mentioned: &HashSet<String>| {
                settle_edits(inner, batch, refused, mentioned)
            };
            match self.run(app, &session, &changes, settle).await {
                Ok(refused) => unchanged.extend(batch.iter().filter_map(|each| each.refusal(&refused))),
                Err(error) => {
                    // Nothing in this request is known to have taken effect,
                    // and the rest is not tried over a connection that has just failed.
                    let rest: Vec<&Planned> = batch.iter().chain(batches.by_ref().flatten()).collect();
                    let data = {
                        let mut inner = self.lock();
                        let mut any = false;
                        if inner.holds(&session) {
                            for each in &rest {
                                any |= put_back(&mut inner.snapshot, &each.changed, &HashSet::new());
                            }
                        }
                        any.then(|| task_data(&inner))
                    };
                    if let Some(data) = data {
                        emit(app, DATA_EVENT, data);
                    }
                    let reason = self.why_for(&session, &error);
                    unchanged.extend(rest.iter().map(|each| each.unchanged(reason.clone())));
                }
            }
        }
        Ok(unchanged)
    }

    /// Adds a task. A source that reads the text (Todoist's Quick Add) takes
    /// the date, project, priority and labels out of it and leaves `due` and
    /// `project_id` aside; another takes those as given. Returns the task as
    /// the source made it, when it says. The error is a message for the user.
    pub async fn add<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        text: String,
        due: Option<DueInput>,
        project_id: Option<String>,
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
        let task = NewTask { text: text.to_string(), due, project_id };

        match source.add(&session.token, task).await {
            Ok(added) => {
                let data = {
                    let mut inner = self.lock();
                    let same_account = inner.holds(&session);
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
            let task = find_task(&inner, id).ok_or_else(gone)?;
            (session, task.description.clone())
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

    /// Before the app closes: tells the source about every ticked task it has
    /// not confirmed, without the Undo wait. Blocks for a few seconds at most.
    ///
    /// This is also what stands between a task ticked a moment ago and
    /// Windows shutting down: Windows waits for the app's answer to its
    /// end-of-session message for about five seconds, and the exit timeout
    /// keeps this inside that.
    pub fn finish_closes(&self) {
        // What could not be sent is lost with the app; it was said in the log.
        let _unsent = tauri::async_runtime::block_on(self.send_waiting_closes());
    }

    /// Tells the source at once about every ticked task it has not confirmed,
    /// and gives up after a few seconds. Returns how many ticked tasks could
    /// not be sent; they are kept, ticked, for another attempt. One the
    /// source refused counts as sent: the source has had its say.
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
                inner.closing.clear();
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
        let gate = self.sync_gate.lock().await;
        // Read only now: a sync that was ahead in the queue has moved the sync token on.
        let cursor = {
            let inner = self.lock();
            if !inner.holds(session) {
                return Err(ApiError::Network(MOVED_ON.to_string()));
            }
            connected(&inner).map_err(|_| ApiError::Unauthorized)?;
            inner.snapshot.next_sync_token().to_string()
        };

        let source = self.sources.get(session.kind);
        let (delta, refused) = match source.apply(&session.token, &cursor, changes).await {
            Ok(answer) => answer,
            Err(error) => {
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
        Ok(refused)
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

/// Works out one of several changes and shows it at once. `Ok(None)` when the
/// task is already as asked; `Err` says why the change cannot be made at all.
fn plan(inner: &mut Inner, edit: &TaskEdit) -> Result<Option<Planned>, Unchanged> {
    let Some(task) = find_task(inner, &edit.id).cloned() else {
        let reason = format!("It is no longer in {}.", inner.source.name());
        return Err(Unchanged { id: edit.id.clone(), name: String::new(), reason });
    };
    let changes = match changes_for(&task, edit) {
        Ok(changes) if changes.is_empty() => return Ok(None),
        Ok(changes) => changes,
        Err(reason) => return Err(Unchanged { id: task.id, name: task.content, reason }),
    };
    let changed = preview_edit(&mut inner.snapshot, edit);
    Ok(Some(Planned { id: task.id, name: task.content, changes, changed }))
}

/// With the source's answer to several changes in: the refused ones are put back,
/// and a sync is asked for if the answer left out a task that was changed.
fn settle_edits(inner: &mut Inner, batch: &[Planned], refused: &Refusals, mentioned: &HashSet<String>) -> Touched {
    let mut touched = Touched::default();
    for each in batch {
        if each.changes.iter().any(|change| refused.contains_key(change.id())) {
            // The source's answer already holds the truth for the tasks it mentions.
            put_back(&mut inner.snapshot, &each.changed, mentioned);
        } else if !mentioned.contains(&each.id) {
            // The guess stays on show until a sync brings the real thing.
            touched.stale = true;
        }
    }
    touched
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

/// Undoes `preview_edit` for the tasks that still look the way it left them,
/// skipping those in `except`. Returns whether anything was put back.
fn put_back(snapshot: &mut Snapshot, changed: &[(Task, Task)], except: &HashSet<String>) -> bool {
    let mut any = false;
    for (before, after) in changed {
        if !except.contains(&before.id) && snapshot.tasks.get(&before.id) == Some(after) {
            snapshot.tasks.insert(before.id.clone(), before.clone());
            any = true;
        }
    }
    any
}

/// Changes need a token that the source still accepts. Returns whom to send them for.
pub(super) fn connected(inner: &Inner) -> Result<Session, String> {
    match &inner.token {
        Some(token) if inner.auth == Auth::Ok => Ok(Session { kind: inner.source, token: token.clone(), generation: inner.generation }),
        _ => Err(format!("Connect your {} account first.", inner.source.name())),
    }
}

/// A task in the snapshot or, failing that, in the filter result on show.
fn find_task<'a>(inner: &'a Inner, id: &str) -> Option<&'a Task> {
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
        Sent { task_id: task_id.to_string(), change: change.clone(), name: task_id.to_string(), tree, before }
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
        let mut snapshot = snapshot_of(vec![original.clone()]);
        let change = edit(json!({ "id": "1", "content": "Call the dentist", "priority": 4, "due": { "date": "2026-11-12T09:00:00" } }));

        let changed = preview_edit(&mut snapshot, &change);
        let shown = &snapshot.tasks["1"];
        assert_eq!(shown.content, "Call the dentist");
        assert_eq!(shown.priority, 4);
        assert_eq!(shown.due.as_ref().unwrap().date, "2026-11-12T09:00:00");

        // A task the answer describes is left as the answer has it.
        assert!(!put_back(&mut snapshot, &changed, &HashSet::from(["1".to_string()])));
        assert!(put_back(&mut snapshot, &changed, &HashSet::new()));
        assert_eq!(snapshot.tasks["1"], original);
        // Putting back twice, or over something newer, does nothing.
        assert!(!put_back(&mut snapshot, &changed, &HashSet::new()));
    }

    #[test]
    fn a_moved_task_goes_last_in_the_new_project_and_takes_its_subtasks() {
        let mut snapshot = snapshot_of(vec![
            task(json!({ "id": "1", "content": "parent", "project_id": "home", "section_id": "s1", "child_order": 1 })),
            task(json!({ "id": "2", "content": "child", "project_id": "home", "section_id": "s1", "parent_id": "1" })),
            task(json!({ "id": "3", "content": "already there", "project_id": "work", "child_order": 7 })),
        ]);
        let changed = preview_edit(&mut snapshot, &edit(json!({ "id": "1", "projectId": "work" })));
        assert_eq!(changed.len(), 2);
        let parent = &snapshot.tasks["1"];
        assert_eq!((parent.project_id.as_deref(), parent.section_id.as_deref(), parent.child_order), (Some("work"), None, 8));
        let child = &snapshot.tasks["2"];
        assert_eq!((child.project_id.as_deref(), child.parent_id.as_deref()), (Some("work"), Some("1")));

        assert!(put_back(&mut snapshot, &changed, &HashSet::new()));
        assert_eq!(snapshot.tasks["2"].project_id.as_deref(), Some("home"));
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
        let planned: Vec<Planned> = edits.iter().map(|edit| plan(&mut inner, edit).unwrap().unwrap()).collect();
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
        assert!(plan(&mut inner, &edit(json!({ "id": "4", "content": "Due today already" }))).unwrap().is_none());

        let gone = plan(&mut inner, &edit(json!({ "id": "9", "due": { "date": "2026-11-10" } }))).err().unwrap();
        assert_eq!(gone, Unchanged { id: "9".into(), name: String::new(), reason: "It is no longer in Todoist.".into() });

        let unreadable = plan(&mut inner, &edit(json!({ "id": "4", "due": { "date": "soon" } }))).err().unwrap();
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
        assert!(closings.add("1", start + Duration::from_secs(5)));
        assert!(!closings.add("1", start + Duration::from_secs(9)));
        assert!(closings.add("2", start + Duration::from_secs(7)));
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
        closings.add("1", now);
        closings.add("2", now + Duration::from_secs(5));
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
            query: "today".into(),
            tasks: Some(inner.snapshot.tasks.values().cloned().collect()),
            error: None,
        });
        let now = Instant::now();
        inner.closing.add("1", now);
        inner.closing.add("3", now);
        let due = inner.closing.start_due(now);
        let sent: Vec<Sent> = due.iter().map(|(id, command)| sent_for(id, command, &inner.snapshot)).collect();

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
        inner.closing.add("1", Instant::now());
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
        inner.closing.add("1", now);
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
        inner.closing.add("1", now);
        let due = inner.closing.start_due(now);
        let sent = vec![sent_for("1", &due[0].1, &inner.snapshot)];
        let touched = settle_closes(&mut inner, &sent, &Refusals::new(), &HashSet::from(["1".to_string()]));
        assert!(!touched.stale);
        assert!(inner.closing.view().is_empty());
        assert!(inner.snapshot.tasks.contains_key("1"));
    }
}
