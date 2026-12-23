//! Keeps the snapshots in step with the sources on show: for each one, an
//! incremental read on a timer, one more whenever the user asks, and back-off
//! while the source is unreachable. What the user changes from the widget is
//! in `actions`, what was completed today in `done`.
//!
//! Each source has a lane (`Lane`), which is what the whole engine was when
//! one source was shown at a time: its own token, snapshot, cache file,
//! queue, loop and back-off. The hub (`SyncEngine`, in `hub`) holds the five
//! lanes, which of them are shown and where new tasks go, and sends each
//! request of the pages to the lane it is for. One lane's trouble never holds
//! up another.
//!
//! A lane that is not shown holds nothing in memory and its loop waits.
//! Showing one puts its token and cache in place, so its tasks show at once;
//! hiding one sends its ticked tasks and its queue first and saves its cache.
//!
//! Changes that cannot reach the source wait in its queue (`queue`), on disk,
//! and show at once laid over the snapshot; they are sent after the next
//! successful sync.
//!
//! The pages hear of a lane's state from several threads. What the filter
//! found, what was completed and how the syncing goes are therefore read when
//! they are sent, one sender at a time for each (`Lane::publish_filter`,
//! `publish_done`, `emit_status`), and never sent from the main thread (why:
//! `Lane::emitting_filter`), so that an older state never comes after a newer
//! one. The tasks, which can be large, carry a number instead
//! (`TaskData::seq`), and the page keeps the newest.

mod actions;
mod done;
mod hub;
mod queue;
mod report;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::Notify;

pub use self::actions::{TaskEdit, Unchanged};
use self::actions::{ClosedTask, ClosingTask, Closings, Preview};
use self::done::Done;
pub use self::done::{DoneEntry, DoneSource, DoneToday};
pub use self::hub::{start, SyncEngine};
pub use self::queue::{PendingItem, PendingMark};
use self::queue::Queued;
use crate::credentials::SecretStore;
use crate::diagnostics;
use crate::source::model::{self, ApiError, Project, SyncDelta, Task, FULL_SYNC_TOKEN};
use crate::source::notion::{NotionDatabase, NotionMapping, NotionSchema, NOT_AVAILABLE};
use crate::source::{SourceKind, Sources};
use crate::store::{self, DataView, Snapshot};

const STATUS_EVENT: &str = "sync-status";
const DATA_EVENT: &str = "tasks-data";
const FILTER_EVENT: &str = "filter-result";

/// Changes made elsewhere (an AI chat, the phone) show up within this long.
const POLL_INTERVAL: Duration = Duration::from_secs(45);
/// Never sync more often than this, however often a refresh is requested.
const MIN_GAP: Duration = Duration::from_secs(5);
/// Filters such as "today" change with the clock, so re-run an unchanged one this often.
const FILTER_MAX_AGE: Duration = Duration::from_secs(5 * 60);
/// With nothing changed, still rewrite the cache this often so "last updated" stays honest.
const CACHE_SAVE_INTERVAL_MS: u64 = 5 * 60 * 1000;
/// Waits after consecutive failures, in seconds; the last one repeats.
const RETRY_DELAYS: [u64; 4] = [15, 30, 60, 120];
/// While changes wait in the queue, an unreachable source is tried at least this often.
const QUEUE_RETRY: Duration = Duration::from_secs(30);
/// With no usable token (or the lane not shown) there is nothing to do
/// until `connect` or showing the source wakes the loop.
const WAIT_FOR_TOKEN: Duration = Duration::from_secs(60 * 60);
/// With something to change in Settings first, the source is asked again
/// this often, for a change made in the service itself (the database shared
/// again, a property put back); a new mapping, a switch, a connect or a
/// refresh wakes the loop sooner.
const WAIT_FOR_SETUP: Duration = Duration::from_secs(5 * 60);
/// How many times hiding a source (or putting another Notion database in
/// use) sends what waits and what was ticked, when more came while it was
/// on its way, before it gives up and nothing changes.
const LEAVING_ROUNDS: u32 = 3;

/// How long the engine waits for one thing or another. Tests make them short.
#[derive(Clone, Copy, Debug)]
struct Timings {
    /// How long a ticked task waits before the source is told, so that Undo only has to cancel.
    undo_window: Duration,
    /// How long quitting (or hiding a source) may wait for the last ticked
    /// tasks, and hiding for the queue, to reach the source.
    exit_timeout: Duration,
    /// How long disconnecting or hiding waits for a request that is being answered just then.
    settle_wait: Duration,
    /// The source is not asked for its list of completed tasks more often than this.
    done_gap: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Timings {
            undo_window: Duration::from_secs(5),
            exit_timeout: Duration::from_secs(4),
            settle_wait: Duration::from_secs(2),
            done_gap: Duration::from_secs(15),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Auth {
    /// No token saved yet.
    Missing,
    Ok,
    /// The source rejected the saved token.
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Idle,
    Syncing,
    /// The last sync could not reach the source.
    Offline,
    /// The source answered, but with a failure, or something must be changed in Settings first.
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    /// The source this is the status of.
    pub source: SourceKind,
    pub auth: Auth,
    pub phase: Phase,
    pub error: Option<String>,
    /// When the last successful sync finished, in Unix milliseconds.
    pub synced_at: Option<u64>,
    /// False until the first successful sync, when there are no tasks to show at all.
    pub has_snapshot: bool,
    /// What must be done in Settings before the source can be read, as a sentence.
    pub setup: Option<String>,
    /// How many changes wait in the queue to be sent.
    pub pending: usize,
    /// Why the latest of them that was tried could not be sent, as a sentence.
    pub pending_error: Option<String>,
}

/// What the filter endpoint said about one query.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResult {
    /// The source whose filter this is.
    pub source: SourceKind,
    pub query: String,
    /// `None` when the filter could not be run; see `error`.
    pub tasks: Option<Vec<Task>>,
    pub error: Option<String>,
}

/// What the page shows of one source: the snapshot with the queue laid over
/// it, and what the user has just done to it.
#[derive(Clone, Serialize)]
pub struct TaskData {
    /// The source these tasks are from; every id in here is that source's.
    pub source: SourceKind,
    #[serde(flatten)]
    pub snapshot: DataView,
    /// Tasks the user ticked off that the source has not confirmed as done yet.
    /// They are still in the snapshot; the page leaves them out.
    pub closing: Vec<ClosingTask>,
    /// The completions made here that the source has confirmed, in the last
    /// two days (`Snapshot::closed_here`). By these the page can tell a task
    /// that was done from one that is back (refused, dropped or undone) once
    /// it has left `closing`. Its date does not say: a repeating task that
    /// counts from the day it is done can get the date it had.
    pub closed: Vec<ClosedTask>,
    /// The tasks (and temporary tasks) with a change waiting to be sent.
    pub pending: Vec<PendingMark>,
    /// Counts up with each reading of the tasks, in the order the engine
    /// held them: a large payload serialised on one thread can reach the page
    /// after a smaller, newer one sent from another, and the page keeps the newer.
    pub seq: u64,
}

/// The last `TaskData::seq` given.
static DATA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Everything the page needs of one shown source when it starts.
#[derive(Clone, Serialize)]
pub struct DataBundle {
    pub source: SourceKind,
    pub status: SyncStatus,
    pub data: TaskData,
    pub filter: Option<FilterResult>,
}

/// What has become of one occurrence of a task, for a reminder about to be
/// shown or one already on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occurrence {
    /// Still open, and still due at that moment.
    Open,
    /// Ticked in the widget a moment ago; the source may not know yet, and Undo can bring it back.
    Closing,
    /// Completed, deleted or moved to another time, or not known at all.
    Gone,
}

