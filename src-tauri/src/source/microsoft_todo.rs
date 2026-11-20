//! Microsoft To Do as a source: lists are projects, a task's body its
//! description, its steps subtasks, importance "high" the top priority, and
//! due dates are dates only (`microsoft/todo.rs` has the mapping).
//!
//! A full read (the first read after a start, at least every ten minutes,
//! when a list is gone, when a delta round had more than one read can take)
//! reads every list and its open tasks with their steps; the delta rounds of
//! the cursor go on where they were. The reads in between follow each list's
//! Graph delta round: its first round brings every task (over several reads
//! if need be), each later one what changed, deleted tasks as `@removed`. A
//! round tells which steps went only against the steps known, so those are
//! always in memory by then, and kept only when the whole read went
//! through. Every write names its list in
//! the task's id (`<listId>|<taskId>`), so none needs an index. Each change
//! is one request.
//!
//! How nothing is done twice when an answer is lost (the queue sends again):
//! Graph takes no request id. Name, notes, date, importance and status
//! changes are PATCHes that set values, so making one again is harmless. An
//! add whose answer was lost may have made its task: before it is sent
//! again, `find_added` looks among the open tasks of its list for that task
//! (named the same, due the same day if a date was given, made since a
//! little before the first attempt, not known yet, the newest).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use super::model::{format_instant, ApiError, CompletedTask, Refusals, SyncDelta, Task, FULL_SYNC_TOKEN};
use super::{Capabilities, Change, ChangeKind, Descriptions, Fut, NewTask, Source, SourceKind};
use crate::diagnostics;
use crate::microsoft::http::{self, segment, Api, Method, MicrosoftFailure};
use crate::microsoft::todo::{self, Cursor, ListCursor, Target, TodoList, WellKnown};
use crate::microsoft::{Account, GrantedScopes, MicrosoftAuth, MICROSOFT_ACCESS_NOTE};

/// A full read at least this often.
const FULL_EVERY_MS: u64 = 10 * 60 * 1000;
/// The lists: at most this many pages of 100.
const MAX_LIST_PAGES: usize = 10;
/// One list's open tasks in a full read: at most this many pages of 100.
const MAX_PAGES_FULL: usize = 50;
/// A list's first delta round, in one read: at most this many pages of 100; the rest the next time.
const MAX_PAGES_FIRST_ROUND: usize = 50;
/// A later delta round: at most this many pages; more, and the next read is a full one.
const MAX_PAGES_CHANGES: usize = 10;
/// One list's completed tasks: at most this many pages of 100.
const MAX_PAGES_COMPLETED: usize = 5;
/// The completed tasks are asked for from this long before the window: To
/// Do may keep only the day of a completion (`todo::completed_at`).
const COMPLETED_MARGIN_MS: u64 = 38 * 3_600_000;
/// Every delta request asks for pages of 100.
const DELTA_PREFER: [&str; 1] = ["odata.maxpagesize=100"];
const GONE: &str = "This task is no longer in Microsoft To Do.";
const NOT_A_TASK: &str = "That is not a Microsoft To Do task.";
const NOT_A_LIST: &str = "That is not a Microsoft To Do list.";
const STEP_NAME_ONLY: &str = "Steps in Microsoft To Do have only a name.";
const FLAGGED_ADD: &str = "Microsoft To Do fills Flagged email from Outlook; add the task to another list.";
const NO_LIST: &str = "Microsoft To Do has no list to add the task to.";

/// The ways to ask for a list's open tasks, the best first: Graph's
/// documentation does not say which it takes, so a 400 tries the next one.
const OPEN_FORMS: [&str; 3] = [
    "$filter=status%20ne%20'completed'&$expand=checklistItems&$top=100",
    "$filter=status%20ne%20'completed'&$top=100",
    "$top=100",
];

pub struct MicrosoftTodoSource {
    auth: Arc<MicrosoftAuth>,
    memo: Mutex<Memo>,
}

