//! Keeps the snapshot in step with the active source: one incremental read on
//! a timer, one more whenever the user asks, and back-off while the source is
//! unreachable. What the user changes from the widget is in `actions`, what
//! was completed today in `done`.
//!
//! One source is active at a time. Each keeps its own secret and cache file;
//! switching sends the active source's ticked tasks, saves its cache and then
//! puts the other's token and cache in place, so the other shows at once.
//!
//! Changes that cannot reach the source wait in its queue (`queue`), on disk,
//! and show at once laid over the snapshot; they are sent after the next
//! successful sync.

mod actions;
mod done;
mod queue;
mod report;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::Notify;

pub use self::actions::{TaskEdit, Unchanged};
use self::actions::{ClosingTask, Closings, Preview};
pub use self::done::DoneToday;
use self::done::{Done, DONE_EVENT};
pub use self::queue::{PendingItem, PendingMark};
use self::queue::Queued;
use crate::credentials::{CredentialManager, LocalStore, SecretStore, LOCAL_FILE};
use crate::diagnostics;
use crate::google::GoogleAuth;
use crate::microsoft::MicrosoftAuth;
use crate::source::markdown::{Folders, MarkdownOptions, MarkdownSource};
use crate::source::model::{self, ApiError, Project, SyncDelta, Task, FULL_SYNC_TOKEN};
use crate::source::notion::{NotionDatabase, NotionMapping, NotionSchema, NOT_AVAILABLE};
use crate::source::{self, Source, SourceInfo, SourceKind, Sources};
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
/// With no usable token there is nothing to do until `connect` wakes the loop.
const WAIT_FOR_TOKEN: Duration = Duration::from_secs(60 * 60);
/// With something to change in Settings first, the source is asked again
/// this often, for a change made in the service itself (the database shared
/// again, a property put back); a new mapping, a switch, a connect or a
/// refresh wakes the loop sooner.
const WAIT_FOR_SETUP: Duration = Duration::from_secs(5 * 60);

/// How long the engine waits for one thing or another. Tests make them short.
#[derive(Clone, Copy, Debug)]
struct Timings {
    /// How long a ticked task waits before the source is told, so that Undo only has to cancel.
    undo_window: Duration,
    /// How long quitting (or switching) may wait for the last ticked tasks,
    /// and a switch for the queue, to reach the source.
    exit_timeout: Duration,
    /// How long disconnecting or switching waits for a request that is being answered just then.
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
    pub query: String,
    /// `None` when the filter could not be run; see `error`.
    pub tasks: Option<Vec<Task>>,
    pub error: Option<String>,
}

/// What the page shows: the snapshot with the queue laid over it, and what
/// the user has just done to it.
#[derive(Clone, Serialize)]
pub struct TaskData {
    #[serde(flatten)]
    pub snapshot: DataView,
    /// Tasks the user ticked off that the source has not confirmed as done yet.
    /// They are still in the snapshot; the page leaves them out.
    pub closing: Vec<ClosingTask>,
    /// The tasks (and temporary tasks) with a change waiting to be sent.
    pub pending: Vec<PendingMark>,
    /// Counts up with each reading of the tasks, in the order the engine
    /// held them: a large payload serialised on one thread can reach the page
    /// after a smaller, newer one sent from another, and the page keeps the newer.
    pub seq: u64,
}

/// The last `TaskData::seq` given.
static DATA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Everything the page needs when it starts.
#[derive(Clone, Serialize)]
pub struct DataBundle {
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
/// because the user switched sources, connected another account or chose
/// another database meanwhile, is dropped when it arrives.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Session {
    kind: SourceKind,
    token: String,
    generation: u64,
}