/// Whom a request is made for: a source, the secret it is made with, and
/// which time the tasks on show were put in place. An answer for anyone else,
/// because the user hid the source, connected another account or chose
/// another database meanwhile, is dropped when it arrives.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Session {
    kind: SourceKind,
    token: String,
    generation: u64,
}

/// Told of each done list (`SyncEngine::on_done_today`).
type DoneListener = Arc<dyn Fn(&DoneToday) + Send + Sync>;

/// One source's engine. Its source is fixed when it is made; the hub shows
/// and hides it.
pub struct Lane {
    /// The source this lane is for.
    kind: SourceKind,
    inner: Mutex<Inner>,
    wake: Notify,
    /// Made once, and shared by the five lanes.
    sources: Arc<Sources>,
    /// Credential Manager: where the sources' secrets are.
    secrets: Arc<dyn SecretStore>,
    /// Where a source keeps what it needs as a secret but is none (the
    /// Markdown notes' folder): a file in the config folder (`store`).
    local: Arc<dyn SecretStore>,
    /// A test run against stand-ins: their credential entries are used.
    mock: bool,
    /// Each source's cache file is in here (`SourceKind::cache_file`).
    cache_dir: PathBuf,
    timings: Timings,
    /// Held for the length of each request that reads from the source in
    /// order, so that cursors are used in the order the source hands them out.
    sync_gate: tokio::sync::Mutex<()>,
    /// One show, hide, connect or disconnect of this source at a time.
    accounts: tokio::sync::Mutex<()>,
    /// One flush of the queue at a time.
    flush_gate: tokio::sync::Mutex<()>,
    /// One write of the queue file at a time. True while the file could be
    /// neither read nor kept aside when it was loaded: it is not written over
    /// until it can be kept aside.
    queue_file: Mutex<bool>,
    /// Held while the pages are told what the filter found, what was
    /// completed or how the syncing goes, so that they hear in order: whoever
    /// has the turn reads the state as it is by then, and sends it before the
    /// next one reads. One for each, so that a done list on its way into the
    /// history's file holds up neither of the others. Never waited for with
    /// the lane's own lock held, which is let go before anything is sent.
    ///
    /// None of the three may be sent from the main thread. What that thread
    /// sends reaches a web view at once; what any other sends is posted to
    /// the event loop, and reaches it when the main thread comes to it. So a
    /// newer state sent from there would go past an older one still on its
    /// way, and the page would end with the older, whoever had the turn.
    emitting_filter: Mutex<()>,
    emitting_done: Mutex<()>,
    emitting_status: Mutex<()>,
    /// Told of each done list right after the pages (`publish_done`). Set once.
    done_listener: OnceLock<DoneListener>,
}

/// What a step taken together with a sync response changed.
#[derive(Default)]
struct Touched {
    /// Something the page shows, besides what the response itself changed.
    data: bool,
    /// The filter result on hand.
    filter: bool,
    /// The snapshot is known to be behind the source; sync again soon.
    stale: bool,
}

struct Inner {
    /// Where the tasks of this lane come from; never changes.
    source: SourceKind,
    /// The widget shows this source's tasks. A lane that is not shown holds
    /// no token, snapshot or queue in memory.
    shown: bool,
    token: Option<String>,
    /// Goes up each time other tasks are put in place: shown again, another account or database.
    generation: u64,
    auth: Auth,
    phase: Phase,
    error: Option<String>,
    /// What the source said must be changed in Settings before it can be read.
    setup: Option<String>,
    snapshot: Snapshot,
    /// Query of the filter view, while that view is showing.
    filter_query: Option<String>,
    filter: Option<FilterResult>,
    /// Counts the changes of `filter` that the pages are to hear of (`filter_changed`).
    filter_revision: u64,
    /// The last of them they were sent (`Lane::publish_filter`).
    filter_sent: u64,
    /// The number of the last request that ran the filter (`Lane::fetch_filter`).
    filter_asked: u64,
    /// The request whose answer was the last one taken: the answer to an
    /// earlier one, should it still come, is out of date.
    filter_answered: u64,
    filter_fetched: Option<Instant>,
    /// Re-run the filter on the next cycle even if nothing changed (manual refresh).
    filter_forced: bool,
    failures: u32,
    cache_saved_ms: u64,
    closing: Closings,
    /// What was completed today, from the source's list and from here.
    done: Done,
    /// A secret is saved for this source, kept here so that the pages' state
    /// never has to ask Credential Manager.
    connected: bool,
    /// This source's changes waiting to be sent, in the order they were made.
    queue: Vec<Queued>,
    /// A failure that may pass stopped the last flush: nothing more is sent
    /// from the queue until a sync goes through.
    queue_blocked: bool,
    /// The place in the order of the next change the user makes
    /// (`Queued::seq`). Only goes up, whatever the clock does.
    next_seq: u64,
    /// Changes on their way to the source that show in the snapshot before
    /// it has answered, in the order they were made.
    previews: Vec<Preview>,
    /// The tasks adds made, or found made, since the source was put in use:
    /// none of them is the task a later add whose answer was lost made.
    added: HashSet<String>,
}

impl Inner {
    fn new(token: Option<String>, snapshot: Snapshot, filter_query: Option<String>) -> Inner {
        Inner {
            source: SourceKind::Todoist,
            shown: false,
            generation: 0,
            auth: if token.is_some() { Auth::Ok } else { Auth::Missing },
            connected: token.is_some(),
            token,
            phase: Phase::Idle,
            error: None,
            setup: None,
            snapshot,
            filter_query,
            filter: None,
            filter_revision: 0,
            filter_sent: 0,
            filter_asked: 0,
            filter_answered: 0,
            filter_fetched: None,
            filter_forced: false,
            failures: 0,
            cache_saved_ms: now_ms(),
            closing: Closings::default(),
            done: Done::default(),
            queue: Vec::new(),
            queue_blocked: false,
            next_seq: 1,
            previews: Vec::new(),
            added: HashSet::new(),
        }
    }

    /// Takes `count` places in the order changes are made, one after the
    /// other, and returns the first.
    fn reserve(&mut self, count: usize) -> u64 {
        let first = self.next_seq.max(1);
        self.next_seq = first.saturating_add(count.max(1) as u64);
        first
    }

    /// The changes made from now on come after these.
    fn order_after(&mut self, items: &[Queued]) {
        let last = items.iter().map(|item| item.seq).max().unwrap_or(0);
        self.next_seq = self.next_seq.max(last.saturating_add(1));
    }

