//! A source that lives in memory, for the core's tests: it keeps its open
//! and completed tasks, writes down every request, and can be told to fail,
//! to refuse a change, or to carry a request out and lose its answer.
//!
//! The one made by `new` keeps adds from being made twice by their key, as
//! Todoist does with `X-Request-Id`, and so finds nothing to adopt; the one
//! made by `plain` takes no key, as Notion and Google Tasks, and looks among
//! its tasks, open and completed, for one with the name made since then.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::Notify;

use super::model::{ApiError, CompletedTask, Refusals, SyncDelta, Task, FULL_SYNC_TOKEN};
use super::{Capabilities, Change, ChangeKind, Descriptions, Fut, NewTask, Source, SourceKind};

/// The kinds of request, for telling the fake which one to fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Check,
    Sync,
    Apply,
    Send,
    Add,
    Filter,
    Completed,
    Description,
    FindAdded,
}

/// One request as the fake received it.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Check,
    Sync { cursor: String },
    Apply { cursor: String, changes: Vec<Change> },
    Send { changes: Vec<Change> },
    /// The task, and the key it was sent with.
    Add(NewTask, String),
    /// The task looked for, from when.
    FindAdded(NewTask, u64),
    Filter(String),
    Completed,
    Description(String),
}

pub struct FakeSource {
    kind: SourceKind,
    secret: String,
    capabilities: Capabilities,
    /// An add with a key already seen is not made again (Todoist's `X-Request-Id`).
    honours_keys: bool,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    open: BTreeMap<String, Task>,
    completed: Vec<CompletedTask>,
    /// Counts every change, for the cursors.
    version: u64,
    /// Each task that changed, at which version, as it is now (a closed one is checked).
    changed: BTreeMap<String, (u64, Task)>,
    calls: Vec<Call>,
    failures: VecDeque<(Op, ApiError)>,
    /// The next request of each of these kinds is carried out, and then its
    /// answer is lost on the way back (an error instead).
    lost: VecDeque<Op>,
    /// The task each add key made, for `honours_keys`.
    keys: HashMap<String, Task>,
    /// When each task was made (Unix ms), by `add` or `put`, for `find_added`.
    added_at: HashMap<String, u64>,
    /// The next request of each of these kinds waits, once it is received,
    /// until the test lets it go on.
    holds: Vec<(Op, Arc<Notify>)>,
    /// Requests waiting at a hold just now.
    holding: usize,
    /// Called as `send` begins, before anything is carried out.
    on_send: Option<Box<dyn Fn() + Send>>,
    /// Changes to these tasks are refused, with this reason.
    refused: HashMap<String, String>,
    /// Changes to these tasks are refused before they are sent, with this reason.
    refused_here: HashMap<String, String>,
    /// `apply` answers with the changed tasks only and reads nothing back, as Notion does.
    writes_only: bool,
    added: u32,
    /// Why switching to this source is refused, as Google Tasks' is without Tasks allowed.
    refuses_switch: Option<String>,
    /// The secrets `forget_account` was given, in order.
    forgotten: Vec<Option<String>>,
    /// What `forget_account` answers.
    forget_note: Option<Result<Option<String>, String>>,
}

/// The secret the stand-in for Microsoft To Do accepts, where the tests put one in its place.
pub const MICROSOFT_SECRET: &str = "microsoft-test-secret";

/// A task as the services describe one.
pub fn task(id: &str, content: &str) -> Task {
    serde_json::from_value(serde_json::json!({ "id": id, "content": content, "project_id": "home" })).unwrap()
}

impl FakeSource {
    /// A source of this kind that accepts `secret`, and can do everything Todoist can.
    pub fn new(kind: SourceKind, secret: &str) -> FakeSource {
        FakeSource { kind, secret: secret.to_string(), capabilities: super::todoist::capabilities(), honours_keys: true, state: Mutex::default() }
    }