pub struct SyncEngine {
    inner: Mutex<Inner>,
    wake: Notify,
    sources: Sources,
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
    /// One switch, connect or disconnect at a time.
    accounts: tokio::sync::Mutex<()>,
    /// One flush of the queue at a time.
    flush_gate: tokio::sync::Mutex<()>,
    /// One write of the queue file at a time. Holds the sources whose queue
    /// file could be neither read nor kept aside when it was loaded: it is
    /// not written over until it can be kept aside.
    queue_file: Mutex<HashSet<SourceKind>>,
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
    /// Where the tasks on show come from.
    source: SourceKind,
    token: Option<String>,
    /// Goes up each time other tasks are put in place: another source, account or database.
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
    filter_fetched: Option<Instant>,
    /// Re-run the filter on the next cycle even if nothing changed (manual refresh).
    filter_forced: bool,
    failures: u32,
    cache_saved_ms: u64,
    closing: Closings,
    /// What was completed today, from the source's list and from here.
    done: Done,
    /// The sources with a secret saved, kept here so that the pages' state
    /// never has to ask Credential Manager.
    connected: HashSet<SourceKind>,
    /// The active source's changes waiting to be sent, in the order they were made.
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
            generation: 0,
            auth: if token.is_some() { Auth::Ok } else { Auth::Missing },
            token,
            phase: Phase::Idle,
            error: None,
            setup: None,
            snapshot,
            filter_query,
            filter: None,
            filter_fetched: None,
            filter_forced: false,
            failures: 0,
            cache_saved_ms: now_ms(),
            closing: Closings::default(),
            done: Done::default(),
            connected: HashSet::new(),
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

    /// Whether the tasks on show are still the ones `session` asked for.
    fn holds(&self, session: &Session) -> bool {
        self.source == session.kind && self.generation == session.generation && self.token.as_deref() == Some(session.token.as_str())
    }

    /// Puts another source's tasks and queue in place of the ones on show.
    /// Ticked tasks, the done list and the filter belong to the one that leaves.
    fn install(&mut self, kind: SourceKind, token: Option<String>, snapshot: Snapshot, queue: Vec<Queued>) {
        self.source = kind;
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
        self.done = Done::for_source(kind);
        self.forget_flights();
        // What waits for it is checked against its tasks once a sync has read them.
        self.queue_blocked = !queue.is_empty();
        self.order_after(&queue);
        self.queue = queue;
    }
}