    /// Other tasks are put in place: what was on its way, and what adds
    /// made, belong to the ones that leave.
    fn forget_flights(&mut self) {
        self.previews.clear();
        self.added.clear();
    }

    fn session(&self) -> Option<Session> {
        self.token.clone().map(|token| Session { kind: self.source, token, generation: self.generation })
    }

    /// Whether this source holds a filter: the filter view's query, or its
    /// answer. Only then can the page hold an answer of this source's, and
    /// only then is it told the answer is gone when the source starts over. A
    /// filter answer of none names no source, and the page clears every
    /// source's with it: from a source without a filter it would clear the
    /// answer of the one that has it, and nothing would bring that back until
    /// its filter ran again.
    fn holds_filter(&self) -> bool {
        self.filter_query.is_some() || self.filter.is_some()
    }

    /// Puts another answer of the filter in place, or none, for
    /// `Lane::publish_filter` to send.
    fn set_filter(&mut self, filter: Option<FilterResult>) {
        self.filter = filter;
        self.filter_changed();
    }

    /// The filter's answer has changed, and the pages are to hear of it.
    fn filter_changed(&mut self) {
        self.filter_revision += 1;
    }

    /// Whether the tasks on show are still the ones `session` asked for.
    fn holds(&self, session: &Session) -> bool {
        self.source == session.kind && self.generation == session.generation && self.token.as_deref() == Some(session.token.as_str())
    }

    /// Puts other tasks and another queue of this source in place of the
    /// ones it holds: when it is shown (from its cache), hidden (none), or
    /// given another Notion database. Ticked tasks, the done list and the
    /// filter belong to the ones that leave. Whether the pages are to hear
    /// that the filter's answer is gone is for the caller (`filter_changed`).
    fn install(&mut self, token: Option<String>, snapshot: Snapshot, queue: Vec<Queued>) {
        self.generation += 1;
        self.auth = if token.is_some() { Auth::Ok } else { Auth::Missing };
        self.token = token;
        self.phase = Phase::Idle;
        self.error = None;
        self.setup = None;
        self.snapshot = snapshot;
        self.filter_query = None;
        self.filter = None;
        self.filter_fetched = None;
        self.filter_forced = false;
        self.failures = 0;
        self.cache_saved_ms = now_ms();
        self.closing.clear();
        self.done = Done::for_source(self.source);
        self.forget_flights();
        // What waits for it is checked against its tasks once a sync has read them.
        self.queue_blocked = !queue.is_empty();
        self.order_after(&queue);
        self.queue = queue;
    }
}

impl Lane {
    /// The lane of `kind`. A shown one reads its token, cache and queue as
    /// the active source did at start; one that is not shown only whether a
    /// secret is saved for it, which stays where it is. `filter_query` is
    /// the filter view's query, for the lane that runs it.
    #[allow(clippy::too_many_arguments)]
    fn new(
        kind: SourceKind,
        sources: Arc<Sources>,
        secrets: Arc<dyn SecretStore>,
        local: Arc<dyn SecretStore>,
        mock: bool,
        cache_dir: PathBuf,
        timings: Timings,
        shown: bool,
        filter_query: Option<String>,
    ) -> Lane {
        let store: &dyn SecretStore = if kind.keeps_secret_locally() { &*local } else { &*secrets };
        let secret = store.load(kind.credential_target(mock)).unwrap_or_else(|error| {
            eprintln!("credentials: {error}");
            None
        });
        let connected = secret.is_some();
        let token = secret.filter(|_| shown);
        // A cache without a token belongs to no account we can sync as; do not show it.
        let snapshot = if token.is_some() { store::load(&cache_dir.join(kind.cache_file())) } else { Snapshot::default() };
        let mut inner = Inner::new(token, snapshot, filter_query.filter(|_| shown));
        inner.source = kind;
        inner.shown = shown;
        inner.done = Done::for_source(kind);
        inner.connected = connected;
        let mut stuck = false;
        if shown {
            // What was waiting when the app last ended shows at once; the first sync sends it.
            let (waiting, aside) = queue::load_for(&cache_dir, kind);
            inner.order_after(&waiting);
            inner.queue = waiting;
            // Checked against the tasks as they are now, which the first sync reads.
            inner.queue_blocked = !inner.queue.is_empty();
            stuck = aside;
        }
        Lane {
            kind,
            inner: Mutex::new(inner),
            wake: Notify::new(),
            sources,
            secrets,
            local,
            mock,
            cache_dir,
            timings,
            sync_gate: tokio::sync::Mutex::new(()),
            accounts: tokio::sync::Mutex::new(()),
            flush_gate: tokio::sync::Mutex::new(()),
            queue_file: Mutex::new(stuck),
            emitting_filter: Mutex::new(()),
            emitting_done: Mutex::new(()),
            emitting_status: Mutex::new(()),
            done_listener: OnceLock::new(),
        }
    }

    /// The source this lane is for.
    pub fn kind(&self) -> SourceKind {
        self.kind
    }

    pub fn bundle(&self) -> DataBundle {
        let inner = self.lock();
        DataBundle { source: self.kind, status: status_of(&inner), data: task_data(&inner), filter: inner.filter.clone() }
    }

    /// The projects (task lists) alone, in their order: what quick add's
    /// list chooser needs, without every task.
    pub fn projects(&self) -> Vec<Project> {
        self.lock().snapshot.projects_in_order()
    }

    /// Whether the widget shows this source's tasks.
    pub fn is_shown(&self) -> bool {
        self.lock().shown
    }

    /// Whether a secret is saved for this source.
    pub fn is_connected(&self) -> bool {
        self.lock().connected
    }

    /// What the source said must be changed in Settings first, while it is shown.
    fn live_setup(&self) -> Option<String> {
        let inner = self.lock();
        inner.setup.clone().filter(|_| inner.shown)
    }

    /// Whether this source has a project (task list) of this id.
    pub fn knows_project(&self, id: &str) -> bool {
        self.lock().snapshot.projects.contains_key(id)
    }

    /// The saved secret of a source that keeps it outside Credential Manager
    /// because it is none (the Markdown notes' folder), for Settings to show.
    /// Always `None` for a source whose secret is a secret.
    pub fn local_secret(&self) -> Option<String> {
        if !self.kind.keeps_secret_locally() {
            return None;
        }
        {
            let inner = self.lock();
            if inner.shown {
                return inner.token.clone();
            }
        }
        self.local.load(self.kind.credential_target(self.mock)).ok().flatten()
    }

    /// The label names this source's tasks know, for quick add's parser: the
    /// snapshot's labels and every label on its tasks, each once (case-blind,
    /// the first spelling kept), sorted.
    pub fn labels(&self) -> Vec<String> {
        let inner = self.lock();
        let mut seen: HashSet<String> = HashSet::new();
        let mut names: Vec<String> = Vec::new();
        let listed = inner.snapshot.labels.values().map(|label| &label.name);
        let on_tasks = inner.snapshot.tasks.values().flat_map(|task| task.labels.iter());
        for name in listed.chain(on_tasks) {
            let name = name.trim();
            if !name.is_empty() && seen.insert(name.to_lowercase()) {
                names.push(name.to_string());
            }
        }
        names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
        names
    }