    /// The same, with what Notion can do: no reading of the add text, descriptions on demand.
    pub fn plain(kind: SourceKind, secret: &str) -> FakeSource {
        let capabilities = Capabilities {
            natural_language_add: false,
            repeating: false,
            subtasks: false,
            filters: false,
            descriptions: Descriptions::OnDemand,
            ..super::todoist::capabilities()
        };
        FakeSource { capabilities, honours_keys: false, ..FakeSource::new(kind, secret) }
    }

    fn held(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Puts an open task on the service, as if made elsewhere.
    pub fn put(&self, task: Task) {
        let mut state = self.held();
        state.version += 1;
        let version = state.version;
        state.changed.insert(task.id.clone(), (version, task.clone()));
        state.added_at.entry(task.id.clone()).or_insert_with(now_ms);
        state.open.insert(task.id.clone(), task);
    }

    /// The next request of this kind waits, once received, until the
    /// `Notify` returned is told to go on (`notify_one`): a request on its
    /// way while the test does something else. An `Apply` waits before it is
    /// carried out; a `Filter` with its answer (or its failure) worked out,
    /// so that it brings what held when it was asked. No other kind waits.
    pub fn hold(&self, op: Op) -> Arc<Notify> {
        let go_on = Arc::new(Notify::new());
        self.held().holds.push((op, go_on.clone()));
        go_on
    }

    /// How many requests are waiting at a hold just now.
    pub fn holding(&self) -> usize {
        self.held().holding
    }

    /// The failures still due are not.
    pub fn forget_failures(&self) {
        self.held().failures.clear();
    }

    /// Waits here if a hold is due for this kind of request.
    async fn wait_if_held(&self, op: Op) {
        let go_on = {
            let mut state = self.held();
            let Some(index) = state.holds.iter().position(|(due, _)| *due == op) else {
                return;
            };
            state.holding += 1;
            state.holds.remove(index).1
        };
        go_on.notified().await;
        self.held().holding -= 1;
    }

    /// A task completed elsewhere at `at` (Unix ms).
    pub fn complete_elsewhere(&self, id: &str, at: u64) {
        close(&mut self.held(), id, at);
    }

    /// The next request of this kind fails with `error`.
    pub fn fail(&self, op: Op, error: ApiError) {
        self.held().failures.push_back((op, error));
    }

    /// The next request of this kind is carried out, and its answer lost: it
    /// fails with a network error, as a timeout after the service acted would.
    pub fn lose(&self, op: Op) {
        self.held().lost.push_back(op);
    }

    /// From now on `probe` is called as each `send` begins: what was on disk
    /// before the request went out.
    pub fn on_send(&self, probe: impl Fn() + Send + 'static) {
        self.held().on_send = Some(Box::new(probe));
    }

    /// The keys the adds were sent with, in order.
    pub fn add_keys(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Add(_, key) => Some(key),
                _ => None,
            })
            .collect()
    }

    /// The tasks it holds open, by name, sorted: what the service shows.
    pub fn open_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.held().open.values().map(|task| task.content.clone()).collect();
        names.sort();
        names
    }

    /// Every change to this task is refused.
    pub fn refuse(&self, task_id: &str, reason: &str) {
        self.held().refused.insert(task_id.to_string(), reason.to_string());
    }

    /// Every change to this task is refused by the source itself, before it is sent.
    pub fn refuse_here(&self, task_id: &str, reason: &str) {
        self.held().refused_here.insert(task_id.to_string(), reason.to_string());
    }

    /// From now on `apply` reads nothing back, as Notion's does: its answer
    /// holds the changed tasks only and does not count as a sync.
    pub fn answer_writes_only(&self) {
        self.held().writes_only = true;
    }

    pub fn calls(&self) -> Vec<Call> {
        self.held().calls.clone()
    }

    /// From now on switching to this source is refused, for `reason`.
    pub fn refuse_switch(&self, reason: &str) {
        self.held().refuses_switch = Some(reason.to_string());
    }

    /// What `forget_account` answers from now on: a note, or an error that stops the disconnect.
    pub fn answer_forget(&self, answer: Result<Option<String>, String>) {
        self.held().forget_note = Some(answer);
    }

    /// The secrets the engine handed `forget_account`, in order.
    pub fn forgotten(&self) -> Vec<Option<String>> {
        self.held().forgotten.clone()
    }

    /// When a task was completed (Unix ms), as the service lists it.
    pub fn completed_at(&self, id: &str) -> Option<u64> {
        self.held().completed.iter().rev().find(|each| each.task.id == id).and_then(|each| each.completed_at)
    }

    /// The changes of every request that made changes, in order.
    pub fn sent_changes(&self) -> Vec<Vec<Change>> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Apply { changes, .. } | Call::Send { changes } => Some(changes),
                _ => None,
            })
            .collect()
    }

    pub fn open_task(&self, id: &str) -> Option<Task> {
        self.held().open.get(id).cloned()
    }

    /// Records a request; an error when the secret is not the one accepted, or a failure is due.
    fn begin(&self, call: Call, op: Op, secret: &str) -> Result<MutexGuard<'_, State>, ApiError> {
        let mut state = self.held();
        state.calls.push(call);
        if let Some(index) = state.failures.iter().position(|(due, _)| *due == op) {
            let (_, error) = state.failures.remove(index).expect("it is there");
            return Err(error);
        }
        if secret != self.secret {
            return Err(ApiError::Unauthorized);
        }
        Ok(state)
    }

    /// After a request was carried out: an error instead of the answer when it is to be lost.
    fn answer<T>(state: &mut State, op: Op, answer: T) -> Result<T, ApiError> {
        match state.lost.iter().position(|due| *due == op) {
            Some(index) => {
                state.lost.remove(index);
                Err(ApiError::Network("the answer was lost".to_string()))
            }
            None => Ok(answer),
        }
    }
}