impl SyncEngine {
    /// `google` is the Google sign-in, which Google Tasks shares with the
    /// calendar; `microsoft` the Microsoft sign-in, which Microsoft To Do
    /// shares with Outlook Calendar. The Markdown notes' folder is kept in
    /// the config folder.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cache_dir: PathBuf,
        config_dir: &Path,
        active: SourceKind,
        filter_query: Option<String>,
        notion_mapping: Option<NotionMapping>,
        markdown_options: MarkdownOptions,
        google: Arc<GoogleAuth>,
        microsoft: Arc<MicrosoftAuth>,
    ) -> Result<SyncEngine, String> {
        let markdown = Arc::new(MarkdownSource::new(cache_dir.clone(), markdown_options, Folders::of_this_run()));
        let sources = Sources::new(notion_mapping, google, markdown, microsoft)?;
        let local = Arc::new(LocalStore::new(config_dir.join(LOCAL_FILE)));
        Ok(SyncEngine::with_parts(sources, Arc::new(CredentialManager), local, source::mock_mode(), cache_dir, active, filter_query, Timings::default()))
    }

    #[allow(clippy::too_many_arguments)]
    fn with_parts(
        sources: Sources,
        secrets: Arc<dyn SecretStore>,
        local: Arc<dyn SecretStore>,
        mock: bool,
        cache_dir: PathBuf,
        active: SourceKind,
        filter_query: Option<String>,
        timings: Timings,
    ) -> SyncEngine {
        let store = |kind: SourceKind| -> &dyn SecretStore { if kind.keeps_secret_locally() { &*local } else { &*secrets } };
        let token = store(active).load(active.credential_target(mock)).unwrap_or_else(|error| {
            eprintln!("credentials: {error}");
            None
        });
        // Of the other sources only whether they have a secret; it stays where it is.
        let connected = SourceKind::ALL
            .into_iter()
            .filter(|kind| match *kind == active {
                true => token.is_some(),
                false => store(*kind)
                    .load(kind.credential_target(mock))
                    .unwrap_or_else(|error| {
                        eprintln!("credentials: {error}");
                        None
                    })
                    .is_some(),
            })
            .collect();
        // A cache without a token belongs to no account we can sync as; do not show it.
        let snapshot = if token.is_some() { store::load(&cache_dir.join(active.cache_file())) } else { Snapshot::default() };
        let mut inner = Inner::new(token, snapshot, filter_query);
        inner.source = active;
        inner.done = Done::for_source(active);
        inner.connected = connected;
        // What was waiting when the app last ended shows at once; the first sync sends it.
        let (waiting, stuck) = queue::load_for(&cache_dir, active);
        inner.order_after(&waiting);
        inner.queue = waiting;
        // Checked against the tasks as they are now, which the first sync reads.
        inner.queue_blocked = !inner.queue.is_empty();
        let stuck: HashSet<SourceKind> = stuck.then_some(active).into_iter().collect();
        SyncEngine {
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
        }
    }

    pub fn bundle(&self) -> DataBundle {
        let inner = self.lock();
        DataBundle { status: status_of(&inner), data: task_data(&inner), filter: inner.filter.clone() }
    }

    /// The projects (task lists) alone, in their order: what quick add's
    /// list chooser needs, without every task.
    pub fn projects(&self) -> Vec<Project> {
        self.lock().snapshot.projects_in_order()
    }

    /// The source the tasks come from now.
    pub fn active_kind(&self) -> SourceKind {
        self.lock().source
    }

    pub fn active_source(&self) -> Arc<dyn Source> {
        self.sources.get(self.active_kind())
    }

    /// The name of the active source's entry in Credential Manager.
    pub fn token_entry(&self) -> &'static str {
        self.active_kind().credential_target(self.mock)
    }

    /// The Markdown notes source, for its options and what Settings shows of it.
    pub fn markdown(&self) -> Option<Arc<MarkdownSource>> {
        self.sources.markdown()
    }

    /// The saved secret of a source that keeps it outside Credential Manager
    /// because it is none (the Markdown notes' folder), for Settings to show.
    /// Always `None` for a source whose secret is a secret.
    pub fn local_secret(&self, kind: SourceKind) -> Option<String> {
        if !kind.keeps_secret_locally() {
            return None;
        }
        {
            let inner = self.lock();
            if inner.source == kind {
                return inner.token.clone();
            }
        }
        self.local.load(kind.credential_target(self.mock)).ok().flatten()
    }

    /// The label names the active source's tasks know, for quick add's
    /// parser: the snapshot's labels and every label on its tasks, each once
    /// (case-blind, the first spelling kept), sorted.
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

    /// Where a source's secret is kept: Credential Manager, or, for a source
    /// whose secret is none, the config folder's file.
    fn store(&self, kind: SourceKind) -> &dyn SecretStore {
        if kind.keeps_secret_locally() {
            &*self.local
        } else {
            &*self.secrets
        }
    }

    /// Whether any source has a secret saved: read for every source at start
    /// (a secret that could not be read counts as none) and kept up to date by
    /// connecting and disconnecting. Cheap: nothing is asked of Credential Manager.
    pub fn any_connected(&self) -> bool {
        !self.lock().connected.is_empty()
    }

    /// Every source as the pages see it, Todoist first. Cheap: nothing is asked of Credential Manager.
    pub fn source_infos(&self) -> Vec<SourceInfo> {
        let (active, connected, setup) = {
            let inner = self.lock();
            (inner.source, inner.connected.clone(), inner.setup.clone())
        };
        SourceKind::ALL
            .into_iter()
            .map(|kind| {
                let source = self.sources.get(kind);
                debug_assert_eq!(source.kind(), kind);
                let own = if kind == active { setup.clone() } else { None };
                SourceInfo {
                    kind,
                    name: kind.name(),
                    capabilities: source.capabilities(),
                    token_entry: kind.credential_target(self.mock),
                    connected: connected.contains(&kind),
                    active: kind == active,
                    setup: own.or_else(|| source.setup_needed()),
                }
            })
            .collect()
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

    /// Asks for a sync now (subject to `MIN_GAP`).
    pub fn refresh(&self) {
        self.lock().filter_forced = true;
        self.wake.notify_one();
    }

    /// Tells the engine which filter the page is showing, or `None` for the other views.
    pub fn set_filter_query<R: Runtime>(&self, app: &AppHandle<R>, query: Option<String>) {
        {
            let mut inner = self.lock();
            if inner.filter_query == query {
                return;
            }
            inner.filter_query = query.clone();
            inner.filter = None;
            inner.filter_fetched = None;
        }
        emit(app, FILTER_EVENT, Option::<FilterResult>::None);
        if query.is_some() {
            // Run it straight away rather than waiting for the next sync cycle.
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                app.state::<SyncEngine>().fetch_filter(&app).await;
            });
        }
    }

    /// Checks a source's secret and, if the source accepts it, saves it. For
    /// the active source the widget starts over with it; another source's
    /// tasks, when the check brought them, wait in its cache for when it is
    /// put in use.
    pub async fn connect_source<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind, token: String) -> Result<(), String> {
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
        self.store(kind).save(kind.credential_target(self.mock), kind.credential_user(), &token)?;
        self.put_in_use(app, kind, token, checked);
        Ok(())
    }

    /// Takes a secret that the source's own sign-in has already saved (the
    /// Google sign-in): checked like a connected one, and put in use with the
    /// tasks its check read. It stays in use when the check fails, since the
    /// sign-in stands all the same; the failure comes back as a sentence.
    pub async fn take_secret<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind, secret: String) -> Option<String> {
        let _accounts = self.accounts.lock().await;
        let (checked, problem) = match self.sources.get(kind).check(&secret).await {
            Ok(checked) => (checked, None),
            Err(ApiError::Network(_)) => (None, Some(format!("Could not reach {} to read the tasks yet; they come at the next try.", kind.name()))),
            Err(error) => (None, Some(sentence(&error.describe(kind)))),
        };
        self.put_in_use(app, kind, secret, checked);
        problem
    }

    /// A secret saved for `kind` now: the source counts as connected, and,
    /// if it is the active one, the widget starts over with it and with what
    /// its check read.
    fn put_in_use<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind, token: String, checked: Option<SyncDelta>) {
        let now = now_ms();
        let mut fresh = Snapshot::default();
        if let Some(delta) = checked {
            fresh.apply(delta, now);
        }
        let active = {
            let mut inner = self.lock();
            inner.connected.insert(kind);
            inner.source == kind
        };
        if !active {
            self.keep_cache(kind, &fresh);
            return;
        }

        let (snapshot, data) = {
            let mut inner = self.lock();
            inner.token = Some(token);
            inner.generation += 1;
            inner.snapshot = fresh;
            inner.auth = Auth::Ok;
            inner.phase = Phase::Idle;
            inner.error = None;
            inner.setup = None;
            inner.failures = 0;
            inner.filter = None;
            inner.filter_fetched = None;
            inner.cache_saved_ms = now;
            // Tasks ticked off under the previous account are not this account's to complete.
            inner.closing.clear();
            inner.forget_flights();
            // The queue stays: a token turned down (and given again) holds it
            // back, and what waits is checked against this account's tasks
            // before it is sent, once a sync has read them.
            inner.queue_blocked = true;
            inner.done = Done::for_source(kind);
            (inner.snapshot.clone(), task_data(&inner))
        };
        self.keep_cache(kind, &snapshot);
        emit(app, DATA_EVENT, data);
        emit(app, FILTER_EVENT, Option::<FilterResult>::None);
        emit(app, DONE_EVENT, self.done_today());
        self.emit_status(app);
        self.want_done(app);
        // The loop may be parked waiting for a token; get it going again.
        self.wake.notify_one();
    }

    /// Makes another source the one the tasks come from. The tasks ticked in
    /// the last few seconds go to the source they were ticked in first, and
    /// its cache is saved; then the other source's token and cache are put in
    /// place, so its tasks show at once, and the loop reads what changed.
    /// Returns whether it switched: the source already in use is left as it is.
    /// The error is a message for the user, and then nothing has changed, as
    /// when ticked tasks could not be sent to the source in use.
    pub async fn set_source<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind) -> Result<bool, String> {
        let _accounts = self.accounts.lock().await;
        let leaving = self.active_kind();
        if leaving == kind {
            return Ok(false);
        }
        if let Some(reason) = self.sources.get(kind).refuses_switch() {
            return Err(reason);
        }
        let token = self.store(kind).load(kind.credential_target(self.mock)).map_err(|error| sentence(&error))?;
        let snapshot = if token.is_some() { store::load(&self.cache_path(kind)) } else { Snapshot::default() };

        // The changes waiting for the source in use would wait unseen after
        // the switch: they are sent first, or the switch waits.
        self.empty_queue(app, leaving).await?;
        // They would be lost with the switch: rather not switch yet.
        let unsent = self.send_waiting_closes().await;
        if unsent > 0 {
            return Err(not_sent_yet(unsent, leaving));
        }
        // A request of the source that leaves may be answered just then; let it be folded in first.
        let gate = tokio::time::timeout(self.timings.settle_wait, self.sync_gate.lock()).await.ok();
        // What waited for the other source when it was last in use comes with it.
        let (waiting, stuck) = queue::load_for(&self.cache_dir, kind);
        if stuck {
            self.queue_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(kind);
        }
        let (left, mut kept, data) = {
            let mut inner = self.lock();
            let left = inner.source;
            let kept = std::mem::take(&mut inner.snapshot);
            let kept = (inner.token.is_some() && kept.is_loaded()).then_some(kept);
            if token.is_some() {
                inner.connected.insert(kind);
            } else {
                inner.connected.remove(&kind);
            }
            inner.install(kind, token, snapshot, waiting);
            (left, kept, task_data(&inner))
        };
        if let Some(kept) = &mut kept {
            // An answer that arrives from now on is dropped, and a change that
            // was on show but not confirmed may be in this copy. The first
            // read after coming back is a full one, which puts both right;
            // the copy still shows at once.
            kept.sync_token.clear();
            self.save_cache(left, kept);
        }
        drop(gate);

        emit(app, FILTER_EVENT, Option::<FilterResult>::None);
        emit(app, DATA_EVENT, data);
        emit(app, DONE_EVENT, self.done_today());
        self.emit_status(app);
        self.want_done(app);
        self.wake.notify_one();
        Ok(true)
    }

    /// Forgets a source's account. The token leaves Credential Manager and its
    /// tasks the cache file. For the active source the tasks leave memory too
    /// and the page is told, which takes it back to its connect screen; tasks
    /// ticked in the last few seconds are sent first, while there is still a
    /// token to send them with; those that cannot be sent are named in the
    /// note, since the token goes all the same. The other sources are not touched.
    ///
    /// The error is a message for the user, and then nothing has changed.
    /// `Ok` may carry a note about something that did not go cleanly, and
    /// says whether it was the active source.
    pub async fn disconnect_source<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind) -> Result<(Option<String>, bool), String> {
        let _accounts = self.accounts.lock().await;
        let source = self.sources.get(kind);
        if self.active_kind() != kind {
            let secret = self.store(kind).load(kind.credential_target(self.mock)).unwrap_or_else(|error| {
                eprintln!("credentials: {error}");
                None
            });
            let ended = source.forget_account(secret.as_deref()).await?;
            self.store(kind).delete(kind.credential_target(self.mock)).map_err(|error| sentence(&error))?;
            self.lock().connected.remove(&kind);
            // What waited for it in its own file goes with the account.
            let waiting = queue::load(&self.queue_path(kind)).0.len();
            let dropped = self.forget_queue(kind, waiting);
            return Ok((joined(joined(dropped, ended), self.forget_cache(kind)), false));
        }

        let unsent = self.send_waiting_closes().await;
        // The ticked tasks are sent first, while there is still a secret to send them with.
        let secret = self.lock().token.clone();
        let ended = source.forget_account(secret.as_deref()).await?;
        self.store(kind).delete(kind.credential_target(self.mock)).map_err(|error| sentence(&error))?;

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
            inner.filter = None;
            inner.filter_fetched = None;
            inner.filter_forced = false;
            inner.failures = 0;
            inner.closing.clear();
            inner.forget_flights();
            inner.done = Done::for_source(kind);
            inner.connected.remove(&kind);
            // The changes waiting for it go with the account.
            let waiting = std::mem::take(&mut inner.queue).len();
            inner.queue_blocked = false;
            (task_data(&inner), waiting)
        };
        // An answer that was already being folded in may still be writing the
        // cache; let it finish, so that the file is not written after it is deleted.
        let _ = tokio::time::timeout(self.timings.settle_wait, self.sync_gate.lock()).await;
        let unsent = (unsent > 0).then(|| not_sent_before_disconnect(unsent, kind));
        let dropped = self.forget_queue(kind, waiting);
        let note = joined(joined(joined(unsent, dropped), ended), self.forget_cache(kind));

        emit(app, FILTER_EVENT, Option::<FilterResult>::None);
        emit(app, DATA_EVENT, data);
        emit(app, DONE_EVENT, self.done_today());
        self.emit_status(app);
        Ok((note, true))
    }

    /// The databases shared with the Notion integration, for the settings page.
    pub async fn notion_databases(&self) -> Result<Vec<NotionDatabase>, String> {
        let notion = self.sources.notion().ok_or(NOT_AVAILABLE)?;
        let secret = self.secret_of(SourceKind::Notion)?;
        notion.databases(&secret).await.map_err(|error| sentence(&error.describe(SourceKind::Notion)))
    }

    /// A Notion data source's properties and a suggested mapping.
    pub async fn notion_schema(&self, data_source_id: &str) -> Result<NotionSchema, String> {
        let notion = self.sources.notion().ok_or(NOT_AVAILABLE)?;
        let secret = self.secret_of(SourceKind::Notion)?;
        notion.schema(&secret, data_source_id).await.map_err(|error| sentence(&error.describe(SourceKind::Notion)))
    }

    /// Puts a Notion mapping in use, once the database as it is now has been
    /// found to fit it. Another database's tasks are not this one's, so its
    /// copy goes, once the tasks ticked in it have been sent: when they cannot
    /// be, nothing changes and the error says so. With Notion active, a read
    /// follows at once.
    pub async fn set_notion_mapping<R: Runtime>(&self, app: &AppHandle<R>, mapping: NotionMapping) -> Result<(), String> {
        let notion = self.sources.notion().ok_or(NOT_AVAILABLE)?;
        let secret = self.secret_of(SourceKind::Notion)?;
        notion.check_mapping(&secret, &mapping).await.map_err(|error| sentence(&error.describe(SourceKind::Notion)))?;
        let _accounts = self.accounts.lock().await;
        let moved = notion.mapping().is_some_and(|old| old.data_source_id != mapping.data_source_id);
        let active = self.active_kind() == SourceKind::Notion;
        if moved && active {
            // What waits is about the pages of the database in use: sent first, or the change waits.
            self.empty_queue(app, SourceKind::Notion).await?;
            let unsent = self.send_waiting_closes().await;
            if unsent > 0 {
                return Err(not_sent_yet(unsent, SourceKind::Notion));
            }
        }
        notion.set_mapping(Some(mapping));
        if moved {
            if active {
                let _gate = tokio::time::timeout(self.timings.settle_wait, self.sync_gate.lock()).await;
                let data = {
                    let mut inner = self.lock();
                    let token = inner.token.take();
                    // The queue is empty by now (`empty_queue`).
                    let queue = std::mem::take(&mut inner.queue);
                    inner.install(SourceKind::Notion, token, Snapshot::default(), queue);
                    task_data(&inner)
                };
                emit(app, FILTER_EVENT, Option::<FilterResult>::None);
                emit(app, DATA_EVENT, data);
                emit(app, DONE_EVENT, self.done_today());
            }
            if let Some(note) = self.forget_cache(SourceKind::Notion) {
                eprintln!("{note}");
            }
        }
        if active {
            self.lock().setup = None;
            self.emit_status(app);
            self.want_done(app);
            self.refresh();
        }
        Ok(())
    }

    /// A source's secret: the one in use for the active source, else the saved one.
    fn secret_of(&self, kind: SourceKind) -> Result<String, String> {
        let in_use = {
            let inner = self.lock();
            (inner.source == kind).then(|| inner.token.clone())
        };
        let secret = match in_use {
            Some(token) => token,
            None => self.store(kind).load(kind.credential_target(self.mock)).map_err(|error| sentence(&error))?,
        };
        secret.ok_or_else(|| format!("Connect {} first.", kind.name()))
    }

    /// Writes the cache one last time before the app exits.
    pub fn flush(&self) {
        let (kind, snapshot) = {
            let inner = self.lock();
            if !inner.snapshot.is_loaded() {
                return;
            }
            (inner.source, inner.snapshot.clone())
        };
        self.save_cache(kind, &snapshot);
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
            // Another account or source was put in use while this request was in flight.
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
        let (data, filter, to_save, run_filter, read_done) = {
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
            (changed.then(|| task_data(&inner)), touched.filter.then(|| inner.filter.clone()), to_save, run_filter, read_done)
        };

        if let Some(snapshot) = to_save {
            self.save_cache(session.kind, &snapshot);
        }
        // The filter result goes first: a task taken out of both lists must not
        // show for a moment from the filter's copy of it.
        if let Some(filter) = filter {
            emit(app, FILTER_EVENT, filter);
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
        let (delay, filter_notice) = {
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
                    query: query.clone(),
                    tasks: None,
                    error: Some(format!("{name} could not be reached, so this filter has not been run yet.")),
                }),
                _ => None,
            };
            if filter_notice.is_some() {
                inner.filter = filter_notice.clone();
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
            (delay, filter_notice)
        };
        if let Some(notice) = filter_notice {
            emit(app, FILTER_EVENT, Some(notice));
        }
        self.emit_status(app);
        delay
    }

    /// Runs the active filter and publishes the result if that filter is still the active one.
    async fn fetch_filter<R: Runtime>(&self, app: &AppHandle<R>) {
        let (session, query) = {
            let inner = self.lock();
            match (inner.session(), &inner.filter_query) {
                (Some(session), Some(query)) => (session, query.clone()),
                _ => return,
            }
        };
        let source = self.sources.get(session.kind);
        let result = match source.filter(&session.token, &query).await {
            Ok(tasks) => FilterResult { query: query.clone(), tasks: Some(tasks), error: None },
            Err(ApiError::Rejected { message, .. }) => {
                FilterResult { query: query.clone(), tasks: None, error: Some(sentence(&message)) }
            }
            Err(error) => {
                // Connection trouble: keep showing an earlier result for this query if there is one.
                let mut inner = self.lock();
                let has_earlier = inner.filter.as_ref().is_some_and(|earlier| earlier.query == query && earlier.tasks.is_some());
                if has_earlier || inner.filter_query.as_deref() != Some(query.as_str()) || !inner.holds(&session) {
                    return;
                }
                let result = FilterResult { query, tasks: None, error: Some(sentence(&error.describe(session.kind))) };
                inner.filter = Some(result.clone());
                drop(inner);
                emit(app, FILTER_EVENT, Some(result));
                return;
            }
        };

        let publish = {
            let mut inner = self.lock();
            // Another filter is showing by now, or the account was disconnected meanwhile.
            if inner.filter_query.as_deref() != Some(query.as_str()) || !inner.holds(&session) {
                return;
            }
            inner.filter_fetched = Some(Instant::now());
            let changed = inner.filter.as_ref() != Some(&result);
            inner.filter = Some(result.clone());
            changed
        };
        if publish {
            emit(app, FILTER_EVENT, Some(result));
        }
    }

    fn cache_path(&self, kind: SourceKind) -> PathBuf {
        self.cache_dir.join(kind.cache_file())
    }

    fn queue_path(&self, kind: SourceKind) -> PathBuf {
        self.cache_dir.join(kind.queue_file())
    }

    /// Deletes a source's queue file, and those kept aside as unreadable, for
    /// a disconnect: `waiting` changes were in it. A note for the user when
    /// there were any.
    fn forget_queue(&self, kind: SourceKind, waiting: usize) -> Option<String> {
        let mut stuck = self.queue_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        stuck.remove(&kind);
        let path = self.queue_path(kind);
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

    fn save_cache(&self, kind: SourceKind, snapshot: &Snapshot) {
        let path = self.cache_path(kind);
        if let Err(error) = store::save(&path, snapshot) {
            eprintln!("cache: could not save {}: {error}", path.display());
        }
    }

    /// Writes what a check of a new secret brought, or, when it brought
    /// nothing, removes what an earlier account left.
    fn keep_cache(&self, kind: SourceKind, snapshot: &Snapshot) {
        if snapshot.is_loaded() {
            self.save_cache(kind, snapshot);
        } else if let Some(note) = self.forget_cache(kind) {
            eprintln!("{note}");
        }
    }

    /// Deletes a source's cache. A note for the user when that failed.
    fn forget_cache(&self, kind: SourceKind) -> Option<String> {
        let path = self.cache_path(kind);
        store::forget(&path).err().map(|error| {
            eprintln!("cache: could not delete {}: {error}", path.display());
            format!("Disconnected, but the copy of your tasks kept on this PC could not be deleted ({error}): {}", path.display())
        })
    }

    fn emit_status<R: Runtime>(&self, app: &AppHandle<R>) {
        let status = status_of(&self.lock());
        emit(app, STATUS_EVENT, status);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Starts the background loop: sync, wait for the timer or a refresh request, repeat.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let engine = app.state::<SyncEngine>();
        let mut last_cycle: Option<Instant> = None;
        loop {
            if let Some(since) = last_cycle.map(|at| at.elapsed()) {
                if since < MIN_GAP {
                    tokio::time::sleep(MIN_GAP - since).await;
                }
            }
            let delay = engine.cycle(&app).await;
            last_cycle = Some(Instant::now());
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = engine.wake.notified() => {}
            }
        }
    });
}

