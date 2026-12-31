//! Changes that could not reach the source yet: one queue per source, kept on
//! disk, laid over the snapshot so that they show at once, and sent in order
//! once the source answers again.
//!
//! - A write goes out exactly as before while the queue is empty. Only a
//!   failure that may pass (no connection, a rate limit, a server error or
//!   timeout) puts it in the queue. While the queue holds anything, every new
//!   write joins it at the end, to keep the order, and a flush starts.
//! - The snapshot stays what the service last said. What the page is sent is
//!   the snapshot with the queue laid over it (`overlay`), and every write is
//!   worked out against the tasks as they show (`shown_one`).
//! - Before an item is sent it is checked against the fresh snapshot
//!   (`resolve`): what was done or changed elsewhere meanwhile is not sent
//!   over it, and the user is told.
//! - The file is written after every change to the queue, and at exit before
//!   anything is sent; a restart reads it back.
//! - The queue is in the order the user made the changes (`Queued::seq`, a
//!   number taken when the change is made), not in the order their requests
//!   failed, and not by the PC's clock, which can step back.
//!
//! Nothing here knows a service. Each source says in its own code how it
//! keeps a change or an add that is sent twice from being made twice.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};

use super::actions::{connected, find_task, why, Notice, BATCH, NOTICE_EVENT};
use super::done::{restored_here, TakenBack};
use super::{emit, now_ms, sentence, task_data, FilterResult, Inner, Lane, Session, SyncEngine, Touched, DATA_EVENT};
use crate::diagnostics;
use crate::source::model::{moment_of, ApiError, Due, DueInput, Project, Refusals, Task};
use crate::source::{Change, ChangeKind, NewTask, SourceKind};
use crate::store::descendants_in;

/// 1: the first shape. A file of another version is kept aside, unread.
const VERSION: u32 = 1;
/// The id of a task still waiting to be added starts with this
/// (`PENDING_PREFIX` in src/lib/pending.ts).
pub const TEMP_PREFIX: &str = "pending:";
/// An add whose answer may have been lost is looked for from this long
/// before its first attempt, for a PC clock a little ahead of the service's.
const FIND_MARGIN_MS: u64 = 120_000;
/// A queue file that cannot be read (another program, such as a virus
/// scanner, holding it a moment) is tried this many times, this far apart,
/// before it is kept aside.
const READ_TRIES: u32 = 3;
const READ_WAIT: Duration = Duration::from_millis(100);
/// Names tried for a file kept aside, at most.
const MAX_ASIDE: u32 = 1000;

/// One change waiting to be sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Queued {
    /// A UUID: the change's own id, or the key an add is sent with every time.
    pub id: String,
    /// When the change was made, in Unix milliseconds: for the pending list.
    pub made_at: u64,
    /// Its place in the order the user made the changes: a number taken from
    /// a counter that only goes up, when the change is made (the PC's clock
    /// can step back). The queue is kept, and sent, in this order. 0 in a
    /// file written before it was kept, which is put in order by `made_at`.
    #[serde(default)]
    pub seq: u64,
    pub op: QueuedOp,
    #[serde(default)]
    pub attempts: u32,
    /// Why the last attempt failed, as a sentence naming the source (no task names).
    #[serde(default)]
    pub last_error: Option<String>,
    /// When it was first tried, in Unix milliseconds.
    #[serde(default)]
    pub first_try_at: Option<u64>,
    /// An attempt may have reached the service without its answer coming back.
    #[serde(default)]
    pub uncertain: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "type")]
pub enum QueuedOp {
    /// `base` is the task as it showed when the change was made (the snapshot
    /// with the earlier queued changes laid over it), `None` for a completed
    /// task brought back, which `show` then holds as it will show again.
    Change {
        change: Change,
        #[serde(default)]
        base: Option<Task>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show: Option<Task>,
        /// For a restore: when the completion it takes back was made (Unix
        /// ms). That completion stays out of "done today" while it waits.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        completed_at: Option<u64>,
        /// And when that completion was noted here, if it was made here (Unix
        /// ms): the source's clock and this PC's differ. New in 1.0.2, and
        /// passed over by the versions before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        noted_at: Option<u64>,
    },
    /// A task to add, shown meanwhile under `temp_id` (`TEMP_PREFIX` and a UUID).
    Add {
        temp_id: String,
        task: NewTask,
        /// The tasks it is not, should its answer be lost: those with its
        /// name the widget knew of just before its first attempt, and those
        /// that adds before it made or found. `None` until its first attempt
        /// (and in a file written before this was kept).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        known_at_first_try: Option<Vec<String>>,
    },
}

impl Queued {
    /// A change, in no place in the order yet: `ordered` gives it one, else
    /// it goes last when it joins the queue.
    pub fn change(change: Change, base: Option<Task>, show: Option<Task>, made_at: u64) -> Queued {
        let op = QueuedOp::Change { change: change.clone(), base, show, completed_at: None, noted_at: None };
        Queued { id: change.id, made_at, seq: 0, op, attempts: 0, last_error: None, first_try_at: None, uncertain: false }
    }

    /// An add, under the key it is sent with on every attempt.
    pub fn add(key: &str, task: NewTask, made_at: u64) -> Queued {
        let op = QueuedOp::Add { temp_id: temp_id(key), task, known_at_first_try: None };
        Queued { id: key.to_string(), made_at, seq: 0, op, attempts: 0, last_error: None, first_try_at: None, uncertain: false }
    }

    /// The same, in its place in the order the user made the changes.
    pub fn ordered(mut self, seq: u64) -> Queued {
        self.seq = seq;
        self
    }

    /// A restore, of that completion.
    pub fn restoring(mut self, taken: &TakenBack) -> Queued {
        if let QueuedOp::Change { completed_at, noted_at, .. } = &mut self.op {
            (*completed_at, *noted_at) = (taken.at, taken.noted);
        }
        self
    }

    /// The completion it takes back, if it is a restore.
    fn takes_back(&self) -> Option<TakenBack> {
        let QueuedOp::Change { change, completed_at, noted_at, .. } = &self.op else { return None };
        let repeats = match change.kind {
            ChangeKind::Uncomplete { .. } => false,
            ChangeKind::UncompleteOccurrence { .. } => true,
            _ => return None,
        };
        Some(TakenBack { id: task_of(&change.kind).to_string(), at: *completed_at, noted: *noted_at, made: self.made_at, repeats })
    }

    /// An add tried once already, which is not any of these tasks.
    pub fn knowing(mut self, ids: Vec<String>) -> Queued {
        if let QueuedOp::Add { known_at_first_try, .. } = &mut self.op {
            *known_at_first_try = Some(ids);
        }
        self
    }

    /// The task it is about: the task's id, or the temporary one of a task to add.
    pub fn task_id(&self) -> &str {
        match &self.op {
            QueuedOp::Change { change, .. } => task_of(&change.kind),
            QueuedOp::Add { temp_id, .. } => temp_id,
        }
    }

    pub fn kind(&self) -> PendingKind {
        match &self.op {
            QueuedOp::Add { .. } => PendingKind::Add,
            QueuedOp::Change { change, .. } => match change.kind {
                ChangeKind::Close { .. } => PendingKind::Close,
                ChangeKind::Update { .. } => PendingKind::Edit,
                ChangeKind::Move { .. } => PendingKind::Move,
                ChangeKind::Uncomplete { .. } | ChangeKind::UncompleteOccurrence { .. } => PendingKind::Restore,
            },
        }
    }

    /// What it does, in a word, for the log.
    pub fn word(&self) -> &'static str {
        match &self.op {
            QueuedOp::Add { .. } => "add",
            QueuedOp::Change { change, .. } => word_of(&change.kind),
        }
    }

    /// An attempt did not go through, for `error` (a sentence).
    pub fn failed(&mut self, error: String, now: u64) {
        self.attempts = self.attempts.saturating_add(1);
        self.last_error = Some(error);
        self.first_try_at.get_or_insert(now);
    }

    fn is_close_of(&self, task_id: &str) -> bool {
        matches!(&self.op, QueuedOp::Change { change, .. } if matches!(&change.kind, ChangeKind::Close { task_id: id } if id == task_id))
    }
}

/// The temporary id a task to add shows under.
pub fn temp_id(key: &str) -> String {
    format!("{TEMP_PREFIX}{key}")
}

pub fn is_temp(id: &str) -> bool {
    id.starts_with(TEMP_PREFIX)
}

pub fn task_of(kind: &ChangeKind) -> &str {
    match kind {
        ChangeKind::Close { task_id }
        | ChangeKind::Update { task_id, .. }
        | ChangeKind::Move { task_id, .. }
        | ChangeKind::Uncomplete { task_id }
        | ChangeKind::UncompleteOccurrence { task_id, .. } => task_id,
    }
}

pub fn word_of(kind: &ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Close { .. } => "close",
        ChangeKind::Update { .. } => "update",
        ChangeKind::Move { .. } => "move",
        ChangeKind::Uncomplete { .. } => "uncomplete",
        ChangeKind::UncompleteOccurrence { .. } => "uncomplete-occurrence",
    }
}

/// An error that may pass by itself: the change waits in the queue.
pub fn passes(error: &ApiError) -> bool {
    matches!(error, ApiError::Network(_) | ApiError::RateLimited(_) | ApiError::Server(_))
}

/// The kind of an error, in a word, for the log: never its text.
pub fn error_kind(error: &ApiError) -> &'static str {
    match error {
        ApiError::Unauthorized => "unauthorized",
        ApiError::RateLimited(_) => "rate-limited",
        ApiError::Rejected { .. } => "rejected",
        ApiError::Server(_) => "server",
        ApiError::Network(_) => "network",
        ApiError::Setup(_) => "setup",
    }
}

/// What a queued change does, for the page. Mirrors `PendingKind` in src/lib/backend.ts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PendingKind {
    Close,
    Edit,
    Move,
    Add,
    Restore,
}

/// A task with a change waiting, as `TaskData.pending` lists it. Mirrors `PendingMark`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMark {
    /// The task's id, or the temporary id of a task to add.
    pub id: String,
    pub kind: PendingKind,
    pub queue_id: String,
}

/// One item of the queue, for the pending list. Mirrors `PendingItem`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingItem {
    /// The source the change waits for.
    pub source: SourceKind,
    pub id: String,
    pub kind: PendingKind,
    /// "Complete “Buy milk”": the task's name is for the page, never for the log.
    pub label: String,
    pub task_id: Option<String>,
    pub made_at: u64,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub uncertain: bool,
}

// ------------------------------------------------------------------ the file

#[derive(Serialize, Deserialize)]
struct QueueFile {
    version: u32,
    items: Vec<Queued>,
}

/// Why a queue file was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// It could not be opened or read, a few times over, for this reason.
    Read(io::ErrorKind),
    /// It is not a queue file this version reads.
    Content,
}

impl Unreadable {
    /// For the log: a kind, never a path.
    fn words(self) -> String {
        match self {
            Unreadable::Read(kind) => format!("{kind:?} error"),
            Unreadable::Content => "not a queue file of this version".to_string(),
        }
    }
}