/// What the source remembers between requests.
#[derive(Default)]
struct Memo {
    /// A read has been made since the start.
    started: bool,
    /// The next read is a full one: a later delta round had more than one read can take.
    full_needed: bool,
    /// The lists, in the widget's order, as last read.
    lists: Vec<TodoList>,
    /// The steps known of each task, by the task's id, in their order.
    steps: HashMap<String, Vec<String>>,
    /// Which of `OPEN_FORMS` works, for this run.
    open_form: usize,
    /// A delta round's first request took `$expand=checklistItems` (until a 400 says not).
    delta_without_expand: bool,
    /// The completed tasks are asked for by status only (a 400 refused the date).
    completed_by_status: bool,
    /// Not even the status filter is taken: every task is read and the completed ones kept here.
    completed_unfiltered: bool,
}

/// What became of one change.
enum Made {
    /// Microsoft refused it; the reason is for the user.
    Refused(String),
    /// Not sent at all: To Do cannot hold it. The reason is for the user.
    NotMade(String),
    /// Nothing more can be tried just now.
    Failed(ApiError),
}

impl From<MicrosoftFailure> for Made {
    fn from(failure: MicrosoftFailure) -> Made {
        if failure.status() == Some(404) {
            return Made::Refused(GONE.to_string());
        }
        match failure.into_api(Api::Todo) {
            ApiError::Rejected { message, .. } => Made::Refused(message),
            other => Made::Failed(other),
        }
    }
}

/// A run of pages.
struct Paged {
    items: Vec<Value>,
    /// Pages are left: the link of the next one.
    next: Option<String>,
    /// The round ended: the link of the next round.
    delta: Option<String>,
}