    /// Where this source's secret is kept: Credential Manager, or, for a
    /// source whose secret is none, the config folder's file.
    fn store(&self) -> &dyn SecretStore {
        if self.kind.keeps_secret_locally() {
            &*self.local
        } else {
            &*self.secrets
        }
    }

    /// What has become of a task's occurrence at `due` (as `model::moment_of`
    /// reads it), by the tasks as they show now: a completion waiting in the
    /// queue counts as one ticked a moment ago.
    pub fn occurrence(&self, id: &str, due: &str) -> Occurrence {
        let inner = self.lock();
        let shown = queue::shown_one(inner.snapshot.tasks.get(id), &inner.queue, id);
        let same = shown.as_ref().and_then(|task| task.due.as_ref()).is_some_and(|known| model::moment_of(known) == due);
        let queued_close = inner.queue.iter().any(|item| item.kind() == queue::PendingKind::Close && item.task_id() == id);
        match (same, inner.closing.contains(id) || queued_close) {
            (false, _) => Occurrence::Gone,
            (true, true) => Occurrence::Closing,
            (true, false) => Occurrence::Open,
        }
    }

    /// Whether `id` is this lane's: a task in its snapshot or filter result,
    /// a task still waiting to be added, a waiting change, or a completion
    /// in its done list. Only for sending a request that names no source to
    /// the lane it is for.
    fn holds_id(&self, id: &str) -> bool {
        {
            let inner = self.lock();
            if actions::find_task(&inner, id).is_some() || inner.queue.iter().any(|item| item.id == id || item.task_id() == id) {
                return true;
            }
        }
        // A completion's key is the task's id and its time.
        id.contains('@') && self.done_today().items.iter().any(|entry| entry.key == id)
    }

    /// Asks for a sync now (subject to `MIN_GAP`).
    pub fn refresh(&self) {
        self.lock().filter_forced = true;
        self.wake.notify_one();
    }

    /// Tells the lane which filter the page is showing, or `None` for the
    /// other views. Called on the main thread, so the page hears that the
    /// last answer is gone from a task (`emitting_filter`).
    pub fn set_filter_query<R: Runtime>(&self, app: &AppHandle<R>, query: Option<String>) {
        let run = query.is_some();
        {
            let mut inner = self.lock();
            if inner.filter_query == query {
                return;
            }
            inner.filter_query = query;
            inner.set_filter(None);
            inner.filter_fetched = None;
        }
        let (app, kind) = (app.clone(), self.kind);
        tauri::async_runtime::spawn(async move {
            let lane = app.state::<SyncEngine>().lane(kind).clone();
            lane.publish_filter(&app);
            if run {
                // Run it straight away rather than waiting for the next sync cycle.
                lane.fetch_filter(&app).await;
            }
        });
    }

    /// Checks this source's secret and, if the source accepts it, saves it.
    /// A shown source starts over with it; one that is not shown keeps the
    /// tasks the check brought, when it brought them, in its cache for when
    /// it is shown.
    pub async fn connect_source<R: Runtime>(&self, app: &AppHandle<R>, token: String) -> Result<(), String> {
        let kind = self.kind;
        let token = token.trim().to_string();
        if token.is_empty() {
            return Err(kind.missing_secret());
        }
        let _accounts = self.accounts.lock().await;
        let checked = self.sources.get(kind).check(&token).await.map_err(|error| match error {
            ApiError::Unauthorized => kind.rejected_on_connect(),
            ApiError::Network(_) => kind.unreachable_on_connect(),
            other => sentence(&other.describe(kind)),
        })?;
        self.store().save(kind.credential_target(self.mock), kind.credential_user(), &token)?;
        self.put_in_use(app, token, checked);
        Ok(())
    }

    /// Takes a secret that the source's own sign-in has already saved (the
    /// Google sign-in): checked like a connected one, and put in use with the
    /// tasks its check read. It stays in use when the check fails, since the
    /// sign-in stands all the same; the failure comes back as a sentence.
    pub async fn take_secret<R: Runtime>(&self, app: &AppHandle<R>, secret: String) -> Option<String> {
        let kind = self.kind;
        let _accounts = self.accounts.lock().await;
        let (checked, problem) = match self.sources.get(kind).check(&secret).await {
            Ok(checked) => (checked, None),
            Err(ApiError::Network(_)) => (None, Some(format!("Could not reach {} to read the tasks yet; they come at the next try.", kind.name()))),
            Err(error) => (None, Some(sentence(&error.describe(kind)))),
        };
        self.put_in_use(app, secret, checked);
        problem
    }

    /// A secret saved for this source now: it counts as connected, and, if
    /// it is shown, it starts over with it and with what its check read.
    fn put_in_use<R: Runtime>(&self, app: &AppHandle<R>, token: String, checked: Option<SyncDelta>) {
        let now = now_ms();
        let mut fresh = Snapshot::default();
        if let Some(delta) = checked {
            fresh.apply(delta, now);
        }
        let shown = {
            let mut inner = self.lock();
            inner.connected = true;
            inner.shown
        };
        if !shown {
            self.keep_cache(&fresh);
            return;
        }

        let (snapshot, data) = {
            let mut inner = self.lock();
            // The filter, if this source runs it, runs again in the next cycle
            // (its query stays); a source without one has no answer to clear.
            if inner.holds_filter() {
                inner.set_filter(None);
            }
            inner.token = Some(token);
            inner.generation += 1;
            inner.snapshot = fresh;
            inner.auth = Auth::Ok;
            inner.phase = Phase::Idle;
            inner.error = None;
            inner.setup = None;
            inner.failures = 0;
            inner.filter_fetched = None;
            inner.cache_saved_ms = now;
            // Tasks ticked off under the previous account are not this account's to complete.
            inner.closing.clear();
            inner.forget_flights();
            // The queue stays: a token turned down (and given again) holds it
            // back, and what waits is checked against this account's tasks
            // before it is sent, once a sync has read them.
            inner.queue_blocked = true;
            inner.done = Done::for_source(self.kind);
            (inner.snapshot.clone(), task_data(&inner))
        };
        self.keep_cache(&snapshot);
        emit(app, DATA_EVENT, data);
        self.publish_filter(app);
        self.publish_done(app);
        self.emit_status(app);
        self.want_done(app);
        // The loop may be parked waiting for a token; get it going again.
        self.wake.notify_one();
    }

    /// What could stop this source from being shown, found out before any
    /// other is hidden: the source refuses (Google Tasks signed in without
    /// Tasks allowed), or its secret cannot be read. Otherwise its secret,
    /// if one is saved.
    fn ready_to_show(&self) -> Result<Option<String>, String> {
        if let Some(reason) = self.sources.get(self.kind).refuses_switch() {
            return Err(reason);
        }
        self.store().load(self.kind.credential_target(self.mock)).map_err(|error| sentence(&error))
    }