/// The tasks for the page: the snapshot as it is while nothing waits, else
/// with the queue laid over it.
/// The tasks as the page sees them. Always made under the engine's lock, so
/// that `seq` follows the order of the engine's own changes.
fn task_data(inner: &Inner) -> TaskData {
    let seq = DATA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if inner.queue.is_empty() {
        return TaskData { snapshot: inner.snapshot.view(), closing: inner.closing.view(), pending: Vec::new(), seq };
    }
    let shown = queue::overlay(&inner.snapshot.tasks, &inner.snapshot.projects, &inner.queue);
    let mut closing = inner.closing.view();
    for id in shown.closing {
        if !closing.iter().any(|each| each.id == id) {
            closing.push(ClosingTask { id, undoable: false });
        }
    }
    TaskData { snapshot: inner.snapshot.view_over(&shown.tasks), closing, pending: shown.marks, seq }
}

fn status_of(inner: &Inner) -> SyncStatus {
    SyncStatus {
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
    if let Err(error) = app.emit(event, payload) {
        eprintln!("could not send {event} to the widget: {error}");
    }
}

/// "1 ticked task", "2 ticked tasks".
fn ticked_tasks(count: usize) -> String {
    match count {
        1 => "1 ticked task".to_string(),
        _ => format!("{count} ticked tasks"),
    }
}

/// Why the source in use was not left: what was ticked in it would be lost.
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