/// Where a run of pages begins.
enum First<'a> {
    /// After the Graph base.
    Path(&'a str),
    /// A link Graph gave.
    Link(&'a str),
}

/// What Microsoft To Do can do.
pub fn capabilities() -> Capabilities {
    Capabilities {
        projects: true,
        labels: false,
        priorities: true,
        times_of_day: false,
        repeating: false,
        subtasks: true,
        descriptions: Descriptions::Inline,
        natural_language_add: false,
        completed_today: true,
        filters: false,
        edit_descriptions: true,
        choose_project_on_add: true,
        move_tasks: false,
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

fn target(change: &ChangeKind) -> &str {
    match change {
        ChangeKind::Close { task_id }
        | ChangeKind::Update { task_id, .. }
        | ChangeKind::Move { task_id, .. }
        | ChangeKind::Uncomplete { task_id }
        | ChangeKind::UncompleteOccurrence { task_id, .. } => task_id,
    }
}

fn tasks_path(list: &str) -> String {
    format!("me/todo/lists/{}/tasks", segment(list))
}

fn task_path(list: &str, task: &str) -> String {
    format!("me/todo/lists/{}/tasks/{}", segment(list), segment(task))
}

fn step_path(list: &str, task: &str, step: &str) -> String {
    format!("me/todo/lists/{}/tasks/{}/checklistItems/{}", segment(list), segment(task), segment(step))
}

/// A delta round that can no longer go on: Graph wants a new one.
fn round_expired(failure: &MicrosoftFailure) -> bool {
    failure.status() == Some(410) || failure.code().is_some_and(|code| code.eq_ignore_ascii_case("syncStateNotFound") || code.eq_ignore_ascii_case("resyncRequired"))
}

impl MicrosoftTodoSource {
    pub fn new(auth: Arc<MicrosoftAuth>) -> MicrosoftTodoSource {
        MicrosoftTodoSource { auth, memo: Mutex::new(Memo::default()) }
    }

    fn memo(&self) -> MutexGuard<'_, Memo> {
        self.memo.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The sign-in `secret` may read the tasks; else what to do, as a sentence.
    fn allowed(secret: &str) -> Result<(), ApiError> {
        if GrantedScopes::of_secret(secret).tasks {
            Ok(())
        } else {
            Err(ApiError::Setup(http::not_allowed_sentence(Api::Todo)))
        }
    }

    /// The items of a run of pages, up to `max_pages`, and where it stopped.
    async fn pages(&self, secret: &str, first: First<'_>, max_pages: usize, prefer: &[&str]) -> Result<Paged, MicrosoftFailure> {
        let mut answer = match first {
            First::Path(path) => http::call(&self.auth, secret, Method::Get, path, None, prefer).await?,
            First::Link(link) => http::call_url(&self.auth, secret, link, prefer).await?,
        };
        let mut items = Vec::new();
        for page in 1..=max_pages.max(1) {
            let (found, next, delta) = todo::page_of(&answer.body);
            items.extend(found);
            if delta.is_some() {
                return Ok(Paged { items, next: None, delta });
            }
            let Some(next) = next else {
                return Ok(Paged { items, next: None, delta: None });
            };
            if page >= max_pages {
                return Ok(Paged { items, next: Some(next), delta: None });
            }
            answer = http::call_url(&self.auth, secret, &next, prefer).await?;
        }
        Ok(Paged { items, next: None, delta: None })
    }

    /// The lists, in the widget's order.
    async fn read_lists(&self, secret: &str) -> Result<Vec<TodoList>, ApiError> {
        let paged = self.pages(secret, First::Path("me/todo/lists?$top=100"), MAX_LIST_PAGES, &[]).await.map_err(|failure| failure.into_api(Api::Todo))?;
        if paged.next.is_some() {
            diagnostics::warn("microsoft", "the account has more lists than are shown");
        }
        Ok(todo::ordered(paged.items.iter().filter_map(todo::list_of).collect()))
    }

    /// The lists as last read, else read now.
    async fn known_lists(&self, secret: &str) -> Result<Vec<TodoList>, ApiError> {
        let lists = self.memo().lists.clone();
        if !lists.is_empty() {
            return Ok(lists);
        }
        let lists = self.read_lists(secret).await?;
        self.memo().lists = lists.clone();
        Ok(lists)
    }

    /// A list's open tasks, in the best form Graph takes: with their steps,
    /// else without, else every task (the completed ones are left out here).
    async fn open_tasks(&self, secret: &str, list: &str) -> Result<Vec<Value>, MicrosoftFailure> {
        let start = self.memo().open_form.min(OPEN_FORMS.len() - 1);
        for (form, query) in OPEN_FORMS.iter().enumerate().skip(start) {
            let path = format!("{}?{query}", tasks_path(list));
            match self.pages(secret, First::Path(&path), MAX_PAGES_FULL, &[]).await {
                Ok(paged) => {
                    if paged.next.is_some() {
                        diagnostics::warn("microsoft", "a list has more open tasks than are shown");
                    }
                    if form != start {
                        self.memo().open_form = form;
                        let told = if form == 1 { "without their steps (Graph refused $expand)" } else { "unfiltered (Graph refused $filter)" };
                        diagnostics::info("microsoft", &format!("open tasks are read {told} from now on"));
                    }
                    let open = paged.items.into_iter().filter(|item| item.get("status").and_then(Value::as_str) != Some("completed")).collect();
                    return Ok(open);
                }
                Err(failure) if failure.status() == Some(400) && form + 1 < OPEN_FORMS.len() => continue,
                Err(failure) => return Err(failure),
            }
        }
        Ok(Vec::new())
    }

    /// Everything: the lists and their open tasks with their steps. The delta
    /// rounds of the lists still there go on where they were.
    async fn read_all(&self, secret: &str, now: u64, previous: Option<Cursor>) -> Result<SyncDelta, ApiError> {
        let lists = self.read_lists(secret).await?;
        let (mut found, mut steps) = (Vec::new(), HashMap::new());
        for list in &lists {
            let items = match self.open_tasks(secret, &list.id).await {
                Ok(items) => items,
                // Deleted since the lists were read.
                Err(failure) if failure.status() == Some(404) => continue,
                Err(failure) => return Err(failure.into_api(Api::Todo)),
            };
            for item in &items {
                let Some(mapped) = todo::task_of(item, &list.id) else { continue };
                let id = mapped.task.id.clone();
                found.push(mapped.task);
                if let Some(of_task) = mapped.steps {
                    steps.insert(id, of_task.iter().map(|step| step.id.clone()).collect());
                    found.extend(of_task);
                }
            }
        }
        let previous = previous.unwrap_or_default();
        let mut cursor = Cursor { full: now, ..Cursor::default() };
        for list in &lists {
            cursor.lists.insert(list.id.clone(), previous.lists.get(&list.id).cloned().unwrap_or_default());
        }
        {
            let mut memo = self.memo();
            memo.started = true;
            memo.full_needed = false;
            memo.lists = lists.clone();
            memo.steps = steps;
        }
        Ok(SyncDelta { sync_token: cursor.text(), full_sync: true, tasks: found, projects: todo::projects_of(&lists), ..SyncDelta::default() })
    }

    /// What changed in each list since the last read, by its delta round.
    /// The steps known are changed in a copy, kept only when every list was
    /// read: a read that fails is made again from the same cursor, and must
    /// find the steps as they were to tell again which of them went.
    async fn read_changes(&self, secret: &str, previous: Cursor, now: u64) -> Result<SyncDelta, ApiError> {
        let base = self.auth.graph_base().map_err(|failure| failure.into_api(Api::Todo))?;
        let mut steps = self.memo().steps.clone();
        let mut ids: Vec<String> = self.memo().lists.iter().map(|list| list.id.clone()).filter(|id| previous.lists.contains_key(id)).collect();
        for id in previous.lists.keys() {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        let mut cursor = previous;
        let (mut found, mut expired, mut more) = (Vec::new(), 0, false);
        for list in &ids {
            let mut state = cursor.lists.get(list).cloned().unwrap_or_default();
            // A link from another run's Graph (a test run's old port) is not followed: a new round instead.
            let usable = |link: &Option<String>| link.clone().filter(|link| http::is_graph_link(&base, link));
            state = ListCursor { delta: usable(&state.delta), next: usable(&state.next) };
            let later = state.delta.is_some();
            let max_pages = if later { MAX_PAGES_CHANGES } else { MAX_PAGES_FIRST_ROUND };
            let read = match state.next.clone().or(state.delta.clone()) {
                Some(link) => self.pages(secret, First::Link(&link), max_pages, &DELTA_PREFER).await,
                None => self.start_round(secret, list, max_pages).await,
            };
            match read {
                Ok(paged) => {
                    Self::fold(&paged.items, list, &mut steps, &mut found);
                    if let Some(delta) = paged.delta {
                        state = ListCursor { delta: Some(delta), next: None };
                    } else if let Some(next) = paged.next {
                        state.next = Some(next);
                        // More than a read can take of what changed: everything is read next time.
                        more |= later;
                    } else {
                        // A round that ended without a link for the next: a new round next time.
                        state = ListCursor::default();
                    }
                    cursor.lists.insert(list.clone(), state);
                }
                Err(failure) if round_expired(&failure) => {
                    cursor.lists.insert(list.clone(), ListCursor::default());
                    expired += 1;
                }
                // A list deleted elsewhere: read everything again, which drops its tasks.
                Err(failure) if failure.status() == Some(404) => return self.read_all(secret, now, Some(cursor)).await,
                Err(failure) => return Err(failure.into_api(Api::Todo)),
            }
        }
        if expired > 0 && expired == ids.len() {
            // Every round is gone: read everything now; new rounds start after.
            return self.read_all(secret, now, Some(cursor)).await;
        }
        {
            let mut memo = self.memo();
            memo.started = true;
            memo.full_needed |= more;
            memo.steps = steps;
        }
        Ok(SyncDelta { sync_token: cursor.text(), full_sync: false, tasks: found, ..SyncDelta::default() })
    }

    /// A list's first delta round, with the tasks' steps unless Graph refuses them.
    async fn start_round(&self, secret: &str, list: &str, max_pages: usize) -> Result<Paged, MicrosoftFailure> {
        let plain = format!("{}/delta", tasks_path(list));
        if !self.memo().delta_without_expand {
            let expanded = format!("{plain}?$expand=checklistItems");
            match self.pages(secret, First::Path(&expanded), max_pages, &DELTA_PREFER).await {
                Err(failure) if failure.status() == Some(400) => {
                    self.memo().delta_without_expand = true;
                    diagnostics::info("microsoft", "delta rounds are read without the steps (Graph refused $expand)");
                }
                other => return other,
            }
        }
        self.pages(secret, First::Path(&plain), max_pages, &DELTA_PREFER).await
    }

    /// Folds a delta's items into what is found: a removed task (and its
    /// steps) is deleted, a completed one checked (its steps go), any other
    /// replaces what was known, with its steps when the item carries them.
    /// `steps` are the steps known of each task, changed as they go.
    fn fold(items: &[Value], list: &str, steps: &mut HashMap<String, Vec<String>>, found: &mut Vec<Task>) {
        for item in items {
            let Some(graph_id) = item.get("id").and_then(Value::as_str).filter(|id| todo::plausible(id)) else { continue };
            let id = todo::task_id(list, graph_id);
            if item.get("@removed").is_some() {
                found.push(todo::gone(&id, list));
                found.extend(steps.remove(&id).unwrap_or_default().iter().map(|step| todo::gone(step, list)));
                continue;
            }
            let Some(mapped) = todo::task_of(item, list) else { continue };
            let known = steps.remove(&id).unwrap_or_default();
            let checked = mapped.task.checked;
            found.push(mapped.task);
            match mapped.steps {
                // Completed: it leaves, and its steps with it.
                Some(carried) if checked => {
                    let mut leaving: Vec<String> = known;
                    for step in carried {
                        if !leaving.contains(&step.id) {
                            leaving.push(step.id);
                        }
                    }
                    found.extend(leaving.iter().map(|step| todo::gone(step, list)));
                }
                None if checked => found.extend(known.iter().map(|step| todo::gone(step, list))),
                Some(carried) => {
                    let now: Vec<String> = carried.iter().map(|step| step.id.clone()).collect();
                    found.extend(known.iter().filter(|step| !now.contains(step)).map(|step| todo::gone(step, list)));
                    found.extend(carried);
                    steps.insert(id, now);
                }
                // Nothing said of its steps: they stay as they were.
                None => {
                    if !known.is_empty() {
                        steps.insert(id, known);
                    }
                }
            }
        }
    }

    /// Sends one PATCH; the object Microsoft answered with.
    async fn patch(&self, secret: &str, path: &str, body: &Value) -> Result<Value, Made> {
        http::call(&self.auth, secret, Method::Patch, path, Some(body), &[]).await.map(|answer| answer.body).map_err(Made::from)
    }

    /// Where a step is among its task's steps, as last read.
    fn step_index(&self, task: &str, step: &str) -> usize {
        self.memo().steps.get(task).and_then(|steps| steps.iter().position(|known| known == step)).unwrap_or(0)
    }

    /// Makes one change; the tasks as Microsoft answered.
    async fn make(&self, secret: &str, change: &Change) -> Result<Vec<Task>, Made> {
        if let ChangeKind::Move { .. } = change.kind {
            let refusal = SourceKind::MicrosoftTodo.move_refusal().unwrap_or_default();
            return Err(Made::NotMade(refusal.to_string()));
        }
        let target = todo::target_of(target(&change.kind)).ok_or_else(|| Made::NotMade(NOT_A_TASK.to_string()))?;
        match target {
            Target::Task { list, task } => {
                let body = match &change.kind {
                    ChangeKind::Close { .. } => json!({ "status": "completed" }),
                    ChangeKind::Uncomplete { .. } | ChangeKind::UncompleteOccurrence { .. } => json!({ "status": "notStarted" }),
                    ChangeKind::Update { content, description, priority, due, .. } => {
                        let body = todo::update_body(content.as_deref(), description.as_deref(), *priority, due.as_ref().map(Option::as_ref), &todo::zone_name())
                            .map_err(Made::NotMade)?;
                        if body.as_object().is_some_and(Map::is_empty) {
                            return Ok(Vec::new());
                        }
                        body
                    }
                    ChangeKind::Move { .. } => return Ok(Vec::new()),
                };
                let answer = self.patch(secret, &task_path(&list, &task), &body).await?;
                Ok(todo::task_of(&answer, &list).map(|mapped| mapped.task).into_iter().collect())
            }
            Target::Step { list, task, step } => {
                let body = match &change.kind {
                    ChangeKind::Close { .. } => json!({ "isChecked": true }),
                    ChangeKind::Uncomplete { .. } | ChangeKind::UncompleteOccurrence { .. } => json!({ "isChecked": false }),
                    ChangeKind::Update { description: Some(_), .. } | ChangeKind::Update { priority: Some(_), .. } | ChangeKind::Update { due: Some(_), .. } => {
                        return Err(Made::NotMade(STEP_NAME_ONLY.to_string()));
                    }
                    ChangeKind::Update { content: Some(name), .. } => {
                        todo::check_title(name).map_err(Made::NotMade)?;
                        json!({ "displayName": name })
                    }
                    ChangeKind::Update { .. } | ChangeKind::Move { .. } => return Ok(Vec::new()),
                };
                let answer = self.patch(secret, &step_path(&list, &task, &step), &body).await?;
                let parent = todo::task_id(&list, &task);
                let index = self.step_index(&parent, &todo::step_id(&list, &task, &step));
                Ok(todo::step_of(&answer, &list, &task, index).into_iter().collect())
            }
        }
    }

    /// Makes the changes one after another. A change Microsoft or this
    /// source refuses is noted and the next one made; anything else stops
    /// them all, and then none counts as made. Every change sets a value, so
    /// making one again is harmless.
    async fn make_all(&self, secret: &str, changes: &[Change]) -> Result<(Vec<Task>, Refusals), ApiError> {
        Self::allowed(secret)?;
        let (mut answered, mut refused) = (Vec::new(), Refusals::new());
        for change in changes {
            match self.make(secret, change).await {
                Ok(tasks) => answered.extend(tasks),
                Err(Made::Refused(reason)) => refused.insert(change.id.clone(), reason),
                Err(Made::NotMade(reason)) => refused.insert_here(change.id.clone(), reason),
                Err(Made::Failed(error)) => return Err(error),
            }
        }
        Ok((answered, refused))
    }

    /// The list an add puts its task in: the one asked for, or the default
    /// list. Refused for "Flagged email", which Outlook fills.
    async fn list_to_add_to(&self, secret: &str, task: &NewTask) -> Result<String, ApiError> {
        let refused = |message: &str| ApiError::Rejected { status: 400, message: message.to_string() };
        let asked = task.project_id.as_deref().map(str::trim).filter(|list| !list.is_empty());
        if asked.is_some_and(|list| !todo::plausible(list)) {
            return Err(refused(NOT_A_LIST));
        }
        let lists = self.known_lists(secret).await?;
        let list = match asked {
            Some(asked) => asked.to_string(),
            None => todo::default_list(&lists).map(|list| list.id.clone()).ok_or_else(|| refused(NO_LIST))?,
        };
        if lists.iter().any(|known| known.id == list && known.well_known == WellKnown::Flagged) {
            return Err(refused(FLAGGED_ADD));
        }
        Ok(list)
    }

    /// Looks among the open tasks of the list the add went to for the task it made.
    async fn added(&self, secret: &str, task: &NewTask, since_ms: u64, known: &HashSet<String>) -> Result<Option<Task>, ApiError> {
        Self::allowed(secret)?;
        let title = task.text.trim();
        // An add refused before it is sent made nothing.
        if todo::check_title(title).is_err() {
            return Ok(None);
        }
        let list = match self.list_to_add_to(secret, task).await {
            Ok(list) => list,
            Err(ApiError::Rejected { .. }) => return Ok(None),
            Err(other) => return Err(other),
        };
        let items = match self.open_tasks(secret, &list).await {
            Ok(items) => items,
            // The list is gone, and what was added to it with it.
            Err(failure) if failure.status() == Some(404) => return Ok(None),
            Err(failure) => return Err(failure.into_api(Api::Todo)),
        };
        Ok(todo::added_task(&items, &list, title, task.due.as_ref(), since_ms, known))
    }

    /// A list's completed tasks from a little before `since_ms`, by the date
    /// where Graph takes it, else by the status alone.
    async fn completed(&self, secret: &str, list: &str, since_ms: u64) -> Result<Vec<Value>, MicrosoftFailure> {
        let from = format_instant(since_ms.saturating_sub(COMPLETED_MARGIN_MS));
        let from = from.trim_end_matches('Z');
        if !self.memo().completed_by_status {
            let query = format!("$filter=status%20eq%20'completed'%20and%20completedDateTime/dateTime%20ge%20'{from}'&$top=100");
            match self.pages(secret, First::Path(&format!("{}?{query}", tasks_path(list))), MAX_PAGES_COMPLETED, &[]).await {
                Err(failure) if failure.status() == Some(400) => {
                    self.memo().completed_by_status = true;
                    diagnostics::info("microsoft", "completed tasks are read by their status only (Graph refused the date filter)");
                }
                other => return other.map(|paged| paged.items),
            }
        }
        if !self.memo().completed_unfiltered {
            let path = format!("{}?$filter=status%20eq%20'completed'&$top=100", tasks_path(list));
            match self.pages(secret, First::Path(&path), MAX_PAGES_COMPLETED, &[]).await {
                Err(failure) if failure.status() == Some(400) => {
                    self.memo().completed_unfiltered = true;
                    diagnostics::info("microsoft", "completed tasks are read without a filter (Graph refused the status filter)");
                }
                other => return other.map(|paged| paged.items),
            }
        }
        // The last way, as the open tasks have it too: every task, the completed ones kept here.
        let path = format!("{}?$top=100", tasks_path(list));
        let paged = self.pages(secret, First::Path(&path), MAX_PAGES_COMPLETED, &[]).await?;
        Ok(paged.items.into_iter().filter(|item| item.get("status").and_then(Value::as_str) == Some("completed")).collect())
    }
}

impl Source for MicrosoftTodoSource {
    fn kind(&self) -> SourceKind {
        SourceKind::MicrosoftTodo
    }

    fn capabilities(&self) -> Capabilities {
        capabilities()
    }

    /// Signed in without To Do: nothing to read until a sign-in allows it.
    fn setup_needed(&self) -> Option<String> {
        let status = self.auth.status();
        (status.signed_in && !status.tasks_allowed).then(|| http::not_allowed_sentence(Api::Todo))
    }

    fn refuses_switch(&self) -> Option<String> {
        self.setup_needed()
    }

    /// Reads everything, so that signing in shows the tasks at once.
    fn check<'a>(&'a self, secret: &'a str) -> Fut<'a, Result<Option<SyncDelta>, ApiError>> {
        Box::pin(async move {
            Self::allowed(secret)?;
            self.read_all(secret, now_ms(), None).await.map(Some)
        })
    }

    fn sync<'a>(&'a self, secret: &'a str, cursor: &'a str) -> Fut<'a, Result<SyncDelta, ApiError>> {
        Box::pin(async move {
            Self::allowed(secret)?;
            let now = now_ms();
            let (started, full_needed) = {
                let memo = self.memo();
                (memo.started, memo.full_needed)
            };
            let previous = (cursor != FULL_SYNC_TOKEN).then(|| Cursor::parse(cursor)).flatten();
            // The first read after a start is a full one: a delta round tells
            // which steps went only against the steps and lists in memory,
            // which a start has not read yet. It keeps the cursor's rounds, so
            // the next read goes on with them.
            let incremental = started && previous.as_ref().is_some_and(|previous| !full_needed && previous.full <= now && now - previous.full < FULL_EVERY_MS);
            match previous {
                Some(previous) if incremental => self.read_changes(secret, previous, now).await,
                previous => self.read_all(secret, now, previous).await,
            }
        })
    }

    /// Each change is one request; the tasks Microsoft answers with are the
    /// delta, and the cursor stays where it was, for the next read.
    fn apply<'a>(&'a self, secret: &'a str, cursor: &'a str, changes: &'a [Change]) -> Fut<'a, Result<(SyncDelta, Refusals), ApiError>> {
        Box::pin(async move {
            let (tasks, refused) = self.make_all(secret, changes).await?;
            Ok((SyncDelta { sync_token: cursor.to_string(), full_sync: false, tasks, writes_only: true, ..SyncDelta::default() }, refused))
        })
    }

    fn send<'a>(&'a self, secret: &'a str, changes: &'a [Change]) -> Fut<'a, Result<Refusals, ApiError>> {
        Box::pin(async move { self.make_all(secret, changes).await.map(|(_, refused)| refused) })
    }

    /// A task in the given list, or in the default one. Graph takes no key
    /// that would keep a task from being made twice; the key is not sent.
    /// `find_added` looks for a task an attempt made.
    fn add<'a>(&'a self, secret: &'a str, task: NewTask, _key: &'a str) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async move {
            Self::allowed(secret)?;
            let refused = |message: String| ApiError::Rejected { status: 400, message };
            let title = task.text.trim();
            let body = todo::insert_body(title, task.due.as_ref(), task.priority, &todo::zone_name()).map_err(refused)?;
            let list = self.list_to_add_to(secret, &task).await?;
            let answer = http::call(&self.auth, secret, Method::Post, &tasks_path(&list), Some(&body), &[]).await.map_err(|failure| failure.into_api(Api::Todo))?;
            Ok(todo::task_of(&answer.body, &list).map(|mapped| mapped.task))
        })
    }

    /// The task an add whose answer was lost made, if it did: among the open
    /// tasks of the list the add went to, the newest one named as the add
    /// names it, due on its day when it gave one, made from two minutes
    /// before `since_ms` on, and not `known`.
    fn find_added<'a>(&'a self, secret: &'a str, task: &'a NewTask, since_ms: u64, known: &'a HashSet<String>) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(self.added(secret, task, since_ms, known))
    }

    /// Microsoft To Do has no filters; the pages offer none for it.
    fn filter<'a>(&'a self, _secret: &'a str, _query: &'a str) -> Fut<'a, Result<Vec<Task>, ApiError>> {
        Box::pin(async { Err(ApiError::Rejected { status: 400, message: "Microsoft To Do has no filters.".to_string() }) })
    }

    /// The tasks of every list completed in the window. Steps are not listed.
    fn completed_between<'a>(&'a self, secret: &'a str, since_ms: u64, until_ms: u64) -> Fut<'a, Result<Vec<CompletedTask>, ApiError>> {
        Box::pin(async move {
            Self::allowed(secret)?;
            let mut completed = Vec::new();
            for list in self.known_lists(secret).await? {
                let items = match self.completed(secret, &list.id, since_ms).await {
                    Ok(items) => items,
                    Err(failure) if failure.status() == Some(404) => continue,
                    Err(failure) => return Err(failure.into_api(Api::Todo)),
                };
                for item in &items {
                    let Some(mapped) = todo::task_of(item, &list.id) else { continue };
                    let at = todo::completed_at(item);
                    if mapped.task.checked && at.is_some_and(|at| at >= since_ms && at < until_ms) {
                        completed.push(CompletedTask { task: mapped.task, completed_at: at });
                    }
                }
            }
            Ok(completed)
        })
    }

    /// Notes come with the tasks; there is nothing to ask for.
    fn description<'a>(&'a self, _secret: &'a str, _task_id: &'a str) -> Fut<'a, Result<Option<String>, ApiError>> {
        Box::pin(async { Ok(None) })
    }

    fn app_scheme(&self) -> Option<&'static str> {
        None
    }

    /// Microsoft To Do on the web, for the account's kind: links to one task
    /// are not documented, so its home.
    fn task_link(&self, _task_id: &str, _app_installed: bool) -> Result<String, String> {
        Ok(match self.auth.account() {
            Some(Account::Work) => todo::WORK_HOME,
            Some(Account::Personal) | None => todo::PERSONAL_HOME,
        }
        .to_string())
    }

    /// Signing out: the sign-in's entry and everything known of it here go.
    /// Microsoft has no way for an app to end its own sign-in, so the note
    /// says where the user can. The app registration stays.
    fn forget_account<'a>(&'a self, _secret: Option<&'a str>) -> Fut<'a, Result<Option<String>, String>> {
        Box::pin(async move {
            self.auth.sign_out_local()?;
            *self.memo() = Memo::default();
            Ok(Some(MICROSOFT_ACCESS_NOTE.to_string()))
        })
    }
}

#[cfg(test)]
mod tests;