    /// Shows this source's tasks: its token (`token`, from `ready_to_show`)
    /// and its cache are put in place, so its tasks show at once, with what
    /// waited for it when it was last shown; the loop reads what changed.
    async fn show<R: Runtime>(&self, app: &AppHandle<R>, token: Option<String>) {
        let _accounts = self.accounts.lock().await;
        let snapshot = if token.is_some() { store::load(&self.cache_path()) } else { Snapshot::default() };
        // What waited for it when it was last shown comes with it.
        let (waiting, stuck) = queue::load_for(&self.cache_dir, self.kind);
        if stuck {
            *self.queue_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        }
        let data = {
            let mut inner = self.lock();
            inner.connected = token.is_some();
            inner.install(token, snapshot, waiting);
            // Whatever source it is: none has an answer of its filter yet.
            inner.filter_changed();
            inner.shown = true;
            task_data(&inner)
        };
        self.publish_filter(app);
        emit(app, DATA_EVENT, data);
        self.publish_done(app);
        self.emit_status(app);
        self.want_done(app);
        self.wake.notify_one();
    }

    /// Stops showing this source's tasks. The tasks ticked in the last few
    /// seconds and the changes waiting go to the source first, and so do any
    /// ticked or made while those are on their way; its cache is saved; then
    /// it holds nothing. The error is a message for the user, and then
    /// nothing has changed, as when ticked tasks could not be sent.
    async fn hide<R: Runtime>(&self, app: &AppHandle<R>) -> Result<(), String> {
        let _accounts = self.accounts.lock().await;
        let (mut kept, gate) = self
            .when_all_sent(app, |inner| {
                let kept = std::mem::take(&mut inner.snapshot);
                let kept = (inner.token.is_some() && kept.is_loaded()).then_some(kept);
                // Nothing waits and nothing ticked is unconfirmed (`when_all_sent`).
                inner.install(None, Snapshot::default(), Vec::new());
                inner.shown = false;
                kept
            })
            .await?;
        if let Some(kept) = &mut kept {
            // An answer that arrives from now on is dropped, and a change that
            // was on show but not confirmed may be in this copy. The first
            // read after it is shown again is a full one, which puts both
            // right; the copy still shows at once.
            kept.sync_token.clear();
            self.save_cache(kept);
        }
        drop(gate);
        Ok(())
    }

    /// For hiding this source or putting another Notion database in use:
    /// the changes waiting are sent first, then the tasks ticked in the last
    /// few seconds. Then, with the gate held (as long as `settle_wait`
    /// allows, so that a request answered just then is folded in first) and
    /// under the lock, `then` runs on what the lane holds, but only when
    /// nothing waits in the queue and nothing ticked is unconfirmed: a change
    /// that joined the queue, or a task ticked, while the others were on their
    /// way would otherwise leave with the tasks it is about. Each change that
    /// joins the queue or is ticked does so under the lock, while the tasks
    /// it was made for are on show (`Inner::holds`), so none can come between
    /// that look and `then`. Should something have come, the round is made
    /// again, at most `LEAVING_ROUNDS` times in all and not once the exit
    /// timeout has passed since the first; then the error says what still
    /// waits. That bound is looked at between rounds only: a round takes as
    /// long as its own steps allow (sending the queue, then the ticked tasks,
    /// each within its time-out, then up to `settle_wait` for the gate), so
    /// the whole may last a few times the exit timeout, with the caller's
    /// account lock held all along. On an error nothing has changed: the lane is shown, with its
    /// queue (in memory and in its file) and its ticked tasks.
    ///
    /// Returns what `then` returned, and the gate, held for what is to be
    /// done before an answer may be folded in again.
    async fn when_all_sent<R: Runtime, T>(
        &self,
        app: &AppHandle<R>,
        then: impl FnOnce(&mut Inner) -> T,
    ) -> Result<(T, Option<tokio::sync::MutexGuard<'_, ()>>), String> {
        let began = Instant::now();
        let mut round = 0;
        loop {
            round += 1;
            // The changes waiting would wait unseen once their tasks leave:
            // they are sent first, or nothing changes.
            self.empty_queue(app, self.kind).await?;
            // They would be lost: rather change nothing yet.
            let unsent = self.send_waiting_closes().await;
            if unsent > 0 {
                return Err(not_sent_yet(unsent, self.kind));
            }
            // A request may be answered just then; let it be folded in first.
            let gate = tokio::time::timeout(self.timings.settle_wait, self.sync_gate.lock()).await.ok();
            let (waiting, ticked) = {
                let mut inner = self.lock();
                let (waiting, ticked) = (inner.queue.len(), inner.closing.unconfirmed_count());
                if waiting == 0 && ticked == 0 {
                    return Ok((then(&mut inner), gate));
                }
                (waiting, ticked)
            };
            drop(gate);
            if round >= LEAVING_ROUNDS || began.elapsed() >= self.timings.exit_timeout {
                if waiting == 0 {
                    return Err(not_sent_yet(ticked, self.kind));
                }
                // The file as the queue is now, should what joined it not be written down yet.
                self.save_queue();
                return Err(queue::not_sent_yet(waiting, self.kind));
            }
            diagnostics::info(
                "sync",
                &format!("{}: {waiting} change(s) joined the queue and {ticked} task(s) were ticked while the rest was sent; sending again", self.kind.name()),
            );
        }
    }

    /// Forgets this source's account. The token leaves Credential Manager and
    /// its tasks the cache file. For a shown source the tasks leave memory too
    /// and the page is told, which takes it back to its connect screen; tasks
    /// ticked in the last few seconds are sent first, while there is still a
    /// token to send them with; those that cannot be sent are named in the
    /// note, since the token goes all the same. The other sources are not touched.
    ///
    /// The error is a message for the user, and then nothing has changed.
    /// `Ok` may carry a note about something that did not go cleanly, and
    /// says whether the source was shown.
    async fn disconnect<R: Runtime>(&self, app: &AppHandle<R>) -> Result<(Option<String>, bool), String> {
        let kind = self.kind;
        let _accounts = self.accounts.lock().await;
        let source = self.sources.get(kind);
        if !self.lock().shown {
            let secret = self.store().load(kind.credential_target(self.mock)).unwrap_or_else(|error| {
                eprintln!("credentials: {error}");
                None
            });
            let ended = source.forget_account(secret.as_deref()).await?;
            self.store().delete(kind.credential_target(self.mock)).map_err(|error| sentence(&error))?;
            self.lock().connected = false;
            // What waited for it in its own file goes with the account.
            let waiting = queue::load(&self.queue_path()).0.len();
            let dropped = self.forget_queue(waiting);
            return Ok((joined(joined(dropped, ended), self.forget_cache()), false));
        }

        let unsent = self.send_waiting_closes().await;
        // The ticked tasks are sent first, while there is still a secret to send them with.
        let secret = self.lock().token.clone();
        let ended = source.forget_account(secret.as_deref()).await?;
        self.store().delete(kind.credential_target(self.mock)).map_err(|error| sentence(&error))?;

        let (data, waiting) = {
            let mut inner = self.lock();
            // From here on an answer still on its way is for an account that
            // is no longer connected, and is dropped when it arrives.
            inner.token = None;
            inner.generation += 1;
            inner.auth = Auth::Missing;
            inner.phase = Phase::Idle;
            inner.error = None;
            inner.setup = None;
            inner.snapshot = Snapshot::default();
            inner.set_filter(None);
            inner.filter_fetched = None;
            inner.filter_forced = false;
            inner.failures = 0;
            inner.closing.clear();
            inner.forget_flights();
            inner.done = Done::for_source(kind);
            inner.connected = false;
            // The changes waiting for it go with the account.
            let waiting = std::mem::take(&mut inner.queue).len();
            inner.queue_blocked = false;
            (task_data(&inner), waiting)
        };
        // An answer that was already being folded in may still be writing the
        // cache; let it finish, so that the file is not written after it is deleted.
        let _ = tokio::time::timeout(self.timings.settle_wait, self.sync_gate.lock()).await;
        let unsent = (unsent > 0).then(|| not_sent_before_disconnect(unsent, kind));
        let dropped = self.forget_queue(waiting);
        let note = joined(joined(joined(unsent, dropped), ended), self.forget_cache());

        self.publish_filter(app);
        emit(app, DATA_EVENT, data);
        self.publish_done(app);
        self.emit_status(app);
        Ok((note, true))
    }