fn bump(state: &mut State, task: Task) {
    state.version += 1;
    let version = state.version;
    state.changed.insert(task.id.clone(), (version, task));
}

fn close(state: &mut State, id: &str, at: u64) {
    if let Some(mut task) = state.open.remove(id) {
        task.checked = true;
        state.completed.push(CompletedTask { task: task.clone(), completed_at: Some(at) });
        bump(state, task);
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

/// Everything, or what changed since the cursor (`v<version>`).
fn delta(state: &State, cursor: &str) -> SyncDelta {
    let next = format!("v{}", state.version);
    if cursor == FULL_SYNC_TOKEN {
        return SyncDelta { sync_token: next, full_sync: true, tasks: state.open.values().cloned().collect(), ..SyncDelta::default() };
    }
    let since: u64 = cursor.trim_start_matches('v').parse().unwrap_or(0);
    let tasks = state.changed.values().filter(|(at, _)| *at > since).map(|(_, task)| task.clone()).collect();
    SyncDelta { sync_token: next, full_sync: false, tasks, ..SyncDelta::default() }
}

fn task_of(change: &Change) -> &str {
    match &change.kind {
        ChangeKind::Close { task_id }
        | ChangeKind::Update { task_id, .. }
        | ChangeKind::Move { task_id, .. }
        | ChangeKind::Uncomplete { task_id }
        | ChangeKind::UncompleteOccurrence { task_id, .. } => task_id,
    }
}

/// The changed tasks as they are now, and nothing else: what Notion answers to changes.
fn answers(state: &State, cursor: &str, changes: &[Change], refused: &Refusals) -> SyncDelta {
    let mut tasks: Vec<Task> = Vec::new();
    for change in changes.iter().filter(|change| !refused.contains_key(change.id())) {
        if let Some((_, task)) = state.changed.get(task_of(change)) {
            tasks.push(task.clone());
        }
    }
    SyncDelta { sync_token: cursor.to_string(), full_sync: false, tasks, writes_only: true, ..SyncDelta::default() }
}

/// Carries out the changes that are not refused; returns the refusals.
fn carry_out(state: &mut State, changes: &[Change]) -> Refusals {
    let mut refused = Refusals::new();
    for change in changes {
        let task_id = task_of(change).to_string();
        if let Some(reason) = state.refused_here.get(&task_id) {
            refused.insert_here(change.id.clone(), reason.clone());
            continue;
        }
        if let Some(reason) = state.refused.get(&task_id) {
            refused.insert(change.id.clone(), reason.clone());
            continue;
        }
        match &change.kind {
            ChangeKind::Close { .. } => close(state, &task_id, now_ms()),
            ChangeKind::Update { content, description, priority, due, .. } => {
                let Some(mut task) = state.open.get(&task_id).cloned() else {
                    refused.insert(change.id.clone(), "Item not found".to_string());
                    continue;
                };
                if let Some(content) = content {
                    task.content = content.clone();
                }
                if let Some(description) = description {
                    task.description = description.clone();
                }
                if let Some(priority) = priority {
                    task.priority = *priority;
                }
                if let Some(due) = due {
                    task.due = due.as_ref().map(|due| due.preview());
                }
                state.open.insert(task_id.clone(), task.clone());
                bump(state, task);
            }
            ChangeKind::Move { project_id, .. } => {
                if let Some(mut task) = state.open.get(&task_id).cloned() {
                    task.project_id = Some(project_id.clone());
                    state.open.insert(task_id.clone(), task.clone());
                    bump(state, task);
                }
            }
            ChangeKind::Uncomplete { .. } | ChangeKind::UncompleteOccurrence { .. } => {
                let Some(index) = state.completed.iter().rposition(|each| each.task.id == task_id) else {
                    refused.insert(change.id.clone(), "Item not found".to_string());
                    continue;
                };
                let mut task = state.completed.remove(index).task;
                task.checked = false;
                if let ChangeKind::UncompleteOccurrence { due, .. } = &change.kind {
                    task.due = Some(due.preview());
                }
                state.open.insert(task_id.clone(), task.clone());
                bump(state, task);
            }
        }
    }
    refused
}

impl Source for FakeSource {
    fn kind(&self) -> SourceKind {
        self.kind
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities.clone()
    }

    fn refuses_switch(&self) -> Option<String> {
        self.held().refuses_switch.clone()
    }

    fn forget_account<'a>(&'a self, secret: Option<&'a str>) -> Fut<'a, Result<Option<String>, String>> {
        Box::pin(async move {
            let mut state = self.held();
            state.forgotten.push(secret.map(str::to_string));
            state.forget_note.clone().unwrap_or(Ok(None))
        })
    }

    fn check<'a>(&'a self, secret: &'a str) -> Fut<'a, Result<Option<SyncDelta>, ApiError>> {
        Box::pin(async move {
            let state = self.begin(Call::Check, Op::Check, secret)?;
            // A source that reads everything to check, as Todoist does, hands it over.
            Ok(self.capabilities.natural_language_add.then(|| delta(&state, FULL_SYNC_TOKEN)))
        })
    }

    fn sync<'a>(&'a self, secret: &'a str, cursor: &'a str) -> Fut<'a, Result<SyncDelta, ApiError>> {
        Box::pin(async move {
            let state = self.begin(Call::Sync { cursor: cursor.to_string() }, Op::Sync, secret)?;
            Ok(delta(&state, cursor))
        })
    }

    fn apply<'a>(&'a self, secret: &'a str, cursor: &'a str, changes: &'a [Change]) -> Fut<'a, Result<(SyncDelta, Refusals), ApiError>> {
        Box::pin(async move {
            let call = Call::Apply { cursor: cursor.to_string(), changes: changes.to_vec() };
            self.wait_if_held(Op::Apply).await;
            let mut state = self.begin(call, Op::Apply, secret)?;
            let refused = carry_out(&mut state, changes);
            let answer = if state.writes_only { answers(&state, cursor, changes, &refused) } else { delta(&state, cursor) };
            Self::answer(&mut state, Op::Apply, (answer, refused))
        })
    }

    fn send<'a>(&'a self, secret: &'a str, changes: &'a [Change]) -> Fut<'a, Result<Refusals, ApiError>> {
        Box::pin(async move {
            if let Some(probe) = &self.held().on_send {
                probe();
            }
            let mut state = self.begin(Call::Send { changes: changes.to_vec() }, Op::Send, secret)?;
            let refused = carry_out(&mut state, changes);
            Self::answer(&mut state, Op::Send, refused)
        })
    }

    fn add<'a>(&'a self, secret: &'a str, new: NewTask, key: &'a str) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async move {
            let mut state = self.begin(Call::Add(new.clone(), key.to_string()), Op::Add, secret)?;
            if let Some(made) = state.keys.get(key).cloned().filter(|_| self.honours_keys) {
                return Self::answer(&mut state, Op::Add, Some(made));
            }
            state.added += 1;
            let mut added = task(&format!("added{}", state.added), &new.text);
            added.due = new.due.as_ref().map(|due| due.preview());
            added.project_id = new.project_id.clone().or(added.project_id);
            state.open.insert(added.id.clone(), added.clone());
            state.keys.insert(key.to_string(), added.clone());
            state.added_at.insert(added.id.clone(), now_ms());
            bump(&mut state, added.clone());
            Self::answer(&mut state, Op::Add, Some(added))
        })
    }

    /// A source that keeps adds from being made twice by their key has
    /// nothing to look for; the other looks among its tasks made since
    /// `since_ms`, open and completed (as Google Tasks lists completed ones
    /// too), for the newest with the same name that is not known.
    fn find_added<'a>(&'a self, secret: &'a str, task: &'a NewTask, since_ms: u64, known: &'a HashSet<String>) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async move {
            let state = self.begin(Call::FindAdded(task.clone(), since_ms), Op::FindAdded, secret)?;
            if self.honours_keys {
                return Ok(None);
            }
            let completed = state.completed.iter().map(|each| &each.task);
            let found = state
                .open
                .values()
                .chain(completed)
                .filter(|each| each.content == task.text.trim() && !known.contains(&each.id))
                .filter_map(|each| state.added_at.get(&each.id).filter(|at| **at >= since_ms).map(|at| (*at, each)))
                .max_by_key(|(at, each)| (*at, each.id.clone()))
                .map(|(_, each)| each.clone());
            Ok(found)
        })
    }

    fn filter<'a>(&'a self, secret: &'a str, query: &'a str) -> Fut<'a, Result<Vec<Task>, ApiError>> {
        Box::pin(async move {
            let answer = self
                .begin(Call::Filter(query.to_string()), Op::Filter, secret)
                .map(|state| state.open.values().filter(|task| task.content.contains(query)).cloned().collect());
            // On its way back.
            self.wait_if_held(Op::Filter).await;
            answer
        })
    }

    fn completed_between<'a>(&'a self, secret: &'a str, since_ms: u64, until_ms: u64) -> Fut<'a, Result<Vec<CompletedTask>, ApiError>> {
        Box::pin(async move {
            let state = self.begin(Call::Completed, Op::Completed, secret)?;
            let within = |each: &&CompletedTask| each.completed_at.is_some_and(|at| at >= since_ms && at < until_ms);
            Ok(state.completed.iter().filter(within).cloned().collect())
        })
    }

    fn description<'a>(&'a self, secret: &'a str, task_id: &'a str) -> Fut<'a, Result<Option<String>, ApiError>> {
        Box::pin(async move {
            let _state = self.begin(Call::Description(task_id.to_string()), Op::Description, secret)?;
            Ok(Some(format!("About [{task_id}](https://example.com/{task_id})")))
        })
    }

    fn app_scheme(&self) -> Option<&'static str> {
        None
    }

    fn task_link(&self, task_id: &str, _app_installed: bool) -> Result<String, String> {
        Ok(format!("https://example.com/task/{task_id}"))
    }
}