/// A queue file that was not read, and whether it was moved out of the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aside {
    pub why: Unreadable,
    /// Kept under a name of its own (`keep_aside`). When it could not be,
    /// it is still where it was, and must not be written over.
    pub kept: bool,
}

fn stem_of(path: &Path) -> String {
    path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The `n`th name a queue file that cannot be used is kept under:
/// `queue-todoist.json` becomes `queue-todoist.unreadable.json`, then
/// `queue-todoist.unreadable-2.json`, and so on.
fn aside_name(path: &Path, n: u32) -> PathBuf {
    let stem = stem_of(path);
    match n {
        0 | 1 => path.with_file_name(format!("{stem}.unreadable.json")),
        n => path.with_file_name(format!("{stem}.unreadable-{n}.json")),
    }
}

/// The first name a queue file that cannot be used is kept under.
#[cfg(test)]
pub fn aside_path(path: &Path) -> PathBuf {
    aside_name(path, 1)
}

/// Every file kept aside for this queue file, in the order they were kept.
pub fn aside_paths(path: &Path) -> Vec<PathBuf> {
    let stem = stem_of(path);
    let Some(entries) = path.parent().and_then(|dir| fs::read_dir(dir).ok()) else {
        return Vec::new();
    };
    let mut found: Vec<(u32, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let rest = name.strip_prefix(stem.as_str())?.strip_prefix(".unreadable")?.strip_suffix(".json")?;
            let n = match rest {
                "" => 1,
                more => more.strip_prefix('-')?.parse::<u32>().ok().filter(|n| *n >= 2)?,
            };
            Some((n, entry.path()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

/// Moves a queue file that cannot be used out of the way, under a name that
/// no earlier one has: a file kept aside before is never written over.
/// Returns where it went.
pub fn keep_aside(path: &Path) -> io::Result<PathBuf> {
    for n in 1..=MAX_ASIDE {
        let aside = aside_name(path, n);
        if fs::symlink_metadata(&aside).is_ok() {
            continue;
        }
        fs::rename(path, &aside)?;
        return Ok(aside);
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "every name for a queue file kept aside is taken"))
}

/// Reads a queue file. None there: empty. One that still cannot be read
/// after a few tries, or is not a queue file of this version: empty too,
/// and the file is kept aside under a name of its own (`keep_aside`) rather
/// than written over; the second value says why, and whether it could be.
pub fn load(path: &Path) -> (Vec<Queued>, Option<Aside>) {
    load_with(path, |path| fs::read_to_string(path), READ_WAIT)
}

/// `load`, reading with `read` and waiting `wait` between tries.
fn load_with(path: &Path, mut read: impl FnMut(&Path) -> io::Result<String>, wait: Duration) -> (Vec<Queued>, Option<Aside>) {
    let mut tries = 0;
    let text = loop {
        match read(path) {
            Ok(text) => break text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return (Vec::new(), None),
            Err(error) => {
                tries += 1;
                if tries >= READ_TRIES {
                    return (Vec::new(), Some(set_aside(path, Unreadable::Read(error.kind()))));
                }
                thread::sleep(wait);
            }
        }
    };
    match serde_json::from_str::<QueueFile>(&text) {
        Ok(file) if file.version == VERSION => (in_order(file.items), None),
        _ => (Vec::new(), Some(set_aside(path, Unreadable::Content))),
    }
}

fn set_aside(path: &Path, why: Unreadable) -> Aside {
    Aside { why, kept: keep_aside(path).is_ok() }
}

/// The items of a file, in the order they were made. Those of a file written
/// before the order was kept go by when each was made, and are numbered so.
fn in_order(mut items: Vec<Queued>) -> Vec<Queued> {
    if items.iter().any(|item| item.seq == 0) {
        // A stable sort: those made at the same time keep their places.
        items.sort_by_key(|item| item.made_at);
        for (seq, item) in (1..).zip(items.iter_mut()) {
            item.seq = seq;
        }
    } else {
        items.sort_by_key(|item| item.seq);
    }
    items
}

/// Writes the queue: a temporary file, written through to the disk, then put
/// in the queue file's place, so that the file is always a whole one. An
/// empty queue leaves no file.
pub fn save(path: &Path, items: &[Queued]) -> io::Result<()> {
    if items.is_empty() {
        return forget(path);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string(&QueueFile { version: VERSION, items: items.to_vec() }).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    let written = write_through(&temporary, text.as_bytes()).and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// Writes a file and waits until the disk has it.
fn write_through(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Deletes the queue file. One that is not there counts as deleted.
pub fn forget(path: &Path) -> io::Result<()> {
    let _ = fs::remove_file(path.with_extension("json.tmp"));
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// A source's queue from its file in `dir`, saying in the log what was found.
/// The second value: the file there could be neither read nor kept aside,
/// so it must not be written over yet.
pub(super) fn load_for(dir: &Path, kind: SourceKind) -> (Vec<Queued>, bool) {
    let (items, aside) = load(&dir.join(kind.queue_file()));
    let stuck = match aside {
        None => false,
        Some(Aside { why, kept: true }) => {
            let words = why.words();
            diagnostics::warn("queue", &format!("the queue file of {} could not be read ({words}); it was kept aside and the queue starts empty", kind.name()));
            false
        }
        Some(Aside { why, kept: false }) => {
            let words = why.words();
            diagnostics::warn(
                "queue",
                &format!("the queue file of {} could not be read ({words}) nor kept aside; the queue starts empty and the file is not written over", kind.name()),
            );
            true
        }
    };
    if !items.is_empty() {
        diagnostics::info("queue", &format!("{} change(s) waiting for {} were read back", items.len(), kind.name()));
    }
    (items, stuck)
}

/// Puts items into the queue in the order the user made them: after those
/// made before them (or with them), before those made later.
pub(super) fn push_in_order(queue: &mut Vec<Queued>, items: Vec<Queued>) {
    for item in items {
        let at = queue.iter().position(|each| each.seq > item.seq).unwrap_or(queue.len());
        queue.insert(at, item);
    }
}

/// Whether two task names are the same, give or take case and spaces. The
/// sources look for a lost add by its name; this is never stricter than they are.
fn same_name(a: &str, b: &str) -> bool {
    let words = |text: &str| text.split_whitespace().map(str::to_lowercase).collect::<Vec<String>>();
    words(a) == words(b)
}

/// The tasks an add of `text` about to be tried for the first time cannot
/// be: those with its name that the widget knows of now (open, completed
/// from here, or in the source's list of completed tasks), and those that
/// adds made or found since the source was put in use. Only a task of the
/// same name can be taken for it, so only those are kept. Sorted.
pub(super) fn known_now(inner: &Inner, text: &str) -> Vec<String> {
    let open = inner.snapshot.tasks.values();
    let closed = inner.snapshot.closed_here.iter().map(|each| &each.task);
    let listed = inner.done.completed();
    let mut ids: Vec<String> = open
        .chain(closed)
        .chain(listed)
        .filter(|task| same_name(&task.content, text))
        .map(|task| task.id.clone())
        .chain(inner.added.iter().cloned())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// An add made, or found made, the task `id`: no add after it may take that
/// task for its own, after a restart too.
pub(super) fn record_added(inner: &mut Inner, id: &str) {
    inner.added.insert(id.to_string());
    for item in &mut inner.queue {
        if let QueuedOp::Add { known_at_first_try: Some(known), .. } = &mut item.op {
            if !known.iter().any(|each| each == id) {
                known.push(id.to_string());
            }
        }
    }
}

/// The completions that restores waiting in the queue take back.
pub(super) fn waiting_restores(items: &[Queued]) -> Vec<TakenBack> {
    items.iter().filter_map(Queued::takes_back).collect()
}

// --------------------------------------------------------------- the overlay

/// The tasks as they show with the queue laid over them.
pub struct Overlay {
    pub tasks: HashMap<String, Task>,
    /// Tasks whose completion is waiting to be sent: hidden like ticked ones.
    pub closing: Vec<String>,
    pub marks: Vec<PendingMark>,
}

/// Lays the queue over the snapshot's tasks, in order: an edit's fields are
/// applied, a move puts the task last in its new project, a close hides it
/// (`closing`), a restore shows it again, an add shows a temporary task.
pub fn overlay(tasks: &HashMap<String, Task>, projects: &HashMap<String, Project>, items: &[Queued]) -> Overlay {
    let mut shown = tasks.clone();
    let mut closing: Vec<String> = Vec::new();
    let mut marks = Vec::new();
    for item in items {
        match &item.op {
            QueuedOp::Change { change, show, .. } => match &change.kind {
                ChangeKind::Close { task_id } => {
                    if !closing.contains(task_id) {
                        closing.push(task_id.clone());
                    }
                }
                kind => lay(&mut shown, kind, show.as_ref()),
            },
            QueuedOp::Add { temp_id, task, .. } => {
                let temporary = temp_task(temp_id, task, &shown, projects);
                shown.insert(temp_id.clone(), temporary);
            }
        }
        marks.push(PendingMark { id: item.task_id().to_string(), kind: item.kind(), queue_id: item.id.clone() });
    }
    Overlay { tasks: shown, closing, marks }
}

/// Lays one change other than a close over `tasks`. `show` is the task a
/// restore of a completed one brings back.
pub fn lay(tasks: &mut HashMap<String, Task>, kind: &ChangeKind, show: Option<&Task>) {
    match kind {
        ChangeKind::Close { .. } => {}
        ChangeKind::Move { task_id, project_id } => move_task(tasks, task_id, project_id),
        ChangeKind::Uncomplete { task_id } => {
            if let Some(show) = show.filter(|_| !tasks.contains_key(task_id)) {
                let mut back = show.clone();
                back.checked = false;
                back.is_deleted = false;
                tasks.insert(task_id.clone(), back);
            }
        }
        ChangeKind::Update { task_id, .. } | ChangeKind::UncompleteOccurrence { task_id, .. } => {
            if let Some(task) = tasks.get_mut(task_id) {
                apply_fields(task, kind);
            }
        }
    }
}

/// What a change does to the task's own fields (a move: its project; the
/// order among the others is `lay`'s).
pub(super) fn apply_fields(task: &mut Task, kind: &ChangeKind) {
    match kind {
        ChangeKind::Update { content, description, priority, due, .. } => {
            if let Some(content) = content {
                task.content = content.clone();
            }
            if let Some(description) = description {
                task.description = description.clone();
            }
            if let Some(priority) = priority {
                task.priority = (*priority).clamp(1, 4);
            }
            if let Some(due) = due {
                task.due = due.as_ref().map(DueInput::preview);
            }
        }
        ChangeKind::Move { project_id, .. } => {
            task.project_id = Some(project_id.clone());
            task.section_id = None;
            task.parent_id = None;
        }
        ChangeKind::UncompleteOccurrence { due, .. } => task.due = Some(due.preview()),
        ChangeKind::Close { .. } | ChangeKind::Uncomplete { .. } => {}
    }
}

/// The task becomes the last top-level task of the project, and its
/// subtasks go with it, as the widget shows a move it has just made.
fn move_task(tasks: &mut HashMap<String, Task>, id: &str, project_id: &str) {
    if tasks.get(id).is_none_or(|task| task.project_id.as_deref() == Some(project_id)) {
        return;
    }
    let last = tasks
        .values()
        .filter(|task| task.project_id.as_deref() == Some(project_id) && task.parent_id.is_none())
        .map(|task| task.child_order)
        .max()
        .unwrap_or(0);
    for below in descendants_in(tasks, id) {
        if let Some(subtask) = tasks.get_mut(&below) {
            subtask.project_id = Some(project_id.to_string());
            subtask.section_id = None;
        }
    }
    if let Some(task) = tasks.get_mut(id) {
        apply_fields(task, &ChangeKind::Move { task_id: id.to_string(), project_id: project_id.to_string() });
        task.child_order = last.saturating_add(1);
    }
}

/// The project a task added without one goes to: the inbox, else the first.
fn default_project(projects: &HashMap<String, Project>) -> Option<String> {
    let inbox = projects.values().filter(|project| project.inbox_project).map(|project| project.id.clone()).min();
    inbox.or_else(|| projects.values().min_by(|a, b| (a.child_order, &a.id).cmp(&(b.child_order, &b.id))).map(|project| project.id.clone()))
}

/// How a task waiting to be added shows: its text, the date and project
/// given (or the default project), after the others of that project.
pub fn temp_task(temp_id: &str, task: &NewTask, tasks: &HashMap<String, Task>, projects: &HashMap<String, Project>) -> Task {
    let project_id = task.project_id.clone().filter(|id| !id.trim().is_empty()).or_else(|| default_project(projects));
    let last = tasks
        .values()
        .filter(|each| each.project_id == project_id && each.parent_id.is_none())
        .map(|each| each.child_order)
        .max()
        .unwrap_or(0);
    Task {
        id: temp_id.to_string(),
        content: task.text.trim().to_string(),
        description: String::new(),
        project_id,
        section_id: None,
        parent_id: None,
        child_order: last.saturating_add(1),
        day_order: 0,
        priority: task.priority.unwrap_or(1),
        due: task.due.as_ref().map(DueInput::preview),
        labels: task.labels.clone(),
        checked: false,
        is_deleted: false,
    }
}

/// One task as it shows: `known` (from the snapshot) with the queued changes
/// to it laid over. `None` for a task that is not there, unless a queued
/// restore brings it back.
pub fn shown_one(known: Option<&Task>, items: &[Queued], id: &str) -> Option<Task> {
    let mut task = known.cloned();
    for item in items.iter().filter(|item| item.task_id() == id) {
        let QueuedOp::Change { change, show, .. } = &item.op else { continue };
        match (&mut task, &change.kind) {
            (None, ChangeKind::Uncomplete { .. }) => task = show.clone(),
            (Some(task), kind) => apply_fields(task, kind),
            (None, _) => {}
        }
    }
    task
}

// ------------------------------------------------------- checks before sending

/// What becomes of a queued change, checked against the service's tasks as they are now.
#[derive(Clone, Debug, PartialEq)]
pub enum Resolution {
    /// Sent: the whole change, or what of an update is safe, under the same id.
    Send(Change),
    /// What is safe is sent; the rest was changed elsewhere, which the user is told.
    Partly(Change, String),
    /// Nothing left to do: it is done or gone either way.
    Done,
    /// Not sent, and the user is told why.
    Dropped(String),
}

fn moment(due: Option<&Due>) -> Option<&str> {
    due.map(moment_of)
}

fn repeats(task: Option<&Task>) -> bool {
    task.and_then(|task| task.due.as_ref()).is_some_and(|due| due.is_recurring)
}

/// "the new name", "the new name and date", "the new name, priority and date".
fn fields_words(fields: &[&str]) -> String {
    let list = match fields {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    format!("the new {list}")
}

/// Checks a queued change against `current`, the task as the service holds
/// it now (`None`: not open any more), and `base`, the task as it showed when
/// the change was made. `source` names the service in the words for the user.
pub fn resolve(change: &Change, base: Option<&Task>, current: Option<&Task>, source: &str) -> Resolution {
    let elsewhere = format!("It was changed elsewhere while Tickpane could not reach {source}");
    let gone = format!("It was completed or deleted elsewhere while Tickpane could not reach {source}");
    match &change.kind {
        ChangeKind::Close { .. } => match current {
            // Done or gone either way.
            None => Resolution::Done,
            // Completed elsewhere and moved on to its next date: completing it
            // again would skip a date.
            Some(task) if (repeats(Some(task)) || repeats(base)) && base.is_some_and(|base| moment(base.due.as_ref()) != moment(task.due.as_ref())) => {
                Resolution::Dropped(format!("{elsewhere}, so it was not completed again here."))
            }
            Some(_) => Resolution::Send(change.clone()),
        },
        ChangeKind::Update { task_id, content, description, priority, due } => {
            let Some(task) = current else {
                return Resolution::Dropped(format!("{gone}; the change was not made."));
            };
            let mut clashes: Vec<&str> = Vec::new();
            // Each field: already as asked, nothing to send; changed since the
            // change was made, not sent over the other change; else sent.
            let mut keep = |name: &'static str, already: bool, moved: bool| -> bool {
                if already {
                    return false;
                }
                if moved {
                    clashes.push(name);
                    return false;
                }
                true
            };
            let content = content.clone().filter(|new| keep("name", task.content == *new, base.is_some_and(|base| base.content != task.content)));
            let description =
                description.clone().filter(|new| keep("description", task.description == *new, base.is_some_and(|base| base.description != task.description)));
            let priority = priority.filter(|new| keep("priority", task.priority == (*new).clamp(1, 4), base.is_some_and(|base| base.priority != task.priority)));
            let due = due.clone().filter(|new| {
                let already = moment(task.due.as_ref()) == new.as_ref().map(|due| due.date.as_str());
                keep("date", already, base.is_some_and(|base| moment(base.due.as_ref()) != moment(task.due.as_ref())))
            });
            let notice = (!clashes.is_empty()).then(|| {
                let were = if clashes.len() == 1 { "was" } else { "were" };
                format!("{elsewhere}; {} {were} not applied.", fields_words(&clashes))
            });
            if content.is_none() && description.is_none() && priority.is_none() && due.is_none() {
                return notice.map_or(Resolution::Done, Resolution::Dropped);
            }
            let safe = Change { id: change.id.clone(), kind: ChangeKind::Update { task_id: task_id.clone(), content, description, priority, due } };
            match notice {
                Some(notice) => Resolution::Partly(safe, notice),
                None => Resolution::Send(safe),
            }
        }
        ChangeKind::Move { project_id, .. } => match current {
            None => Resolution::Dropped(format!("{gone}; it was not moved.")),
            Some(task) if task.project_id.as_deref() == Some(project_id.as_str()) => Resolution::Done,
            Some(task) if base.is_some_and(|base| base.project_id != task.project_id) => {
                Resolution::Dropped(format!("It was moved elsewhere while Tickpane could not reach {source}; it was not moved here."))
            }
            Some(_) => Resolution::Send(change.clone()),
        },
        // Open again: brought back here or elsewhere.
        ChangeKind::Uncomplete { .. } => match current {
            Some(_) => Resolution::Done,
            None => Resolution::Send(change.clone()),
        },
        ChangeKind::UncompleteOccurrence { .. } => match current {
            None => Resolution::Dropped(format!("{gone}; it was not restored.")),
            Some(task) if base.is_some_and(|base| moment(base.due.as_ref()) != moment(task.due.as_ref())) => {
                Resolution::Dropped(format!("{elsewhere}; it was not restored."))
            }
            Some(_) => Resolution::Send(change.clone()),
        },
    }
}

/// A change was accepted and `now` is the task as the service then held it:
/// the later items for the same task, made while it showed with this
/// change's values, take the service's values in their `base` instead, so
/// that the service writing a value its own way is not taken for a change
/// made elsewhere.
pub fn rebase(items: &mut [Queued], sent: &Change, now: &Task) {
    let task_id = task_of(&sent.kind);
    for item in items.iter_mut() {
        let QueuedOp::Change { change, base: Some(base), .. } = &mut item.op else { continue };
        if task_of(&change.kind) != task_id {
            continue;
        }
        match &sent.kind {
            ChangeKind::Update { content, description, priority, due, .. } => {
                if content.as_ref().is_some_and(|new| *new == base.content) {
                    base.content = now.content.clone();
                }
                if description.as_ref().is_some_and(|new| *new == base.description) {
                    base.description = now.description.clone();
                }
                if priority.is_some_and(|new| new.clamp(1, 4) == base.priority) {
                    base.priority = now.priority;
                }
                if due.as_ref().is_some_and(|new| new.as_ref().map(|due| due.date.as_str()) == moment(base.due.as_ref())) {
                    base.due = now.due.clone();
                }
            }
            ChangeKind::Move { project_id, .. } if base.project_id.as_deref() == Some(project_id.as_str()) => {
                base.project_id = now.project_id.clone();
                base.section_id = now.section_id.clone();
                base.parent_id = now.parent_id.clone();
            }
            ChangeKind::UncompleteOccurrence { .. } => base.due = now.due.clone(),
            _ => {}
        }
    }
}

// -------------------------------------------------------------------- words

/// The name of the task an item is about, as it showed when it was made.
fn name_of(item: &Queued, tasks: &HashMap<String, Task>) -> String {
    match &item.op {
        QueuedOp::Add { task, .. } => task.text.trim().to_string(),
        QueuedOp::Change { change, base, show, .. } => base
            .as_ref()
            .or(show.as_ref())
            .or_else(|| tasks.get(task_of(&change.kind)))
            .map(|task| task.content.clone())
            .unwrap_or_default(),
    }
}

/// The words for an item in the pending list: "Complete “Buy milk”".
pub fn label(item: &Queued, tasks: &HashMap<String, Task>, projects: &HashMap<String, Project>) -> String {
    let name = name_of(item, tasks);
    match &item.op {
        QueuedOp::Add { .. } => format!("Add “{name}”"),
        QueuedOp::Change { change, .. } => match &change.kind {
            ChangeKind::Close { .. } => format!("Complete “{name}”"),
            ChangeKind::Update { content: Some(_), description: None, priority: None, due: None, .. } => format!("Rename “{name}”"),
            ChangeKind::Update { content: None, description: None, priority: None, due: Some(_), .. } => format!("Reschedule “{name}”"),
            ChangeKind::Update { .. } => format!("Change “{name}”"),
            ChangeKind::Move { project_id, .. } => match projects.get(project_id).map(|project| project.name.as_str()).filter(|name| !name.is_empty()) {
                Some(project) => format!("Move “{name}” to {project}"),
                None => format!("Move “{name}”"),
            },
            ChangeKind::Uncomplete { .. } | ChangeKind::UncompleteOccurrence { .. } => format!("Restore “{name}”"),
        },
    }
}

/// "1 change", "3 changes".
fn changes_word(count: usize) -> String {
    match count {
        1 => "1 change".to_string(),
        _ => format!("{count} changes"),
    }
}

/// Why the source in use was not left (or its database not changed): its queue could not be emptied.
pub(super) fn not_sent_yet(count: usize, kind: SourceKind) -> String {
    let name = kind.name();
    format!("{} could not be sent to {name} yet. Try again when {name} can be reached, or discard them in the pending list.", changes_word(count))
}

/// What a disconnect says of the changes it dropped.
pub(super) fn dropped_at_disconnect(count: usize, kind: SourceKind) -> String {
    let were = if count == 1 { "was" } else { "were" };
    format!("{} waiting for {} {were} dropped.", changes_word(count), kind.name())
}

/// What the commands answer for a task still waiting to be added.
pub(super) fn still_waiting(kind: SourceKind) -> String {
    format!("That task is still waiting to be added to {}.", kind.name())
}

/// Notices with the same reason go out together, in the order they came.
fn emit_notices<R: Runtime>(app: &AppHandle<R>, notices: Vec<(String, String)>) {
    let mut grouped: Vec<(String, Vec<String>)> = Vec::new();
    for (name, reason) in notices {
        match grouped.iter_mut().find(|(each, _)| *each == reason) {
            Some((_, names)) => names.push(name),
            None => grouped.push((reason, vec![name])),
        }
    }
    for (reason, tasks) in grouped {
        emit(app, NOTICE_EVENT, Notice { tasks, reason });
    }
}

// ---------------------------------------------------------- the engine's side

/// One queued change on its way.
struct Outgoing {
    queue_id: String,
    /// As it is sent: an update may be cut down to its safe part.
    change: Change,
    base: Option<Task>,
    name: String,
    /// This attempt counted in.
    attempts: u32,
    /// For a restore: the completion it takes back.
    takes_back: Option<TakenBack>,
}

/// What a flush does next.
enum Step {
    /// These changes go together.
    Send(Session, Vec<Outgoing>),
    /// The add at the head of the queue, as it was before this attempt was
    /// marked, and the ids of the tasks it is not.
    Add(Session, Queued, HashSet<String>),
    /// Items were settled without anything sent; look again.
    Again,
    /// Nothing more for now. Whether the queue is empty.
    Stop(bool),
}

/// The task as it shows, with the queue laid over: what a write works from.
pub(super) fn shown_task(inner: &Inner, id: &str) -> Option<Task> {
    let known = find_task(inner, id);
    if inner.queue.is_empty() {
        return known.cloned();
    }
    shown_one(known, &inner.queue, id)
}

/// Works out the next step of a flush, under the lock. Items the fresh
/// snapshot shows to be done, or not to be sent, leave the queue here
/// (`changed`), with the notices to give.
fn plan(inner: &mut Inner, force: bool, notices: &mut Vec<(String, String)>, changed: &mut bool) -> Step {
    if inner.queue.is_empty() {
        return Step::Stop(true);
    }
    if inner.queue_blocked && !force {
        return Step::Stop(false);
    }
    // Nothing to check the changes against (another database a moment ago, or no sync yet).
    if !inner.snapshot.is_loaded() {
        return Step::Stop(false);
    }
    let Ok(session) = connected(inner) else {
        return Step::Stop(false);
    };
    let now = now_ms();
    if let QueuedOp::Add { task, known_at_first_try, .. } = &inner.queue[0].op {
        let first = inner.queue[0].first_try_at.is_none();
        // Its first attempt: the tasks it is not are those known just now.
        let captured = (first && known_at_first_try.is_none()).then(|| known_now(inner, &task.text));
        // Tried before that was kept (a file of an earlier version): the
        // known tasks are not the one to look for, but those with its name may be.
        let text = task.text.trim().to_string();
        let earlier: Option<HashSet<String>> = (!first && known_at_first_try.is_none())
            .then(|| inner.snapshot.tasks.values().filter(|task| task.content != text).map(|task| task.id.clone()).collect());
        let added = inner.added.clone();
        let item = &mut inner.queue[0];
        item.first_try_at.get_or_insert(now);
        let mut known: HashSet<String> = earlier.unwrap_or_default();
        if let QueuedOp::Add { known_at_first_try, .. } = &mut item.op {
            if let Some(captured) = captured {
                *known_at_first_try = Some(captured);
            }
            known.extend(known_at_first_try.iter().flatten().cloned());
        }
        // Nor is any task an earlier add made or found.
        known.extend(added);
        let before = item.clone();
        // Marked before it is sent: should the app end while the request is
        // out, the next start looks before adding it again.
        item.uncertain = true;
        *changed = true;
        return Step::Add(session, before, known);
    }

    let source = session.kind.name();
    // The tasks as they will be once the earlier changes of this batch are made.
    let mut working = inner.snapshot.tasks.clone();
    let mut batch: Vec<Outgoing> = Vec::new();
    let mut settled: Vec<String> = Vec::new();
    for item in &inner.queue {
        if batch.len() == BATCH {
            break;
        }
        let QueuedOp::Change { change, base, show, .. } = &item.op else { break };
        let task_id = task_of(&change.kind).to_string();
        let name = name_of(item, &working);
        let sent = match resolve(change, base.as_ref(), working.get(&task_id), source) {
            Resolution::Send(sent) => sent,
            Resolution::Partly(sent, reason) => {
                diagnostics::info("queue", &format!("sending part of update change {} task {task_id}: the rest was changed elsewhere", change.id));
                notices.push((name.clone(), reason));
                sent
            }
            Resolution::Done => {
                diagnostics::info("queue", &format!("dropped {} change {} task {task_id}: already done", item.word(), change.id));
                settled.push(item.id.clone());
                continue;
            }
            Resolution::Dropped(reason) => {
                diagnostics::info("queue", &format!("dropped {} change {} task {task_id}: changed elsewhere", item.word(), change.id));
                notices.push((name, reason));
                settled.push(item.id.clone());
                continue;
            }
        };
        match &sent.kind {
            ChangeKind::Close { .. } if !repeats(working.get(&task_id)) => {
                for below in descendants_in(&working, &task_id) {
                    working.remove(&below);
                }
                working.remove(&task_id);
            }
            kind => lay(&mut working, kind, show.as_ref()),
        }
        let attempts = item.attempts.saturating_add(1);
        batch.push(Outgoing { queue_id: item.id.clone(), change: sent, base: base.clone(), name, attempts, takes_back: item.takes_back() });
    }
    if !settled.is_empty() {
        inner.queue.retain(|item| !settled.contains(&item.id));
        *changed = true;
    }
    if batch.is_empty() {
        return if settled.is_empty() { Step::Stop(inner.queue.is_empty()) } else { Step::Again };
    }
    Step::Send(session, batch)
}

/// With the source's answer to a batch in: what was accepted or refused
/// leaves the queue, and a completed task is done with, as a ticked one is.
fn settle_sent(inner: &mut Inner, batch: &[Outgoing], refused: &Refusals, mentioned: &HashSet<String>) -> Touched {
    let mut touched = Touched::default();
    let now = now_ms();
    for each in batch {
        inner.queue.retain(|item| item.id != each.queue_id);
        if refused.contains_key(each.change.id()) {
            continue;
        }
        let task_id = task_of(&each.change.kind).to_string();
        // (Not one from a queue file written before the completion's time was kept.)
        if let Some(taken) = each.takes_back.clone().filter(|taken| taken.at.is_some()) {
            // Taken back: out of "done today", even while the source's copy of that list still has it.
            restored_here(inner, taken, now);
        }
        if !matches!(each.change.kind, ChangeKind::Close { .. }) {
            match inner.snapshot.tasks.get(&task_id).cloned().filter(|_| mentioned.contains(&task_id)) {
                Some(now) => rebase(&mut inner.queue, &each.change, &now),
                // The answer left it out: what shows is a guess until a sync.
                None => touched.stale = true,
            }
            continue;
        }
        // Kept for "done today" as it was before.
        let before = each.base.clone().or_else(|| inner.snapshot.tasks.get(&task_id).cloned());
        let repeating = repeats(before.as_ref()) || repeats(inner.snapshot.tasks.get(&task_id));
        if let Some(before) = before {
            inner.snapshot.record_close(before, now);
        }
        if mentioned.contains(&task_id) {
            continue;
        }
        if repeating {
            // Only the source knows its next date: out of sight until a sync brings it.
            inner.closing.hold_confirmed(&task_id, each.change.clone());
            touched.stale = true;
            continue;
        }
        let mut tree = inner.snapshot.descendants(&task_id);
        tree.push(task_id.clone());
        inner.snapshot.remove_tree(&task_id);
        if let Some(FilterResult { tasks: Some(tasks), .. }) = &mut inner.filter {
            let before = tasks.len();
            tasks.retain(|task| !tree.contains(&task.id));
            touched.filter |= tasks.len() != before;
        }
    }
    touched
}

impl Lane {
    /// The changes waiting to be sent to this source, oldest first.
    pub fn pending_items(&self) -> Vec<PendingItem> {
        let inner = self.lock();
        inner
            .queue
            .iter()
            .map(|item| PendingItem {
                source: inner.source,
                id: item.id.clone(),
                kind: item.kind(),
                label: label(item, &inner.snapshot.tasks, &inner.snapshot.projects),
                task_id: Some(item.task_id().to_string()),
                made_at: item.made_at,
                attempts: item.attempts,
                last_error: item.last_error.clone(),
                uncertain: item.uncertain,
            })
            .collect()
    }

    /// Drops one waiting change; the page is sent the tasks again without it.
    /// An add that may have reached the source already can be dropped too:
    /// the page asks first. Not for the main thread (`Lane::emitting_status`).
    pub fn discard_pending<R: Runtime>(&self, app: &AppHandle<R>, id: &str) -> Result<(), String> {
        let (data, restore) = {
            let mut inner = self.lock();
            let index = inner.queue.iter().position(|item| item.id == id).ok_or("That change is no longer waiting to be sent.")?;
            let item = inner.queue.remove(index);
            diagnostics::info(
                "queue",
                &format!("discarded {} change {} task {} attempts={} uncertain={}", item.word(), item.id, item.task_id(), item.attempts, item.uncertain),
            );
            (task_data(&inner), item.kind() == PendingKind::Restore)
        };
        self.save_queue();
        emit(app, DATA_EVENT, data);
        self.emit_status(app);
        if restore {
            // The completion it was to take back is listed again, and can be restored again.
            self.publish_done(app);
        }
        Ok(())
    }

    /// Writes this source's queue as it is now. One write at a time, so
    /// that the last one written is the latest. A file that could be neither
    /// read nor kept aside when it was loaded is kept aside first, and while
    /// it cannot be, it is not written over (the queue still goes out from memory).
    pub(super) fn save_queue(&self) {
        let mut stuck = self.queue_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (kind, items) = (self.kind, self.lock().queue.clone());
        let path = self.cache_dir.join(kind.queue_file());
        if *stuck {
            match keep_aside(&path) {
                Ok(_) => {
                    diagnostics::warn("queue", &format!("the queue file of {} that could not be read was kept aside now", kind.name()));
                    *stuck = false;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    *stuck = false;
                }
                Err(error) => {
                    diagnostics::error(
                        "queue",
                        &format!("the queue file of {} was not written: the one there can still not be kept aside ({:?})", kind.name(), error.kind()),
                    );
                    return;
                }
            }
        }
        if let Err(error) = save(&path, &items) {
            diagnostics::error("queue", &format!("the queue file of {} could not be written ({:?})", kind.name(), error.kind()));
        }
    }

    /// Adds items to this source's queue (under the lock), in the
    /// order they were made, and says so in the log. An item without a place
    /// in that order yet goes last.
    pub(super) fn enqueue(inner: &mut Inner, mut items: Vec<Queued>, because: Option<&ApiError>) {
        for item in &mut items {
            if item.seq == 0 {
                item.seq = inner.reserve(1);
            }
            let why = because.map_or_else(|| "behind other waiting changes".to_string(), |error| format!("after a {} error", error_kind(error)));
            diagnostics::info("queue", &format!("queued {} change {} task {} {why}", item.word(), item.id, item.task_id()));
        }
        push_in_order(&mut inner.queue, items);
    }

    /// After writes joined a queue that was not empty: the file, the page,
    /// and a flush, at once while the source answers, else at the next sync.
    pub(super) fn queued<R: Runtime>(&self, app: &AppHandle<R>, data: super::TaskData) {
        self.save_queue();
        emit(app, DATA_EVENT, data);
        self.emit_status(app);
        if self.lock().queue_blocked {
            // Try the connection now rather than at the end of the wait.
            self.wake.notify_one();
            return;
        }
        let (app, kind) = (app.clone(), self.kind);
        tauri::async_runtime::spawn(async move {
            app.state::<SyncEngine>().lane(kind).flush_queue(&app, false).await;
        });
    }

    /// After a write that could not reach the source joined the queue: the
    /// file and the page; nothing is sent before a sync has gone through.
    pub(super) fn queued_after_failure<R: Runtime>(&self, app: &AppHandle<R>, data: super::TaskData) {
        self.save_queue();
        emit(app, DATA_EVENT, data);
        self.emit_status(app);
        // The loop finds out at once whether the source can be reached.
        self.wake.notify_one();
    }

    /// Sends the queue in order: consecutive changes together, an add alone.
    /// Stops at the first failure that may pass, which holds the queue until
    /// a sync goes through again (`force` sends all the same, for a switch).
    /// Returns whether the queue is empty.
    pub(super) async fn flush_queue<R: Runtime>(&self, app: &AppHandle<R>, force: bool) -> bool {
        let _flush = self.flush_gate.lock().await;
        let restores = waiting_restores(&self.lock().queue).len();
        let empty = self.flush_steps(app, force).await;
        if waiting_restores(&self.lock().queue).len() != restores {
            // A restore went out or was dropped: "done today" changes with it.
            self.publish_done(app);
        }
        empty
    }

    async fn flush_steps<R: Runtime>(&self, app: &AppHandle<R>, force: bool) -> bool {
        loop {
            let (mut notices, mut changed) = (Vec::new(), false);
            let step = plan(&mut self.lock(), force, &mut notices, &mut changed);
            if changed {
                self.save_queue();
                if !matches!(step, Step::Add(..)) {
                    let data = task_data(&self.lock());
                    emit(app, DATA_EVENT, data);
                    self.emit_status(app);
                }
            }
            emit_notices(app, notices);
            let go_on = match step {
                Step::Stop(empty) => return empty,
                Step::Again => true,
                Step::Send(session, batch) => self.send_batch(app, &session, batch).await,
                Step::Add(session, item, known) => self.send_add(app, &session, item, known).await,
            };
            if !go_on {
                return self.lock().queue.is_empty();
            }
        }
    }

    /// Sends one batch of changes with a sync. Returns whether to go on.
    async fn send_batch<R: Runtime>(&self, app: &AppHandle<R>, session: &Session, batch: Vec<Outgoing>) -> bool {
        let changes: Vec<Change> = batch.iter().map(|each| each.change.clone()).collect();
        let settle = |inner: &mut Inner, refused: &Refusals, mentioned: &HashSet<String>| settle_sent(inner, &batch, refused, mentioned);
        match self.run(app, session, &changes, settle).await {
            Ok(refused) => {
                let notices: Vec<(String, String)> = {
                    let inner = self.lock();
                    batch
                        .iter()
                        .filter_map(|each| {
                            let reason = refused.get(each.change.id())?;
                            let task_id = task_of(&each.change.kind);
                            diagnostics::warn("queue", &format!("refused {} change {} task {task_id}", word_of(&each.change.kind), each.change.id));
                            // A refused close of a task that is gone anyway: nothing to say.
                            let gone = matches!(each.change.kind, ChangeKind::Close { .. }) && !inner.snapshot.tasks.contains_key(task_id);
                            (!gone).then(|| (each.name.clone(), sentence(reason)))
                        })
                        .collect()
                };
                for each in batch.iter().filter(|each| !refused.contains_key(each.change.id())) {
                    let (word, task_id) = (word_of(&each.change.kind), task_of(&each.change.kind));
                    diagnostics::info("queue", &format!("sent {word} change {} task {task_id} attempts={}", each.change.id, each.attempts));
                }
                self.save_queue();
                emit_notices(app, notices);
                true
            }
            Err(error) => {
                if !self.holds(session) {
                    return false;
                }
                if matches!(error, ApiError::Rejected { .. }) {
                    // Refused as a whole: they leave the queue, as refused ones do.
                    let reason = why(&error, session.kind);
                    let data = {
                        let mut inner = self.lock();
                        inner.queue.retain(|item| !batch.iter().any(|each| each.queue_id == item.id));
                        task_data(&inner)
                    };
                    diagnostics::warn("queue", &format!("{} change(s) refused as a whole (first change {})", batch.len(), batch[0].change.id));
                    self.save_queue();
                    emit(app, DATA_EVENT, data);
                    self.emit_status(app);
                    emit_notices(app, batch.into_iter().map(|each| (each.name, reason.clone())).collect());
                    return true;
                }
                let attempts = {
                    let mut inner = self.lock();
                    let words = sentence(&error.describe(session.kind));
                    let now = now_ms();
                    let mut attempts = 0;
                    for item in inner.queue.iter_mut().filter(|item| batch.iter().any(|each| each.queue_id == item.id)) {
                        item.failed(words.clone(), now);
                        attempts = attempts.max(item.attempts);
                    }
                    inner.queue_blocked = true;
                    attempts
                };
                diagnostics::warn(
                    "queue",
                    &format!("could not send {} change(s) (first change {}): {} error, attempts={attempts}", batch.len(), batch[0].change.id, error_kind(&error)),
                );
                self.save_queue();
                self.emit_status(app);
                false
            }
        }
    }

    /// Sends the add at the head of the queue under its key. One whose
    /// answer may have been lost is looked for first, and taken as it is
    /// when the source finds it. Returns whether to go on.
    async fn send_add<R: Runtime>(&self, app: &AppHandle<R>, session: &Session, item: Queued, known: HashSet<String>) -> bool {
        let QueuedOp::Add { task, .. } = &item.op else {
            return true;
        };
        let source = self.sources.get(session.kind);
        if item.uncertain {
            let since = item.first_try_at.unwrap_or(item.made_at).saturating_sub(FIND_MARGIN_MS);
            match source.find_added(&session.token, task, since, &known).await {
                Ok(Some(found)) => {
                    diagnostics::info("queue", &format!("add key {} was found made already, as task {}", item.id, found.id));
                    self.settle_add(app, session, &item, Some(found));
                    return true;
                }
                Ok(None) => {}
                // It cannot look: sent again, under the same key.
                Err(error @ ApiError::Rejected { .. }) => diagnostics::warn("queue", &format!("add key {} could not be looked for: {} error", item.id, error_kind(&error))),
                Err(error) => return self.add_failed(app, session, &item, &error),
            }
        }
        match source.add(&session.token, task.clone(), &item.id).await {
            Ok(added) => {
                diagnostics::info("queue", &format!("sent add key {} attempts={}", item.id, item.attempts + 1));
                self.settle_add(app, session, &item, added);
                true
            }
            Err(error @ ApiError::Rejected { .. }) => {
                if !self.holds(session) {
                    return false;
                }
                diagnostics::warn("queue", &format!("refused add key {}", item.id));
                let data = {
                    let mut inner = self.lock();
                    inner.queue.retain(|each| each.id != item.id);
                    task_data(&inner)
                };
                self.save_queue();
                emit(app, DATA_EVENT, data);
                self.emit_status(app);
                emit_notices(app, vec![(task.text.trim().to_string(), format!("Not added. {}", why(&error, session.kind)))]);
                true
            }
            Err(error) => self.add_failed(app, session, &item, &error),
        }
    }

    /// The add went through (or was found made): the temporary task leaves
    /// and the real one shows; a sync brings what the answer leaves out.
    fn settle_add<R: Runtime>(&self, app: &AppHandle<R>, session: &Session, item: &Queued, added: Option<Task>) {
        let data = {
            let mut inner = self.lock();
            if !inner.holds(session) {
                return;
            }
            inner.queue.retain(|each| each.id != item.id);
            if let Some(task) = &added {
                record_added(&mut inner, &task.id);
            }
            if let Some(task) = added.filter(|task| !task.checked && !task.is_deleted) {
                if inner.snapshot.is_loaded() {
                    inner.snapshot.tasks.insert(task.id.clone(), task);
                }
            }
            task_data(&inner)
        };
        self.save_queue();
        emit(app, DATA_EVENT, data);
        self.emit_status(app);
        self.refresh();
    }

    /// An add (or the look for one) did not go through: it stays, and the
    /// queue waits. Returns false: the flush stops.
    fn add_failed<R: Runtime>(&self, app: &AppHandle<R>, session: &Session, item: &Queued, error: &ApiError) -> bool {
        match error {
            ApiError::Unauthorized => self.token_rejected(app, session),
            ApiError::Setup(message) => self.setup_needed(app, session, message),
            _ => {}
        }
        let attempts = {
            let mut inner = self.lock();
            if !inner.holds(session) {
                return false;
            }
            inner.queue_blocked = true;
            let Some(queued) = inner.queue.iter_mut().find(|each| each.id == item.id) else {
                return false;
            };
            queued.failed(sentence(&error.describe(session.kind)), now_ms());
            // Only an attempt that may have arrived makes it uncertain.
            queued.uncertain = item.uncertain || passes(error);
            queued.attempts
        };
        diagnostics::warn("queue", &format!("could not send add key {}: {} error, attempts={attempts}", item.id, error_kind(error)));
        self.save_queue();
        self.emit_status(app);
        false
    }

    /// For hiding the source or another Notion database: the queue is sent first,
    /// waiting no longer than quitting does. The error says how many changes
    /// are still waiting, and then nothing has changed.
    pub(super) async fn empty_queue<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind) -> Result<(), String> {
        if self.lock().queue.is_empty() {
            return Ok(());
        }
        let _ = tokio::time::timeout(self.timings.exit_timeout, self.flush_queue(app, true)).await;
        match self.lock().queue.len() {
            0 => Ok(()),
            count => Err(not_sent_yet(count, kind)),
        }
    }

    /// At exit: the ticked tasks still in their Undo window, or on their way,
    /// join the queue, and its file is written before anything is sent.
    pub(super) fn closings_to_queue(&self) -> usize {
        let count = {
            let mut inner = self.lock();
            let now = now_ms();
            let ticked = inner.closing.take_unconfirmed();
            let count = ticked.len();
            for (task_id, change, seq) in ticked {
                if inner.queue.iter().any(|item| item.id == change.id) {
                    continue;
                }
                let base = shown_task(&inner, &task_id);
                // In its place: when the task was ticked.
                let seq = if seq == 0 { inner.reserve(1) } else { seq };
                diagnostics::info("queue", &format!("queued close change {} task {task_id} at exit", change.id));
                push_in_order(&mut inner.queue, vec![Queued::change(change, base, None, now).ordered(seq)]);
            }
            count
        };
        self.save_queue();
        count
    }

    /// At exit, once the file is written: the queued closes go out at once,
    /// within the exit timeout, and those that went through leave the file.
    /// A close is sent only when nothing queued before it is about the same
    /// task, and only when it still holds against the tasks as last known.
    pub(super) async fn send_queued_closes(&self) {
        let (session, picked) = {
            let inner = self.lock();
            let Some(session) = inner.session() else {
                return;
            };
            let mut earlier: HashSet<&str> = HashSet::new();
            let mut picked: Vec<Change> = Vec::new();
            for item in &inner.queue {
                let task_id = item.task_id();
                if let QueuedOp::Change { change, base, .. } = &item.op {
                    if !earlier.contains(task_id) && item.is_close_of(task_id) {
                        if let Resolution::Send(change) = resolve(change, base.as_ref(), inner.snapshot.tasks.get(task_id), session.kind.name()) {
                            picked.push(change);
                        }
                    }
                }
                earlier.insert(task_id);
            }
            (session, picked)
        };
        if picked.is_empty() {
            return;
        }
        let source = self.sources.get(session.kind);
        match tokio::time::timeout(self.timings.exit_timeout, source.send(&session.token, &picked)).await {
            Ok(Ok(refused)) => {
                {
                    let mut inner = self.lock();
                    if !inner.holds(&session) {
                        return;
                    }
                    let now = now_ms();
                    for change in &picked {
                        inner.queue.retain(|item| item.id != change.id);
                        if refused.contains_key(change.id()) {
                            continue;
                        }
                        let task_id = task_of(&change.kind).to_string();
                        // Kept for "done today", in the cache the next start reads, once.
                        let recorded = inner.snapshot.closed_here.iter().any(|each| each.task.id == task_id && now.saturating_sub(each.at) < 60_000);
                        if let Some(before) = inner.snapshot.tasks.get(&task_id).cloned().filter(|_| !recorded) {
                            inner.snapshot.record_close(before, now);
                        }
                        // A repeating task stays, and gets its next date from the first sync.
                        if !repeats(inner.snapshot.tasks.get(&task_id)) {
                            inner.snapshot.remove_tree(&task_id);
                        }
                    }
                }
                diagnostics::info("queue", &format!("sent {} close(s) at exit, {} refused", picked.len() - refused_count(&refused, &picked), refused_count(&refused, &picked)));
                self.save_queue();
            }
            Ok(Err(error)) => diagnostics::warn("queue", &format!("{} close(s) were not sent at exit: {} error; they wait in the queue", picked.len(), error_kind(&error))),
            Err(_) => diagnostics::warn("queue", &format!("gave up sending {} close(s) at exit; they wait in the queue", picked.len())),
        }
    }
}

fn refused_count(refused: &Refusals, changes: &[Change]) -> usize {
    changes.iter().filter(|change| refused.contains_key(change.id())).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn task(value: Value) -> Task {
        serde_json::from_value(value).unwrap()
    }

    fn named(id: &str, content: &str) -> Task {
        task(json!({ "id": id, "content": content, "project_id": "home" }))
    }

    fn day(date: &str) -> DueInput {
        serde_json::from_value(json!({ "date": date })).unwrap()
    }

    fn tasks(list: &[Task]) -> HashMap<String, Task> {
        list.iter().map(|each| (each.id.clone(), each.clone())).collect()
    }

    #[test]
    fn a_task_waiting_to_be_added_shows_its_priority_and_labels() {
        let plain = temp_task("tmp-1", &NewTask { text: "Call mum".into(), ..NewTask::default() }, &HashMap::new(), &projects());
        assert_eq!(plain.priority, 1);
        assert!(plain.labels.is_empty());
        let rich = temp_task("tmp-2", &NewTask { text: " Call mum ".into(), priority: Some(4), labels: vec!["family".into(), "phone".into()], ..NewTask::default() }, &HashMap::new(), &projects());
        assert_eq!((rich.content.as_str(), rich.priority), ("Call mum", 4));
        assert_eq!(rich.labels, vec!["family".to_string(), "phone".to_string()]);
    }

    fn projects() -> HashMap<String, Project> {
        let list: Vec<Project> = serde_json::from_value(json!([
            { "id": "home", "name": "Home", "child_order": 2 },
            { "id": "inbox", "name": "Inbox", "inbox_project": true, "child_order": 1 },
            { "id": "work", "name": "Work", "child_order": 3 }
        ]))
        .unwrap();
        list.into_iter().map(|each| (each.id.clone(), each)).collect()
    }

    fn rename(id: &str, to: &str) -> Change {
        Change::update(id, Some(to), None, None, None).unwrap()
    }

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tickpane-queue-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_queue_file_reads_back_as_it_was_written_and_an_empty_queue_leaves_none() {
        let dir = dir("round-trip");
        let path = dir.join(SourceKind::Todoist.queue_file());
        let base = named("t1", "Buy milk");
        let mut uncertain = Queued::add("1c2b4a6e-0000-4a5b-9c8d-123456789abc", NewTask { text: "Call mum".into(), due: Some(day("2026-11-12")), project_id: None, ..NewTask::default() }, 20)
            .ordered(4)
            .knowing(vec!["t7".into()]);
        uncertain.failed("Could not reach Todoist: no connection.".into(), 25);
        uncertain.uncertain = true;
        let taken = TakenBack { id: "t9".into(), at: Some(9), noted: Some(8), made: 12, repeats: false };
        let items = vec![
            Queued::change(Change::close("t1"), Some(base.clone()), None, 10).ordered(1),
            Queued::change(Change::update("t1", None, None, None, Some(None)).unwrap(), Some(base.clone()), None, 11).ordered(2),
            Queued::change(Change::uncomplete("t9"), None, Some(named("t9", "Done before")), 12).ordered(3).restoring(&taken),
            uncertain,
        ];
        save(&path, &items).unwrap();
        assert!(!path.with_extension("json.tmp").exists());
        assert_eq!(load(&path), (items.clone(), None));
        let text = fs::read_to_string(&path).unwrap();
        let file: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file["version"], 1);
        assert_eq!(file["items"][3]["op"]["tempId"], "pending:1c2b4a6e-0000-4a5b-9c8d-123456789abc");
        assert_eq!(file["items"][3]["op"]["knownAtFirstTry"], json!(["t7"]));
        assert_eq!(file["items"][3]["firstTryAt"], 25);
        assert_eq!(file["items"][3]["seq"], 4);
        assert_eq!(file["items"][0]["op"]["type"], "change");
        assert_eq!(file["items"][1]["op"]["change"]["kind"]["due"], Value::Null);
        assert_eq!(file["items"][2]["op"]["completedAt"], 9);
        assert_eq!(file["items"][2]["op"]["notedAt"], 8);
        assert_eq!(waiting_restores(&items), [taken]);
        // Left out where there is nothing to say.
        assert!(file["items"][0]["op"].get("completedAt").is_none() && file["items"][0]["op"].get("notedAt").is_none());

        save(&path, &[]).unwrap();
        assert!(!path.exists());
        assert_eq!(load(&path), (Vec::new(), None));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_written_before_the_order_was_kept_reads_in_the_order_the_changes_were_made() {
        let dir = dir("old-file");
        let path = dir.join(SourceKind::Todoist.queue_file());
        // As 0.12.0 before this wrote it: no `seq`, no `completedAt`, no `knownAtFirstTry`.
        let old = json!({ "version": 1, "items": [
            { "id": "c2", "madeAt": 30, "op": { "type": "change", "change": { "id": "c2", "kind": { "type": "close", "taskId": "b" } } } },
            { "id": "k1", "madeAt": 10, "op": { "type": "add", "tempId": "pending:k1", "task": { "text": "Call mum" } }, "attempts": 1, "uncertain": true },
            { "id": "c1", "madeAt": 20, "op": { "type": "change", "change": { "id": "c1", "kind": { "type": "close", "taskId": "a" } } } }
        ] });
        fs::write(&path, old.to_string()).unwrap();
        let (items, aside) = load(&path);
        assert_eq!(aside, None);
        let order: Vec<(&str, u64)> = items.iter().map(|item| (item.id.as_str(), item.seq)).collect();
        assert_eq!(order, [("k1", 1), ("c1", 2), ("c2", 3)]);
        assert!(matches!(&items[0].op, QueuedOp::Add { known_at_first_try: None, .. }));
        assert!(matches!(&items[1].op, QueuedOp::Change { completed_at: None, .. }));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_queue_file_or_one_of_another_version_is_kept_aside_under_a_name_of_its_own() {
        let dir = dir("unreadable");
        let path = dir.join(SourceKind::Notion.queue_file());
        assert_eq!(aside_path(&path), dir.join("queue-notion.unreadable.json"));
        fs::write(&path, "{ half a file").unwrap();
        assert_eq!(load(&path), (Vec::new(), Some(Aside { why: Unreadable::Content, kept: true })));
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(aside_path(&path)).unwrap(), "{ half a file");

        // A second one does not replace the first.
        fs::write(&path, r#"{"version":2,"items":[]}"#).unwrap();
        assert_eq!(load(&path), (Vec::new(), Some(Aside { why: Unreadable::Content, kept: true })));
        assert_eq!(fs::read_to_string(aside_path(&path)).unwrap(), "{ half a file");
        assert_eq!(fs::read_to_string(dir.join("queue-notion.unreadable-2.json")).unwrap(), r#"{"version":2,"items":[]}"#);
        assert_eq!(aside_paths(&path), [dir.join("queue-notion.unreadable.json"), dir.join("queue-notion.unreadable-2.json")]);
        // The next write starts a new file and leaves those kept aside alone.
        save(&path, &[Queued::change(Change::close("n1"), None, None, 1)]).unwrap();
        assert_eq!(load(&path).0.len(), 1);
        assert_eq!(aside_paths(&path).len(), 2);
        // Another source's are not this one's.
        fs::write(dir.join("queue-todoist.unreadable.json"), "x").unwrap();
        assert_eq!(aside_paths(&path).len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_queue_file_that_cannot_be_read_for_a_moment_is_read_on_a_later_try_and_one_that_never_can_is_kept_aside() {
        let dir = dir("read-error");
        let path = dir.join(SourceKind::Todoist.queue_file());
        let items = vec![Queued::change(Change::close("t1"), None, None, 10).ordered(1)];
        save(&path, &items).unwrap();
        let busy = || io::Error::from(io::ErrorKind::PermissionDenied);

        // Held by another program for the first two tries: read on the third, and nothing is moved.
        let mut tries = 0;
        let (read, aside) = load_with(
            &path,
            |path| {
                tries += 1;
                if tries < 3 { Err(busy()) } else { fs::read_to_string(path) }
            },
            Duration::ZERO,
        );
        assert_eq!((read, aside, tries), (items.clone(), None, 3));
        assert!(path.exists() && aside_paths(&path).is_empty());

        // Never readable: the queue starts empty, but the file is kept aside, whole, rather than written over.
        let (read, aside) = load_with(&path, |_| Err(busy()), Duration::ZERO);
        assert_eq!((read, aside), (Vec::new(), Some(Aside { why: Unreadable::Read(io::ErrorKind::PermissionDenied), kept: true })));
        assert!(!path.exists());
        assert_eq!(load(&aside_path(&path)).0, items);
        // Not there at all is simply empty, at once.
        let mut asked = 0;
        let (read, aside) = load_with(
            &path,
            |_| {
                asked += 1;
                Err(io::Error::from(io::ErrorKind::NotFound))
            },
            Duration::ZERO,
        );
        assert_eq!((read, aside, asked), (Vec::new(), None, 1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_queue_file_another_program_holds_throughout_is_neither_read_nor_written_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = dir("held");
        let path = dir.join(SourceKind::Todoist.queue_file());
        let items = vec![Queued::change(Change::close("t1"), None, None, 10).ordered(1)];
        save(&path, &items).unwrap();
        // Opened with no sharing at all, as a scanner may for a moment.
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let (read, aside) = load(&path);
        assert!(read.is_empty());
        assert!(matches!(aside, Some(Aside { why: Unreadable::Read(_), kept: false })), "{aside:?}");
        assert!(keep_aside(&path).is_err());
        drop(held);
        // Let go: the file is as it was, and can be kept aside now.
        assert_eq!(load(&path).0, items);
        assert_eq!(keep_aside(&path).unwrap(), aside_path(&path));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_that_cannot_take_the_queue_file_s_place_leaves_no_temporary_file() {
        let dir = dir("save-fails");
        let path = dir.join(SourceKind::Todoist.queue_file());
        // Something that is not a file is in the way.
        fs::create_dir_all(&path).unwrap();
        assert!(save(&path, &[Queued::change(Change::close("t1"), None, None, 10)]).is_err());
        assert!(!path.with_extension("json.tmp").exists());
        assert!(path.is_dir());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn items_go_in_in_the_order_the_changes_were_made_whatever_the_clock_says() {
        // The clock stepped back between the first change and the second.
        let mut queue = vec![Queued::change(Change::close("a"), None, None, 50).ordered(1), Queued::change(Change::close("c"), None, None, 30).ordered(3)];
        push_in_order(&mut queue, vec![Queued::change(Change::close("b"), None, None, 10).ordered(2), Queued::change(Change::close("d"), None, None, 5).ordered(3)]);
        let order: Vec<&str> = queue.iter().map(Queued::task_id).collect();
        assert_eq!(order, ["a", "b", "c", "d"]);
    }

    #[test]
    fn an_add_knows_the_tasks_of_its_name_before_its_first_try_and_those_that_adds_before_it_made() {
        let mut inner = Inner::new(Some("token".into()), crate::store::Snapshot::default(), None);
        for (id, name) in [("t1", "Buy milk"), ("t2", " buy  MILK "), ("t3", "Buy bread")] {
            inner.snapshot.tasks.insert(id.into(), named(id, name));
        }
        inner.snapshot.record_close(named("t4", "Buy milk"), 1);
        inner.added.insert("made-earlier".into());
        assert_eq!(known_now(&inner, "Buy milk"), ["made-earlier", "t1", "t2", "t4"]);

        // A task an add made is known to the adds still waiting that have been tried, from then on.
        inner.queue = vec![
            Queued::add("k1", NewTask { text: "Buy milk".into(), due: None, project_id: None, ..NewTask::default() }, 1).ordered(1).knowing(vec!["t1".into()]),
            Queued::add("k2", NewTask { text: "Buy milk".into(), due: None, project_id: None, ..NewTask::default() }, 2).ordered(2),
        ];
        record_added(&mut inner, "made-now");
        assert!(inner.added.contains("made-now"));
        assert!(matches!(&inner.queue[0].op, QueuedOp::Add { known_at_first_try: Some(known), .. } if known == &["t1", "made-now"]));
        assert!(matches!(&inner.queue[1].op, QueuedOp::Add { known_at_first_try: None, .. }));
    }

    #[test]
    fn a_close_is_sent_unless_the_task_is_done_already_or_a_repeating_one_moved_on() {
        let open = named("t1", "Buy milk");
        let close = Change::close("t1");
        assert_eq!(resolve(&close, Some(&open), Some(&open), "Todoist"), Resolution::Send(close.clone()));
        assert_eq!(resolve(&close, Some(&open), None, "Todoist"), Resolution::Done);

        let every_day = |date: &str| task(json!({ "id": "r", "content": "Water", "due": { "date": date, "string": "every day", "is_recurring": true } }));
        let close = Change::close("r");
        assert_eq!(resolve(&close, Some(&every_day("2026-11-12")), Some(&every_day("2026-11-12")), "Todoist"), Resolution::Send(close.clone()));
        let Resolution::Dropped(reason) = resolve(&close, Some(&every_day("2026-11-12")), Some(&every_day("2026-11-13")), "Todoist") else { panic!() };
        assert_eq!(reason, "It was changed elsewhere while Tickpane could not reach Todoist, so it was not completed again here.");
        // A one-off task whose date was changed elsewhere is still completed.
        let dated = |date: &str| task(json!({ "id": "t1", "content": "Buy milk", "due": { "date": date } }));
        let close = Change::close("t1");
        assert_eq!(resolve(&close, Some(&dated("2026-11-12")), Some(&dated("2026-11-14")), "Todoist"), Resolution::Send(close.clone()));
    }

    #[test]
    fn an_update_sends_its_safe_part_under_the_same_id_and_names_what_was_changed_elsewhere() {
        let base = task(json!({ "id": "t1", "content": "Buy milk", "priority": 1, "due": { "date": "2026-11-12" } }));
        let change = Change::update("t1", Some("Buy oat milk"), None, Some(4), Some(Some(&day("2026-11-13")))).unwrap();

        // Nothing changed elsewhere: all of it.
        assert_eq!(resolve(&change, Some(&base), Some(&base), "Todoist"), Resolution::Send(change.clone()));
        // Gone meanwhile.
        let Resolution::Dropped(reason) = resolve(&change, Some(&base), None, "Notion") else { panic!() };
        assert_eq!(reason, "It was completed or deleted elsewhere while Tickpane could not reach Notion; the change was not made.");

        // The date was moved elsewhere: the name and priority go, under the same id; the date does not.
        let mut moved = base.clone();
        moved.due = Some(day("2026-11-20").preview());
        let Resolution::Partly(safe, reason) = resolve(&change, Some(&base), Some(&moved), "Todoist") else { panic!() };
        assert_eq!(safe.id, change.id);
        assert_eq!(safe.kind, ChangeKind::Update { task_id: "t1".into(), content: Some("Buy oat milk".into()), description: None, priority: Some(4), due: None });
        assert_eq!(reason, "It was changed elsewhere while Tickpane could not reach Todoist; the new date was not applied.");

        // Already as asked for one field: nothing to send for it, and nothing to say.
        let mut renamed = base.clone();
        renamed.content = "Buy oat milk".into();
        let Resolution::Send(safe) = resolve(&change, Some(&base), Some(&renamed), "Todoist") else { panic!() };
        assert_eq!(safe.kind, ChangeKind::Update { task_id: "t1".into(), content: None, description: None, priority: Some(4), due: Some(Some(day("2026-11-13"))) });

        // Everything changed elsewhere: nothing left, dropped with every field named.
        let mut other = base.clone();
        other.content = "Buy bread".into();
        other.priority = 2;
        other.due = Some(day("2026-11-20").preview());
        let Resolution::Dropped(reason) = resolve(&change, Some(&base), Some(&other), "Google Tasks") else { panic!() };
        assert_eq!(reason, "It was changed elsewhere while Tickpane could not reach Google Tasks; the new name, priority and date were not applied.");
        // Everything as asked already: done, silently.
        let mut done = base.clone();
        done.content = "Buy oat milk".into();
        done.priority = 4;
        done.due = Some(day("2026-11-13").preview());
        assert_eq!(resolve(&change, Some(&base), Some(&done), "Todoist"), Resolution::Done);
        // A removed date that is gone already is as asked; a date removed elsewhere clashes with a new one.
        let clear = Change::update("t1", None, None, None, Some(None)).unwrap();
        let mut undated = base.clone();
        undated.due = None;
        assert_eq!(resolve(&clear, Some(&base), Some(&undated), "Todoist"), Resolution::Done);
        let later = Change::update("t1", None, None, None, Some(Some(&day("2026-11-13")))).unwrap();
        let Resolution::Dropped(reason) = resolve(&later, Some(&base), Some(&undated), "Todoist") else { panic!() };
        assert!(reason.ends_with("the new date was not applied."), "{reason}");
        // Two fields that clash.
        let both = Change::update("t1", Some("Buy oat milk"), None, None, Some(Some(&day("2026-11-13")))).unwrap();
        let Resolution::Dropped(reason) = resolve(&both, Some(&base), Some(&other), "Todoist") else { panic!() };
        assert!(reason.ends_with("the new name and date were not applied."), "{reason}");
        // A description changed elsewhere.
        let notes = Change::update("t1", None, Some("Ask first"), None, None).unwrap();
        let mut described = base.clone();
        described.description = "Other notes".into();
        let Resolution::Dropped(reason) = resolve(&notes, Some(&base), Some(&described), "Google Tasks") else { panic!() };
        assert!(reason.ends_with("the new description was not applied."), "{reason}");
    }

    #[test]
    fn a_move_is_sent_unless_the_task_is_gone_there_already_or_moved_elsewhere() {
        let base = named("t1", "Buy milk");
        let change = Change::move_to_project("t1", "work");
        assert_eq!(resolve(&change, Some(&base), Some(&base), "Todoist"), Resolution::Send(change.clone()));
        let Resolution::Dropped(reason) = resolve(&change, Some(&base), None, "Todoist") else { panic!() };
        assert!(reason.ends_with("; it was not moved."), "{reason}");
        let mut there = base.clone();
        there.project_id = Some("work".into());
        assert_eq!(resolve(&change, Some(&base), Some(&there), "Todoist"), Resolution::Done);
        let mut elsewhere = base.clone();
        elsewhere.project_id = Some("errands".into());
        let Resolution::Dropped(reason) = resolve(&change, Some(&base), Some(&elsewhere), "Google Tasks") else { panic!() };
        assert_eq!(reason, "It was moved elsewhere while Tickpane could not reach Google Tasks; it was not moved here.");
    }

    #[test]
    fn a_restore_is_sent_unless_the_task_is_open_again_or_a_repeating_one_moved_on() {
        let back = Change::uncomplete("t1");
        assert_eq!(resolve(&back, None, None, "Todoist"), Resolution::Send(back.clone()));
        assert_eq!(resolve(&back, None, Some(&named("t1", "Buy milk")), "Todoist"), Resolution::Done);

        let every_day = |date: &str| task(json!({ "id": "r", "content": "Water", "due": { "date": date, "string": "every day", "is_recurring": true } }));
        let occurrence = Change::uncomplete_occurrence("r", &day("2026-11-11"));
        let base = every_day("2026-11-12");
        assert_eq!(resolve(&occurrence, Some(&base), Some(&base), "Todoist"), Resolution::Send(occurrence.clone()));
        let Resolution::Dropped(reason) = resolve(&occurrence, Some(&base), Some(&every_day("2026-11-13")), "Todoist") else { panic!() };
        assert_eq!(reason, "It was changed elsewhere while Tickpane could not reach Todoist; it was not restored.");
        let Resolution::Dropped(reason) = resolve(&occurrence, Some(&base), None, "Todoist") else { panic!() };
        assert!(reason.ends_with("; it was not restored."), "{reason}");
    }

    #[test]
    fn the_overlay_shows_each_kind_of_change_in_order() {
        let every_day = |date: &str| serde_json::from_value::<Due>(json!({ "date": date, "string": "every day", "is_recurring": true })).unwrap();
        let snapshot = tasks(&[
            task(json!({ "id": "t1", "content": "Buy milk", "project_id": "home", "child_order": 1 })),
            task(json!({ "id": "t2", "content": "Parent", "project_id": "home", "section_id": "s1", "child_order": 2 })),
            task(json!({ "id": "t3", "content": "Child", "project_id": "home", "section_id": "s1", "parent_id": "t2" })),
            task(json!({ "id": "t4", "content": "Already at work", "project_id": "work", "child_order": 7 })),
            task(json!({ "id": "r", "content": "Water", "due": { "date": "2026-11-13", "string": "every day", "is_recurring": true } })),
        ]);
        let done_before = named("t9", "Done before");
        let items = vec![
            Queued::change(rename("t1", "Buy oat milk"), Some(snapshot["t1"].clone()), None, 1),
            Queued::change(Change::update("t1", None, None, Some(4), Some(Some(&day("2026-11-14")))).unwrap(), None, None, 2),
            Queued::change(Change::move_to_project("t2", "work"), None, None, 3),
            Queued::change(Change::close("t4"), None, None, 4),
            Queued::change(Change::uncomplete("t9"), None, Some(done_before), 5),
            Queued::change(Change::uncomplete_occurrence("r", &DueInput::from_due(&every_day("2026-11-12"))), None, None, 6),
            Queued::add("k1", NewTask { text: " Call mum ".into(), due: Some(day("2026-11-15")), project_id: None, ..NewTask::default() }, 7),
            Queued::add("k2", NewTask { text: "Plan".into(), due: None, project_id: Some("work".into()), ..NewTask::default() }, 8),
        ];
        let shown = overlay(&snapshot, &projects(), &items);
        let t1 = &shown.tasks["t1"];
        assert_eq!((t1.content.as_str(), t1.priority, t1.due.as_ref().unwrap().date.as_str()), ("Buy oat milk", 4, "2026-11-14"));
        // Moved: last in the project, out of its section, with its subtask.
        let t2 = &shown.tasks["t2"];
        assert_eq!((t2.project_id.as_deref(), t2.section_id.as_deref(), t2.child_order), (Some("work"), None, 8));
        assert_eq!((shown.tasks["t3"].project_id.as_deref(), shown.tasks["t3"].parent_id.as_deref()), (Some("work"), Some("t2")));
        // Closed: still there, hidden as ticked.
        assert!(shown.tasks.contains_key("t4"));
        assert_eq!(shown.closing, ["t4"]);
        // Restored: back, open; a repeating one back at the date that was done.
        assert!(!shown.tasks["t9"].checked);
        let repeating = shown.tasks["r"].due.as_ref().unwrap();
        assert_eq!((repeating.date.as_str(), repeating.string.as_str(), repeating.is_recurring), ("2026-11-12", "every day", true));
        // Added: a temporary task, in the inbox when no project is given, after the others.
        let added = &shown.tasks["pending:k1"];
        assert_eq!((added.content.as_str(), added.project_id.as_deref(), added.due.as_ref().unwrap().date.as_str()), ("Call mum", Some("inbox"), "2026-11-15"));
        let planned = &shown.tasks["pending:k2"];
        assert_eq!((planned.project_id.as_deref(), planned.child_order), (Some("work"), 9));
        // One mark for each item, in order.
        let marks: Vec<(&str, PendingKind, &str)> = shown.marks.iter().map(|mark| (mark.id.as_str(), mark.kind, mark.queue_id.as_str())).collect();
        assert_eq!(marks.len(), 8);
        assert_eq!(marks[0], ("t1", PendingKind::Edit, items[0].id.as_str()));
        assert_eq!((marks[2].1, marks[3].1, marks[4].1, marks[5].1, marks[6].1), (PendingKind::Move, PendingKind::Close, PendingKind::Restore, PendingKind::Restore, PendingKind::Add));
        assert_eq!(marks[6].0, "pending:k1");
        // The snapshot itself is untouched.
        assert_eq!(snapshot["t1"].content, "Buy milk");
        assert_eq!(serde_json::to_value(&shown.marks[6]).unwrap(), json!({ "id": "pending:k1", "kind": "add", "queueId": "k1" }));
    }

    #[test]
    fn one_task_as_it_shows_has_its_own_queued_changes_laid_over() {
        let known = named("t1", "Buy milk");
        let items = vec![
            Queued::change(rename("t1", "Buy oat milk"), None, None, 1),
            Queued::change(rename("t2", "Other"), None, None, 2),
            Queued::change(Change::move_to_project("t1", "work"), None, None, 3),
            Queued::change(Change::uncomplete("t9"), None, Some(named("t9", "Back")), 4),
        ];
        let shown = shown_one(Some(&known), &items, "t1").unwrap();
        assert_eq!((shown.content.as_str(), shown.project_id.as_deref()), ("Buy oat milk", Some("work")));
        assert_eq!(shown_one(None, &items, "t9").unwrap().content, "Back");
        assert_eq!(shown_one(None, &items, "t5"), None);
    }

    #[test]
    fn a_later_item_takes_the_value_the_service_wrote_for_an_earlier_one_in_its_base() {
        let base = task(json!({ "id": "t1", "content": "Buy milk", "due": { "date": "2026-11-12" } }));
        let first = Change::update("t1", None, None, None, Some(Some(&day("2026-11-13T09:00:00")))).unwrap();
        let mut shown = base.clone();
        apply_fields(&mut shown, &first.kind);
        let mut items = vec![Queued::change(Change::update("t1", None, None, None, Some(Some(&day("2026-11-14")))).unwrap(), Some(shown), None, 2)];
        // Todoist writes the time apart from the date.
        let written = task(json!({ "id": "t1", "content": "Buy milk", "due": { "date": "2026-11-13T09:00:00", "datetime": "2026-11-13T08:00:00Z" } }));
        rebase(&mut items, &first, &written);
        let QueuedOp::Change { change, base: Some(rebased), .. } = &items[0].op else { panic!() };
        assert_eq!(rebased.due, written.due);
        // So the second is not taken for one that was changed elsewhere.
        assert_eq!(resolve(change, Some(rebased), Some(&written), "Todoist"), Resolution::Send(change.clone()));
    }

    #[test]
    fn the_pending_list_names_what_each_item_does() {
        let snapshot = tasks(&[named("t1", "Buy milk")]);
        let base = Some(snapshot["t1"].clone());
        let label_of = |change: Change| label(&Queued::change(change, base.clone(), None, 1), &snapshot, &projects());
        assert_eq!(label_of(Change::close("t1")), "Complete “Buy milk”");
        assert_eq!(label_of(rename("t1", "Buy oat milk")), "Rename “Buy milk”");
        assert_eq!(label_of(Change::update("t1", None, None, None, Some(None)).unwrap()), "Reschedule “Buy milk”");
        assert_eq!(label_of(Change::update("t1", Some("x"), None, Some(2), None).unwrap()), "Change “Buy milk”");
        assert_eq!(label_of(Change::move_to_project("t1", "work")), "Move “Buy milk” to Work");
        assert_eq!(label_of(Change::move_to_project("t1", "gone")), "Move “Buy milk”");
        let restored = Queued::change(Change::uncomplete("t9"), None, Some(named("t9", "Done before")), 1);
        assert_eq!(label(&restored, &snapshot, &projects()), "Restore “Done before”");
        let added = Queued::add("k", NewTask { text: " Call mum ".into(), due: None, project_id: None, ..NewTask::default() }, 1);
        assert_eq!(label(&added, &snapshot, &projects()), "Add “Call mum”");
    }

    #[test]
    fn the_words_for_a_switch_a_disconnect_and_a_task_still_to_add() {
        assert_eq!(
            not_sent_yet(2, SourceKind::Todoist),
            "2 changes could not be sent to Todoist yet. Try again when Todoist can be reached, or discard them in the pending list."
        );
        assert!(not_sent_yet(1, SourceKind::Notion).starts_with("1 change could not be sent to Notion yet."));
        assert_eq!(dropped_at_disconnect(3, SourceKind::Notion), "3 changes waiting for Notion were dropped.");
        assert_eq!(dropped_at_disconnect(1, SourceKind::GoogleTasks), "1 change waiting for Google Tasks was dropped.");
        assert_eq!(still_waiting(SourceKind::Todoist), "That task is still waiting to be added to Todoist.");
        assert!(is_temp(&temp_id("abc")) && !is_temp("t1"));
        assert!(passes(&ApiError::Server("x".into())) && passes(&ApiError::RateLimited(None)) && passes(&ApiError::Network("x".into())));
        assert!(!passes(&ApiError::Unauthorized) && !passes(&ApiError::Setup("x".into())) && !passes(&ApiError::Rejected { status: 400, message: "x".into() }));
    }

    #[test]
    fn a_pending_item_has_the_shape_the_page_reads() {
        let item = PendingItem {
            source: SourceKind::Todoist,
            id: "q1".into(),
            kind: PendingKind::Close,
            label: "Complete “Buy milk”".into(),
            task_id: Some("t1".into()),
            made_at: 5,
            attempts: 2,
            last_error: Some("Could not reach Todoist: no connection.".into()),
            uncertain: false,
        };
        assert_eq!(
            serde_json::to_value(&item).unwrap(),
            json!({ "source": "todoist", "id": "q1", "kind": "close", "label": "Complete “Buy milk”", "taskId": "t1", "madeAt": 5, "attempts": 2, "lastError": "Could not reach Todoist: no connection.", "uncertain": false })
        );
    }
}