    /// The databases shared with the Notion integration, for the settings page.
    async fn notion_databases(&self) -> Result<Vec<NotionDatabase>, String> {
        let notion = self.sources.notion().ok_or(NOT_AVAILABLE)?;
        let secret = self.secret_of()?;
        notion.databases(&secret).await.map_err(|error| sentence(&error.describe(SourceKind::Notion)))
    }

    /// A Notion data source's properties and a suggested mapping.
    async fn notion_schema(&self, data_source_id: &str) -> Result<NotionSchema, String> {
        let notion = self.sources.notion().ok_or(NOT_AVAILABLE)?;
        let secret = self.secret_of()?;
        notion.schema(&secret, data_source_id).await.map_err(|error| sentence(&error.describe(SourceKind::Notion)))
    }

    /// Puts a Notion mapping in use, once the database as it is now has been
    /// found to fit it. Another database's tasks are not this one's, so its
    /// copy goes, once the changes waiting for it and the tasks ticked in it
    /// have been sent, with any made while those are on their way: when they
    /// cannot be, nothing changes and the error says so. With Notion shown, a read
    /// follows at once. (The Notion lane's.)
    async fn set_notion_mapping<R: Runtime>(&self, app: &AppHandle<R>, mapping: NotionMapping) -> Result<(), String> {
        let notion = self.sources.notion().ok_or(NOT_AVAILABLE)?;
        let secret = self.secret_of()?;
        notion.check_mapping(&secret, &mapping).await.map_err(|error| sentence(&error.describe(SourceKind::Notion)))?;
        let _accounts = self.accounts.lock().await;
        let moved = notion.mapping().is_some_and(|old| old.data_source_id != mapping.data_source_id);
        let shown = self.is_shown();
        if moved && shown {
            // What waits, and what was ticked, is about the pages of the
            // database in use: sent first, or the change waits. The other
            // database is put in use in the same step as its tasks leave.
            let (data, gate) = self
                .when_all_sent(app, |inner| {
                    notion.set_mapping(Some(mapping));
                    let held_filter = inner.holds_filter();
                    let token = inner.token.take();
                    // Nothing waits and nothing ticked is unconfirmed (`when_all_sent`).
                    inner.install(token, Snapshot::default(), Vec::new());
                    // Notion runs no filter, so this says nothing to the page
                    // about the filter answer of the source that runs one.
                    if held_filter {
                        inner.filter_changed();
                    }
                    task_data(inner)
                })
                .await?;
            self.publish_filter(app);
            emit(app, DATA_EVENT, data);
            self.publish_done(app);
            drop(gate);
        } else {
            notion.set_mapping(Some(mapping));
        }
        if moved {
            if let Some(note) = self.forget_cache() {
                eprintln!("{note}");
            }
        }
        if shown {
            self.lock().setup = None;
            self.emit_status(app);
            self.want_done(app);
            self.refresh();
        }
        Ok(())
    }

    /// This source's secret: the one in use while it is shown, else the saved one.
    fn secret_of(&self) -> Result<String, String> {
        let in_use = {
            let inner = self.lock();
            inner.shown.then(|| inner.token.clone())
        };
        let secret = match in_use {
            Some(token) => token,
            None => self.store().load(self.kind.credential_target(self.mock)).map_err(|error| sentence(&error))?,
        };
        secret.ok_or_else(|| format!("Connect {} first.", self.kind.name()))
    }

    /// Writes the cache one last time before the app exits.
    pub fn flush(&self) {
        let snapshot = {
            let inner = self.lock();
            if !inner.snapshot.is_loaded() {
                return;
            }
            inner.snapshot.clone()
        };
        self.save_cache(&snapshot);
    }

    /// One sync attempt. Returns how long to wait before the next automatic one.
    async fn cycle<R: Runtime>(&self, app: &AppHandle<R>) -> Duration {
        let gate = self.sync_gate.lock().await;
        let (session, cursor) = {
            let mut inner = self.lock();
            let Some(session) = inner.session().filter(|_| inner.auth != Auth::Invalid) else {
                return WAIT_FOR_TOKEN;
            };
            inner.phase = Phase::Syncing;
            (session, inner.snapshot.next_sync_token().to_string())
        };
        self.emit_status(app);

        let source = self.sources.get(session.kind);
        let began = Instant::now();
        let run_filter = match source.sync(&session.token, &cursor).await {
            Ok(delta) => {
                let (changed, full) = (delta.tasks.len(), delta.full_sync);
                diagnostics::info(
                    "sync",
                    &format!("{} cycle ok ({}) in {} ms: {changed} task(s) changed", session.kind.name(), if full { "full" } else { "incremental" }, began.elapsed().as_millis()),
                );
                self.absorb(app, &session, delta, |inner| {
                    // The source answers: what waits may be sent again.
                    inner.queue_blocked = false;
                    Touched::default()
                })
            }
            Err(error) => {
                diagnostics::warn("sync", &format!("{} cycle failed after {} ms: {} error", session.kind.name(), began.elapsed().as_millis(), queue::error_kind(&error)));
                return self.finish_err(app, &session, &cursor, error);
            }
        };
        // The filter has its own endpoint and needs no place in the queue.
        drop(gate);
        match run_filter {
            // Hidden, or another account put in use, while this request was in flight.
            None => MIN_GAP,
            Some(run_filter) => {
                if run_filter {
                    self.fetch_filter(app).await;
                }
                // Against the tasks just read, the changes waiting go out.
                self.flush_queue(app, false).await;
                self.emit_status(app);
                POLL_INTERVAL
            }
        }
    }

