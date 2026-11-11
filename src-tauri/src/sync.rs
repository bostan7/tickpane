//! Keeps the snapshot in step with Todoist: one incremental sync on a timer,
//! one more whenever the user asks, and back-off while Todoist is unreachable.
//! What the user changes from the widget is in `actions`.

mod actions;
mod done;

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;

pub use self::actions::{TaskEdit, Unchanged};
use self::actions::{ClosingTask, Closings};
pub use self::done::DoneToday;
use self::done::{Done, DONE_EVENT};
use crate::credentials;
use crate::store::{self, DataView, Snapshot};
use crate::todoist::{self, ApiError, Client, SyncDelta, Task, FULL_SYNC_TOKEN};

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
/// With no usable token there is nothing to do until `connect` wakes the loop.
const WAIT_FOR_TOKEN: Duration = Duration::from_secs(60 * 60);
/// How long disconnecting waits for a request that is being answered just then.
const DISCONNECT_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Auth {
    /// No token saved yet.
    Missing,
    Ok,
    /// Todoist rejected the saved token.
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Idle,
    Syncing,
    /// The last sync could not reach Todoist.
    Offline,
    /// Todoist answered, but with a failure.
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
}

/// What the filter endpoint said about one query.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResult {
    pub query: String,
    /// `None` when the filter could not be run; see `error`.
    pub tasks: Option<Vec<Task>>,
    pub error: Option<String>,
}

/// What the page shows: the snapshot, and what the user has just done to it.
#[derive(Clone, Serialize)]
pub struct TaskData {
    #[serde(flatten)]
    pub snapshot: DataView,
    /// Tasks the user ticked off that Todoist has not confirmed as done yet.
    /// They are still in the snapshot; the page leaves them out.
    pub closing: Vec<ClosingTask>,
}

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
    /// Ticked in the widget a moment ago; Todoist may not know yet, and Undo can bring it back.
    Closing,
    /// Completed, deleted or moved to another time, or not known at all.
    Gone,
}

pub struct SyncEngine {
    inner: Mutex<Inner>,
    wake: Notify,
    client: Client,
    cache_path: PathBuf,
    /// Held for the length of each request to the sync endpoint, so that sync
    /// tokens are used in the order Todoist hands them out.
    sync_gate: tokio::sync::Mutex<()>,
}

/// What a step taken together with a sync response changed.
#[derive(Default)]
struct Touched {
    /// Something the page shows, besides what the response itself changed.
    data: bool,
    /// The filter result on hand.
    filter: bool,
    /// The snapshot is known to be behind Todoist; sync again soon.
    stale: bool,
}

struct Inner {
    token: Option<String>,
    auth: Auth,
    phase: Phase,
    error: Option<String>,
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
    /// What was completed today, from Todoist's list and from here.
    done: Done,
}

impl Inner {
    fn new(token: Option<String>, snapshot: Snapshot, filter_query: Option<String>) -> Inner {
        Inner {
            auth: if token.is_some() { Auth::Ok } else { Auth::Missing },
            token,
            phase: Phase::Idle,
            error: None,
            snapshot,
            filter_query,
            filter: None,
            filter_fetched: None,
            filter_forced: false,
            failures: 0,
            cache_saved_ms: now_ms(),
            closing: Closings::default(),
            done: Done::default(),
        }
    }
}

impl SyncEngine {
    pub fn new(cache_path: PathBuf, filter_query: Option<String>) -> Result<SyncEngine, String> {
        let token = credentials::load().unwrap_or_else(|error| {
            eprintln!("credentials: {error}");
            None
        });
        // A cache without a token belongs to no account we can sync as; do not show it.
        let snapshot = if token.is_some() { store::load(&cache_path) } else { Snapshot::default() };
        Ok(SyncEngine {
            inner: Mutex::new(Inner::new(token, snapshot, filter_query)),
            wake: Notify::new(),
            client: Client::new()?,
            cache_path,
            sync_gate: tokio::sync::Mutex::new(()),
        })
    }

    pub fn bundle(&self) -> DataBundle {
        let inner = self.lock();
        DataBundle { status: status_of(&inner), data: task_data(&inner), filter: inner.filter.clone() }
    }

