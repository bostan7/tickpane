//! A source that lives in memory, for the core's tests: it keeps its open
//! and completed tasks, writes down every request, and can be told to fail
//! or to refuse a change.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard};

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
}

/// One request as the fake received it.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Check,
    Sync { cursor: String },
    Apply { cursor: String, changes: Vec<Change> },
    Send { changes: Vec<Change> },
    Add(NewTask),
    Filter(String),
    Completed,
    Description(String),
}

pub struct FakeSource {
    kind: SourceKind,
    secret: String,
    capabilities: Capabilities,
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

/// A task as the services describe one.
pub fn task(id: &str, content: &str) -> Task {
    serde_json::from_value(serde_json::json!({ "id": id, "content": content, "project_id": "home" })).unwrap()
}

impl FakeSource {
    /// A source of this kind that accepts `secret`, and can do everything Todoist can.
    pub fn new(kind: SourceKind, secret: &str) -> FakeSource {
        FakeSource { kind, secret: secret.to_string(), capabilities: super::todoist::capabilities(), state: Mutex::default() }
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
        FakeSource { capabilities, ..FakeSource::new(kind, secret) }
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
        state.open.insert(task.id.clone(), task);
    }

    /// A task completed elsewhere at `at` (Unix ms).
    pub fn complete_elsewhere(&self, id: &str, at: u64) {
        close(&mut self.held(), id, at);
    }

    /// The next request of this kind fails with `error`.
    pub fn fail(&self, op: Op, error: ApiError) {
        self.held().failures.push_back((op, error));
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
            let mut state = self.begin(call, Op::Apply, secret)?;
            let refused = carry_out(&mut state, changes);
            if state.writes_only {
                return Ok((answers(&state, cursor, changes, &refused), refused));
            }
            Ok((delta(&state, cursor), refused))
        })
    }

    fn send<'a>(&'a self, secret: &'a str, changes: &'a [Change]) -> Fut<'a, Result<Refusals, ApiError>> {
        Box::pin(async move {
            let mut state = self.begin(Call::Send { changes: changes.to_vec() }, Op::Send, secret)?;
            Ok(carry_out(&mut state, changes))
        })
    }

    fn add<'a>(&'a self, secret: &'a str, new: NewTask) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async move {
            let mut state = self.begin(Call::Add(new.clone()), Op::Add, secret)?;
            state.added += 1;
            let mut added = task(&format!("added{}", state.added), &new.text);
            added.due = new.due.as_ref().map(|due| due.preview());
            added.project_id = new.project_id.clone().or(added.project_id);
            state.open.insert(added.id.clone(), added.clone());
            bump(&mut state, added.clone());
            Ok(Some(added))
        })
    }

    fn filter<'a>(&'a self, secret: &'a str, query: &'a str) -> Fut<'a, Result<Vec<Task>, ApiError>> {
        Box::pin(async move {
            let state = self.begin(Call::Filter(query.to_string()), Op::Filter, secret)?;
            Ok(state.open.values().filter(|task| task.content.contains(query)).cloned().collect())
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