    /// Folds a sync response into the snapshot, saves it and tells the page.
    /// `also` runs once the response is in, with the lock still held, for
    /// changes that have to show together with it. Returns whether the filter
    /// should be run again, or `None` if the response is for an account that is
    /// no longer the connected one.
    fn absorb<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        session: &Session,
        delta: SyncDelta,
        also: impl FnOnce(&mut Inner) -> Touched,
    ) -> Option<bool> {
        let now = now_ms();
        let (data, filter_touched, to_save, run_filter, read_done) = {
            let mut inner = self.lock();
            if !inner.holds(session) {
                return None;
            }
            // Something was completed, here or elsewhere: a task that leaves as
            // done, or a repeating one that moved on to another date, which is
            // all a sync says of a repeating task completed in another app.
            let completions = delta.full_sync
                || delta.tasks.iter().any(|task| {
                    task.checked
                        || (task.due.as_ref().is_some_and(|due| due.is_recurring)
                            && inner.snapshot.tasks.get(&task.id).is_some_and(|known| known.due != task.due))
                });
            let read_done = completions || inner.done.is_stale();
            let mut changed = inner.snapshot.apply(delta, now);
            // A completed repeating task that was only waiting to hear its next date now has it.
            changed |= inner.closing.release_confirmed();
            let touched = also(&mut inner);
            changed |= touched.data;
            if touched.filter {
                // As good as the answer to a request made just now: that of
                // one still on its way may be from before the ticked tasks
                // were done, and would bring them back.
                inner.filter_asked += 1;
                inner.filter_answered = inner.filter_asked;
                inner.filter_changed();
            }
            inner.auth = Auth::Ok;
            inner.phase = Phase::Idle;
            inner.error = None;
            inner.setup = None;
            inner.failures = 0;

            let save_due = changed || now.saturating_sub(inner.cache_saved_ms) >= CACHE_SAVE_INTERVAL_MS;
            if save_due {
                inner.cache_saved_ms = now;
            }
            let to_save = save_due.then(|| inner.snapshot.clone());

            let filter_stale = inner.filter_fetched.is_none_or(|at| at.elapsed() >= FILTER_MAX_AGE);
            let run_filter = inner.filter_query.is_some() && (changed || filter_stale || inner.filter_forced);
            inner.filter_forced = false;
            (changed.then(|| task_data(&inner)), touched.filter, to_save, run_filter, read_done)
        };

        if let Some(snapshot) = to_save {
            self.save_cache(&snapshot);
        }
        // The filter result goes first: a task taken out of both lists must not
        // show for a moment from the filter's copy of it.
        if filter_touched {
            self.publish_filter(app);
        }
        if let Some(data) = data {
            emit(app, DATA_EVENT, data);
        }
        if read_done {
            self.want_done(app);
        }
        Some(run_filter)
    }

    /// The source turned the token down outside the regular sync: the page
    /// shows the reconnect screen, and the loop stops until a new token arrives.
    fn token_rejected<R: Runtime>(&self, app: &AppHandle<R>, session: &Session) {
        {
            let mut inner = self.lock();
            if !inner.holds(session) {
                return;
            }
            inner.auth = Auth::Invalid;
            inner.phase = Phase::Error;
            inner.error = Some(sentence(&ApiError::Unauthorized.describe(session.kind)));
        }
        self.emit_status(app);
    }

    /// The source said that something must be changed in Settings first.
    fn setup_needed<R: Runtime>(&self, app: &AppHandle<R>, session: &Session, message: &str) {
        {
            let mut inner = self.lock();
            if !inner.holds(session) {
                return;
            }
            inner.setup = Some(message.to_string());
            inner.phase = Phase::Error;
            inner.error = Some(sentence(message));
        }
        self.emit_status(app);
    }

    fn finish_err<R: Runtime>(&self, app: &AppHandle<R>, session: &Session, cursor: &str, error: ApiError) -> Duration {
        let name = session.kind.name();
        let (delay, noticed) = {
            let mut inner = self.lock();
            if !inner.holds(session) {
                return MIN_GAP;
            }
            inner.failures += 1;
            inner.error = Some(sentence(&error.describe(session.kind)));

            // A filter view with no answer yet would otherwise look like it is still
            // loading. Say why there is nothing; a later successful sync runs it.
            let filter_notice = match (&inner.filter_query, &inner.filter) {
                (Some(query), None) => Some(FilterResult {
                    source: session.kind,
                    query: query.clone(),
                    tasks: None,
                    error: Some(format!("{name} could not be reached, so this filter has not been run yet.")),
                }),
                _ => None,
            };
            let noticed = filter_notice.is_some();
            if noticed {
                inner.set_filter(filter_notice);
            }

            let backoff = Duration::from_secs(RETRY_DELAYS[(inner.failures as usize - 1).min(RETRY_DELAYS.len() - 1)]);
            let delay = match error {
                ApiError::Unauthorized => {
                    inner.auth = Auth::Invalid;
                    inner.phase = Phase::Error;
                    WAIT_FOR_TOKEN
                }
                ApiError::Network(_) => {
                    inner.phase = Phase::Offline;
                    // Changes are waiting: the connection is tried again sooner,
                    // so that they go soon after it is back.
                    if inner.queue.is_empty() {
                        backoff
                    } else {
                        backoff.min(QUEUE_RETRY)
                    }
                }
                ApiError::RateLimited(wait) => {
                    inner.phase = Phase::Error;
                    Duration::from_secs(wait.unwrap_or(60).clamp(30, 15 * 60))
                }
                ApiError::Setup(message) => {
                    // Asked again in a few minutes, in case it is put right in the
                    // service itself; sooner when Settings change or the user asks.
                    inner.setup = Some(message);
                    inner.phase = Phase::Error;
                    WAIT_FOR_SETUP
                }
                ApiError::Rejected { .. } if cursor != FULL_SYNC_TOKEN => {
                    // The saved sync token is no longer accepted; start again from a full sync.
                    inner.snapshot.sync_token.clear();
                    inner.phase = Phase::Error;
                    backoff
                }
                ApiError::Rejected { .. } | ApiError::Server(_) => {
                    inner.phase = Phase::Error;
                    backoff.max(Duration::from_secs(60))
                }
            };
            (delay, noticed)
        };
        if noticed {
            self.publish_filter(app);
        }
        self.emit_status(app);
        delay
    }

    /// Runs the filter on show and publishes the result if that filter is
    /// still the one on show. Two runs can be out at once (the one that
    /// choosing a filter starts, and a cycle's or a change's), and may be
    /// answered in either order: they are numbered as they start, and an
    /// answer never takes the place of a later request's.
    async fn fetch_filter<R: Runtime>(&self, app: &AppHandle<R>) {
        let (session, query, number) = {
            let mut inner = self.lock();
            let (Some(session), Some(query)) = (inner.session(), inner.filter_query.clone()) else {
                return;
            };
            inner.filter_asked += 1;
            (session, query, inner.filter_asked)
        };
        let source = self.sources.get(session.kind);
        let result = match source.filter(&session.token, &query).await {
            Ok(tasks) => FilterResult { source: session.kind, query: query.clone(), tasks: Some(tasks), error: None },
            Err(ApiError::Rejected { message, .. }) => {
                FilterResult { source: session.kind, query: query.clone(), tasks: None, error: Some(sentence(&message)) }
            }
            Err(error) => {
                // Connection trouble: keep showing an earlier result for this query if there is one.
                let mut inner = self.lock();
                let has_earlier = inner.filter.as_ref().is_some_and(|earlier| earlier.query == query && earlier.tasks.is_some());
                if has_earlier || number < inner.filter_answered || inner.filter_query.as_deref() != Some(query.as_str()) || !inner.holds(&session) {
                    return;
                }
                // No answer, so it does not count as one: that of an earlier
                // request still on its way is taken when it comes.
                let error = Some(sentence(&error.describe(session.kind)));
                inner.set_filter(Some(FilterResult { source: session.kind, query, tasks: None, error }));
                drop(inner);
                self.publish_filter(app);
                return;
            }
        };

        let changed = {
            let mut inner = self.lock();
            // Another filter is showing by now, the account was disconnected
            // meanwhile, or a later request has been answered already.
            if inner.filter_query.as_deref() != Some(query.as_str()) || !inner.holds(&session) || number < inner.filter_answered {
                return;
            }
            inner.filter_answered = number;
            inner.filter_fetched = Some(Instant::now());
            let changed = inner.filter.as_ref() != Some(&result);
            if changed {
                inner.set_filter(Some(result));
            }
            changed
        };
        if changed {
            self.publish_filter(app);
        }
    }

    /// Tells the pages what the filter on show has found, unless they have
    /// heard: each change is sent once, and one overtaken by another while it
    /// waited for its turn not at all. Nothing is said of a source hidden meanwhile.
    fn publish_filter<R: Runtime>(&self, app: &AppHandle<R>) {
        let _order = self.emitting_filter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let filter = {
            let mut inner = self.lock();
            if !inner.shown || inner.filter_sent == inner.filter_revision {
                return;
            }
            inner.filter_sent = inner.filter_revision;
            inner.filter.clone()
        };
        emit(app, FILTER_EVENT, filter);
    }

    fn cache_path(&self) -> PathBuf {
        self.cache_dir.join(self.kind.cache_file())
    }

    fn queue_path(&self) -> PathBuf {
        self.cache_dir.join(self.kind.queue_file())
    }

    /// Deletes this source's queue file, and those kept aside as unreadable,
    /// for a disconnect: `waiting` changes were in it. A note for the user
    /// when there were any.
    fn forget_queue(&self, waiting: usize) -> Option<String> {
        let kind = self.kind;
        let mut stuck = self.queue_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *stuck = false;
        let path = self.queue_path();
        let mut files = queue::aside_paths(&path);
        files.push(path);
        for each in files {
            if let Err(error) = queue::forget(&each) {
                crate::diagnostics::error("queue", &format!("a queue file of {} could not be deleted ({:?})", kind.name(), error.kind()));
            }
        }
        (waiting > 0).then(|| {
            crate::diagnostics::warn("queue", &format!("dropped {waiting} waiting change(s) for {} at disconnect", kind.name()));
            queue::dropped_at_disconnect(waiting, kind)
        })
    }

    fn save_cache(&self, snapshot: &Snapshot) {
        let path = self.cache_path();
        if let Err(error) = store::save(&path, snapshot) {
            eprintln!("cache: could not save {}: {error}", path.display());
        }
    }

    /// Writes what a check of a new secret brought, or, when it brought
    /// nothing, removes what an earlier account left.
    fn keep_cache(&self, snapshot: &Snapshot) {
        if snapshot.is_loaded() {
            self.save_cache(snapshot);
        } else if let Some(note) = self.forget_cache() {
            eprintln!("{note}");
        }
    }

    /// Deletes this source's cache. A note for the user when that failed.
    fn forget_cache(&self) -> Option<String> {
        let path = self.cache_path();
        store::forget(&path).err().map(|error| {
            eprintln!("cache: could not delete {}: {error}", path.display());
            format!("Disconnected, but the copy of your tasks kept on this PC could not be deleted ({error}): {}", path.display())
        })
    }

    /// Tells the page how this source's syncing goes, while it is shown: a
    /// request of a source hidden while it was on its way says nothing.
    fn emit_status<R: Runtime>(&self, app: &AppHandle<R>) {
        let _order = self.emitting_status.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let status = {
            let inner = self.lock();
            if !inner.shown {
                return;
            }
            status_of(&inner)
        };
        emit(app, STATUS_EVENT, status);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The tasks for the page: the snapshot as it is while nothing waits, else
/// with the queue laid over it. Always made under the lane's lock, so that
/// `seq` follows the order of the lane's own changes.
fn task_data(inner: &Inner) -> TaskData {
    let seq = DATA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let closed = inner.snapshot.closed_here.iter().map(|each| ClosedTask { id: each.task.id.clone(), at: each.at }).collect();
    if inner.queue.is_empty() {
        return TaskData { source: inner.source, snapshot: inner.snapshot.view(), closing: inner.closing.view(), closed, pending: Vec::new(), seq };
    }
    let shown = queue::overlay(&inner.snapshot.tasks, &inner.snapshot.projects, &inner.queue);
    let mut closing = inner.closing.view();
    for id in shown.closing {
        if !closing.iter().any(|each| each.id == id) {
            closing.push(ClosingTask { id, undoable: false });
        }
    }
    TaskData { source: inner.source, snapshot: inner.snapshot.view_over(&shown.tasks), closing, closed, pending: shown.marks, seq }
}

fn status_of(inner: &Inner) -> SyncStatus {
    SyncStatus {
        source: inner.source,
        auth: inner.auth,
        phase: inner.phase,
        error: inner.error.clone(),
        synced_at: inner.snapshot.synced_at,
        has_snapshot: inner.snapshot.is_loaded(),
        setup: inner.setup.clone(),
        pending: inner.queue.len(),
        pending_error: inner.queue.iter().rev().find_map(|item| item.last_error.clone()),
    }
}

fn emit<R: Runtime, S: Serialize + Clone>(app: &AppHandle<R>, event: &str, payload: S) {
    if let Err(error) = app.emit(event, &payload) {
        eprintln!("could not send {event} to the widget: {error}");
    }
    #[cfg(test)]
    tests::record(app, event, &payload);
}

/// "1 ticked task", "2 ticked tasks".
fn ticked_tasks(count: usize) -> String {
    match count {
        1 => "1 ticked task".to_string(),
        _ => format!("{count} ticked tasks"),
    }
}

/// Why a source was not hidden (or left): what was ticked in it would be lost.
fn not_sent_yet(count: usize, kind: SourceKind) -> String {
    let name = kind.name();
    format!("{} could not be sent to {name} yet. Try again when {name} can be reached.", ticked_tasks(count))
}

/// Two notes as one, either of which may be missing.
fn joined(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) => Some(format!("{first} {second}")),
        (first, second) => first.or(second),
    }
}

/// What a disconnect could not do before the token went.
fn not_sent_before_disconnect(count: usize, kind: SourceKind) -> String {
    let (name, them) = (kind.name(), if count == 1 { "it is" } else { "they are" });
    format!("{} could not be sent to {name} before it was disconnected, so {them} still open there.", ticked_tasks(count))
}

/// Capitalises the first letter and ends with a full stop, for messages shown to the user.
fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().chain(chars).collect();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}