    /// What has become of a task's occurrence at `due` (as `todoist::moment_of`
    /// reads it), by the tasks as they are known now.
    pub fn occurrence(&self, id: &str, due: &str) -> Occurrence {
        let inner = self.lock();
        let same = inner.snapshot.tasks.get(id).and_then(|task| task.due.as_ref()).is_some_and(|known| todoist::moment_of(known) == due);
        match (same, inner.closing.contains(id)) {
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
    pub fn set_filter_query(&self, app: &AppHandle, query: Option<String>) {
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

    /// Checks a token by syncing with it and, if Todoist accepts it, saves it and starts over.
    pub async fn connect(&self, app: &AppHandle, token: String) -> Result<(), String> {
        let token = token.trim().to_string();
        if token.is_empty() {
            return Err("Paste your API token first.".to_string());
        }
        let delta = self.client.sync(&token, FULL_SYNC_TOKEN).await.map_err(|error| match error {
            ApiError::Unauthorized => "Todoist did not accept that token. Check that you copied all of it.".to_string(),
            ApiError::Network(_) => "Could not reach Todoist. Check your connection and try again.".to_string(),
            other => sentence(&other.to_string()),
        })?;
        credentials::save(&token)?;

        let now = now_ms();
        let (snapshot, data) = {
            let mut inner = self.lock();
            inner.token = Some(token);
            inner.snapshot = Snapshot::default();
            inner.snapshot.apply(delta, now);
            inner.auth = Auth::Ok;
            inner.phase = Phase::Idle;
            inner.error = None;
            inner.failures = 0;
            inner.filter = None;
            inner.filter_fetched = None;
            inner.cache_saved_ms = now;
            // Tasks ticked off under the previous account are not this account's to complete.
            inner.closing.clear();
            inner.done = Done::default();
            (inner.snapshot.clone(), task_data(&inner))
        };
        self.save_cache(&snapshot);
        emit(app, DATA_EVENT, data);
        emit(app, FILTER_EVENT, Option::<FilterResult>::None);
        emit(app, DONE_EVENT, self.done_today());
        self.emit_status(app);
        self.want_done(app);
        // The loop may be parked waiting for a token; get it going again.
        self.wake.notify_one();
        Ok(())
    }

    /// Forgets the account. The token leaves Credential Manager, the tasks
    /// leave memory and the cache file, and the page is told, which takes it
    /// back to its connect screen. Tasks ticked in the last few seconds are
    /// sent to Todoist first, while there is still a token to send them with.
    ///
    /// The error is a message for the user, and then nothing has changed.
    /// `Ok` may carry a note about something that did not go cleanly.
    pub async fn disconnect(&self, app: &AppHandle) -> Result<Option<String>, String> {
        self.send_waiting_closes().await;
        credentials::delete().map_err(|error| sentence(&error))?;

        let data = {
            let mut inner = self.lock();
            // From here on an answer still on its way is for an account that
            // is no longer connected, and is dropped when it arrives.
            inner.token = None;
            inner.auth = Auth::Missing;
            inner.phase = Phase::Idle;
            inner.error = None;
            inner.snapshot = Snapshot::default();
            inner.filter = None;
            inner.filter_fetched = None;
            inner.filter_forced = false;
            inner.failures = 0;
            inner.closing.clear();
            inner.done = Done::default();
            task_data(&inner)
        };
        // An answer that was already being folded in may still be writing the
        // cache; let it finish, so that the file is not written after it is deleted.
        let _ = tokio::time::timeout(DISCONNECT_WAIT, self.sync_gate.lock()).await;
        let note = store::forget(&self.cache_path).err().map(|error| {
            eprintln!("cache: could not delete {}: {error}", self.cache_path.display());
            format!(
                "Disconnected, but the copy of your tasks kept on this PC could not be deleted ({error}): {}",
                self.cache_path.display()
            )
        });

        emit(app, FILTER_EVENT, Option::<FilterResult>::None);
        emit(app, DATA_EVENT, data);
        emit(app, DONE_EVENT, self.done_today());
        self.emit_status(app);
        Ok(note)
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
    async fn cycle(&self, app: &AppHandle) -> Duration {
        let gate = self.sync_gate.lock().await;
        let (token, sync_token) = {
            let mut inner = self.lock();
            let Some(token) = inner.token.clone().filter(|_| inner.auth != Auth::Invalid) else {
                return WAIT_FOR_TOKEN;
            };
            inner.phase = Phase::Syncing;
            (token, inner.snapshot.next_sync_token().to_string())
        };
        self.emit_status(app);

        let run_filter = match self.client.sync(&token, &sync_token).await {
            Ok(delta) => self.absorb(app, &token, delta, |_| Touched::default()),
            Err(error) => return self.finish_err(app, &token, &sync_token, error),
        };
        // The filter has its own endpoint and needs no place in the queue.
        drop(gate);
        match run_filter {
            // Another account was connected while this request was in flight.
            None => MIN_GAP,
            Some(run_filter) => {
                if run_filter {
                    self.fetch_filter(app).await;
                }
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
    fn absorb(
        &self,
        app: &AppHandle,
        token: &str,
        delta: SyncDelta,
        also: impl FnOnce(&mut Inner) -> Touched,
    ) -> Option<bool> {
        let now = now_ms();
        let (data, filter, to_save, run_filter, read_done) = {
            let mut inner = self.lock();
            if inner.token.as_deref() != Some(token) {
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
            self.save_cache(&snapshot);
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

    /// Todoist turned the token down outside the regular sync: the page shows
    /// the reconnect screen, and the loop stops until a new token arrives.
    fn token_rejected(&self, app: &AppHandle, token: &str) {
        {
            let mut inner = self.lock();
            if inner.token.as_deref() != Some(token) {
                return;
            }
            inner.auth = Auth::Invalid;
            inner.phase = Phase::Error;
            inner.error = Some(sentence(&ApiError::Unauthorized.to_string()));
        }
        self.emit_status(app);
    }

    fn finish_err(&self, app: &AppHandle, token: &str, sync_token: &str, error: ApiError) -> Duration {
        let (delay, filter_notice) = {
            let mut inner = self.lock();
            if inner.token.as_deref() != Some(token) {
                return MIN_GAP;
            }
            inner.failures += 1;
            inner.error = Some(sentence(&error.to_string()));

            // A filter view with no answer yet would otherwise look like it is still
            // loading. Say why there is nothing; a later successful sync runs it.
            let filter_notice = match (&inner.filter_query, &inner.filter) {
                (Some(query), None) => Some(FilterResult {
                    query: query.clone(),
                    tasks: None,
                    error: Some("Todoist could not be reached, so this filter has not been run yet.".to_string()),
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
                    backoff
                }
                ApiError::RateLimited(wait) => {
                    inner.phase = Phase::Error;
                    Duration::from_secs(wait.unwrap_or(60).clamp(30, 15 * 60))
                }
                ApiError::Rejected { .. } if sync_token != FULL_SYNC_TOKEN => {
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
    async fn fetch_filter(&self, app: &AppHandle) {
        let (token, query) = {
            let inner = self.lock();
            match (&inner.token, &inner.filter_query) {
                (Some(token), Some(query)) => (token.clone(), query.clone()),
                _ => return,
            }
        };
        let result = match self.client.tasks_by_filter(&token, &query).await {
            Ok(tasks) => FilterResult { query: query.clone(), tasks: Some(tasks), error: None },
            Err(ApiError::Rejected { message, .. }) => {
                FilterResult { query: query.clone(), tasks: None, error: Some(sentence(&message)) }
            }
            Err(error) => {
                // Connection trouble: keep showing an earlier result for this query if there is one.
                let mut inner = self.lock();
                let has_earlier = inner.filter.as_ref().is_some_and(|earlier| earlier.query == query && earlier.tasks.is_some());
                if has_earlier || inner.filter_query.as_deref() != Some(query.as_str()) {
                    return;
                }
                let result = FilterResult { query, tasks: None, error: Some(sentence(&error.to_string())) };
                inner.filter = Some(result.clone());
                drop(inner);
                emit(app, FILTER_EVENT, Some(result));
                return;
            }
        };

        let publish = {
            let mut inner = self.lock();
            // Another filter is showing by now, or the account was disconnected meanwhile.
            if inner.filter_query.as_deref() != Some(query.as_str()) || inner.token.as_deref() != Some(token.as_str()) {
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

    fn save_cache(&self, snapshot: &Snapshot) {
        if let Err(error) = store::save(&self.cache_path, snapshot) {
            eprintln!("cache: could not save {}: {error}", self.cache_path.display());
        }
    }

    fn emit_status(&self, app: &AppHandle) {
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

fn task_data(inner: &Inner) -> TaskData {
    TaskData { snapshot: inner.snapshot.view(), closing: inner.closing.view() }
}

fn status_of(inner: &Inner) -> SyncStatus {
    SyncStatus {
        auth: inner.auth,
        phase: inner.phase,
        error: inner.error.clone(),
        synced_at: inner.snapshot.synced_at,
        has_snapshot: inner.snapshot.is_loaded(),
    }
}

fn emit<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    if let Err(error) = app.emit(event, payload) {
        eprintln!("could not send {event} to the widget: {error}");
    }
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
