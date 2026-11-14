//! Google Tasks as a source: task lists are projects, notes the description,
//! subtasks come through `parent`, and due dates are dates only.
//!
//! A full read (at the start, at least every ten minutes, when an
//! incremental read had more than it could take, when a known list is gone)
//! reads every list and its open tasks; the reads in between ask each known
//! list for the tasks updated since the last read, completed and deleted ones
//! included, so that they leave. Every write needs the list of its task, which
//! an index in memory keeps, filled by every read and every answer. Each
//! change is one request.
//!
//! How nothing is done twice when an answer is lost (the queue sends again):
//! Google Tasks takes no request id. Name, notes, date and status changes are
//! PATCHes that set values, so making one again is harmless; a move sent
//! again finds the task in its new list already, which the queue checks
//! first (`sync::queue::resolve`) and which `make` sends nothing for. An add
//! whose answer was lost may have made its task: before it is sent again,
//! `find_added` looks in its list for that task (named the same, due the same
//! day if a date was given, updated since a little before the first attempt,
//! not known yet, the newest) and it is taken instead.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::model::{parse_instant, ApiError, CompletedTask, Refusals, SyncDelta, Task, FULL_SYNC_TOKEN};
use super::{Capabilities, Change, ChangeKind, Descriptions, Fut, NewTask, Source, SourceKind};
use crate::google::http::{self, segment, Api, GoogleFailure, Method};
use crate::google::tasks::{self, Cursor, TaskList};
use crate::google::{GoogleAuth, GrantedScopes, REVOKE_FAILED};

/// A full read at least this often.
const FULL_EVERY_MS: u64 = 10 * 60 * 1000;
/// The lists: at most this many pages of 100.
const MAX_LIST_PAGES: usize = 10;
/// One list's open tasks in a full read: at most this many pages of 100.
const MAX_PAGES_FULL: usize = 50;
/// One list's changes in an incremental read: at most this many pages of 100.
const MAX_PAGES_CHANGES: usize = 10;
/// One list's completed tasks: at most this many pages of 100.
const MAX_PAGES_COMPLETED: usize = 5;
/// The tasks of a list updated since a lost add was first tried: at most this many pages of 100.
const MAX_PAGES_ADDED: usize = 10;
/// Changes are read from this long before Google's clock said the last read began.
const SINCE_MARGIN_MS: u64 = 5_000;
/// Without Google's clock, from this long before the PC's.
const SINCE_MARGIN_PC_MS: u64 = 30_000;
const OPEN_TASKS: &str = "maxResults=100&showCompleted=false&showHidden=false&showDeleted=false";
const GONE: &str = "This task is no longer in Google Tasks.";
const NO_PRIORITIES: &str = "Google Tasks has no priorities.";

pub struct GoogleTasksSource {
    auth: Arc<GoogleAuth>,
    memo: Mutex<Memo>,
}

/// What the source remembers between requests.
struct Memo {
    /// The next read is a full one: just started, or the last incremental
    /// read had more than it could take, or a known list was gone.
    full_needed: bool,
    /// The lists, by id, in Google's order, as the last full read found them.
    lists: Vec<String>,
    /// Every task seen, by id.
    index: HashMap<String, Known>,
    /// The subtasks that completing a task completed along with it, with
    /// their lists, by that task's id: taking it back reopens them too.
    closed_with: HashMap<String, Vec<(String, String)>>,
}

impl Default for Memo {
    fn default() -> Memo {
        Memo { full_needed: true, lists: Vec::new(), index: HashMap::new(), closed_with: HashMap::new() }
    }
}

/// What a write needs to know of a task.
#[derive(Clone, Debug, PartialEq)]
struct Known {
    list: String,
    parent: Option<String>,
    open: bool,
    link: Option<String>,
}

/// What became of one change.
enum Made {
    /// Google refused it; the reason is for the user.
    Refused(String),
    /// Not sent at all: Google Tasks cannot hold it. The reason is for the user.
    NotMade(String),
    /// Nothing more can be tried just now.
    Failed(ApiError),
}

impl From<GoogleFailure> for Made {
    fn from(failure: GoogleFailure) -> Made {
        if failure.status() == Some(404) {
            return Made::Refused(GONE.to_string());
        }
        match failure.into_api(Api::Tasks) {
            ApiError::Rejected { message, .. } => Made::Refused(message),
            other => Made::Failed(other),
        }
    }
}

/// What Google Tasks can do.
pub fn capabilities() -> Capabilities {
    Capabilities {
        projects: true,
        labels: false,
        priorities: false,
        times_of_day: false,
        repeating: false,
        subtasks: true,
        descriptions: Descriptions::Inline,
        natural_language_add: false,
        completed_today: true,
        filters: false,
        edit_descriptions: true,
        choose_project_on_add: true,
        move_tasks: true,
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

/// Where changes are read from next: Google's clock at the start of a read,
/// a little earlier, else the PC's, a little more earlier.
fn since_of(date: Option<&str>, now: u64) -> u64 {
    match date.and_then(crate::notion::dates::http_date) {
        Some(google) => google.saturating_sub(SINCE_MARGIN_MS),
        None => now.saturating_sub(SINCE_MARGIN_PC_MS),
    }
}

/// An id Google gave, as far as it can be one: not empty, not too long, nothing odd in it.
fn plausible_id(id: &str) -> bool {
    (1..=256).contains(&id.len()) && !id.chars().any(|character| character.is_whitespace() || character.is_control())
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

fn task_path(list: &str, task: &str) -> String {
    format!("lists/{}/tasks/{}", segment(list), segment(task))
}

/// The list an add puts its task in: the one asked for, or Google's default
/// one (`None`). The error, a sentence: that is no list's id.
fn list_to_add_to(task: &NewTask) -> Result<Option<&str>, String> {
    let list = task.project_id.as_deref().map(str::trim).filter(|list| !list.is_empty());
    if list.is_some_and(|list| !plausible_id(list)) {
        return Err("That is not a Google Tasks list.".to_string());
    }
    Ok(list)
}

/// The address of the tasks of a list, or of Google's default list.
fn tasks_of(list: Option<&str>) -> String {
    match list {
        Some(list) => format!("lists/{}/tasks", segment(list)),
        None => "lists/@default/tasks".to_string(),
    }
}

impl GoogleTasksSource {
    pub fn new(auth: Arc<GoogleAuth>) -> GoogleTasksSource {
        GoogleTasksSource { auth, memo: Mutex::new(Memo::default()) }
    }

    fn memo(&self) -> MutexGuard<'_, Memo> {
        self.memo.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The sign-in `secret` may read the tasks; else what to do, as a sentence.
    fn allowed(secret: &str) -> Result<(), ApiError> {
        if GrantedScopes::of_secret(secret).tasks {
            Ok(())
        } else {
            Err(ApiError::Setup(http::not_allowed_sentence(Api::Tasks)))
        }
    }

    async fn get(&self, secret: &str, path: &str) -> Result<http::Answer, GoogleFailure> {
        http::call(&self.auth, secret, Api::Tasks, Method::Get, path, None).await
    }

    /// The items of a list answer, page after page, up to `max_pages`. Also
    /// whether there were more, and when Google answered the first.
    async fn pages(&self, secret: &str, path: &str, query: &str, max_pages: usize) -> Result<(Vec<Value>, bool, Option<String>), GoogleFailure> {
        let (mut items, mut token, mut date) = (Vec::new(), None::<String>, None);
        for _ in 0..max_pages {
            let page = match &token {
                Some(token) => format!("{path}?{query}&pageToken={}", http::query_value(token)),
                None => format!("{path}?{query}"),
            };
            let answer = self.get(secret, &page).await?;
            date = date.or(answer.date);
            let (found, next) = tasks::page_of(&answer.body);
            items.extend(found);
            match next {
                Some(next) => token = Some(next),
                None => return Ok((items, false, date)),
            }
        }
        Ok((items, true, date))
    }

    /// The task lists, in Google's order, and when Google answered.
    async fn lists(&self, secret: &str) -> Result<(Vec<TaskList>, Option<String>), ApiError> {
        let (items, more, date) = self.pages(secret, "users/@me/lists", "maxResults=100", MAX_LIST_PAGES).await.map_err(|failure| failure.into_api(Api::Tasks))?;
        if more {
            eprintln!("google tasks: the account has more lists than are shown");
        }
        Ok((items.iter().filter_map(tasks::list_of).collect(), date))
    }

    /// Everything: the lists and their open tasks.
    async fn read_all(&self, secret: &str, now: u64) -> Result<SyncDelta, ApiError> {
        let (lists, date) = self.lists(secret).await?;
        // Changes are read next from when this read began, by Google's clock.
        let since = since_of(date.as_deref(), now);
        let (mut found, mut index) = (Vec::new(), HashMap::new());
        for list in &lists {
            let path = format!("lists/{}/tasks", segment(&list.id));
            let items = match self.pages(secret, &path, OPEN_TASKS, MAX_PAGES_FULL).await {
                Ok((items, more, _)) => {
                    if more {
                        eprintln!("google tasks: a list has more open tasks than are shown");
                    }
                    items
                }
                // Deleted since the lists were read.
                Err(failure) if failure.status() == Some(404) => continue,
                Err(failure) => return Err(failure.into_api(Api::Tasks)),
            };
            for item in &items {
                if let Some(task) = tasks::task_of(item, &list.id) {
                    index.insert(task.id.clone(), known(&task, item));
                    found.push(task);
                }
            }
        }
        {
            let mut memo = self.memo();
            memo.full_needed = false;
            memo.lists = lists.iter().map(|list| list.id.clone()).collect();
            memo.index = index;
        }
        Ok(SyncDelta {
            sync_token: Cursor { full_ms: now, since_ms: since }.text(),
            full_sync: true,
            tasks: found,
            projects: tasks::projects_of(&lists),
            ..SyncDelta::default()
        })
    }

    /// What changed in each known list since the last read, completed and
    /// deleted tasks included.
    async fn read_changes(&self, secret: &str, previous: Cursor, now: u64) -> Result<SyncDelta, ApiError> {
        let lists = self.memo().lists.clone();
        let query = format!(
            "maxResults=100&showCompleted=true&showHidden=true&showDeleted=true&updatedMin={}",
            http::query_value(&crate::source::model::format_instant(previous.since_ms))
        );
        let (mut found, mut date, mut more) = (Vec::new(), None, false);
        for list in &lists {
            let path = format!("lists/{}/tasks", segment(list));
            match self.pages(secret, &path, &query, MAX_PAGES_CHANGES).await {
                Ok((items, capped, answered)) => {
                    date = date.or(answered);
                    more |= capped;
                    let mut memo = self.memo();
                    for item in &items {
                        if let Some(task) = tasks::task_of(item, list) {
                            memo.index.insert(task.id.clone(), known(&task, item));
                            found.push(task);
                        }
                    }
                }
                // A list deleted elsewhere: read everything again, which drops its tasks.
                Err(failure) if failure.status() == Some(404) => return self.read_all(secret, now).await,
                Err(failure) => return Err(failure.into_api(Api::Tasks)),
            }
        }
        if more {
            // More than one read can take: the next one reads everything.
            self.memo().full_needed = true;
        }
        let since = if lists.is_empty() { previous.since_ms } else { since_of(date.as_deref(), now) };
        Ok(SyncDelta { sync_token: Cursor { full_ms: previous.full_ms, since_ms: since }.text(), full_sync: false, tasks: found, ..SyncDelta::default() })
    }

    /// The list a task is in: from the index, else looked for in each list.
    async fn list_of(&self, secret: &str, task_id: &str) -> Result<String, Made> {
        if let Some(known) = self.memo().index.get(task_id) {
            return Ok(known.list.clone());
        }
        let mut lists = self.memo().lists.clone();
        if lists.is_empty() {
            lists = self.lists(secret).await.map_err(Made::Failed)?.0.into_iter().map(|list| list.id).collect();
        }
        for list in lists {
            match self.get(secret, &task_path(&list, task_id)).await {
                Ok(answer) => {
                    if let Some(task) = tasks::task_of(&answer.body, &list) {
                        self.memo().index.insert(task.id.clone(), known(&task, &answer.body));
                    }
                    return Ok(list);
                }
                Err(failure) if failure.status() == Some(404) => continue,
                Err(failure) => return Err(failure.into()),
            }
        }
        Err(Made::NotMade(GONE.to_string()))
    }

    /// Sends one change to task `task_id`; the task as Google answered, in list `list`.
    async fn send_one(&self, secret: &str, task_id: &str, method: Method, path: &str, body: Value, list: &str) -> Result<Option<Task>, Made> {
        let answer = http::call(&self.auth, secret, Api::Tasks, method, path, Some(body)).await;
        let answer = match answer {
            Ok(answer) => answer,
            Err(failure) => {
                if failure.status() == Some(404) {
                    // Gone: a later change to it must look again.
                    self.memo().index.remove(task_id);
                }
                return Err(failure.into());
            }
        };
        Ok(self.remember(&answer.body, list))
    }

    /// Reads a task Google answered with, and keeps it in the index.
    fn remember(&self, value: &Value, list: &str) -> Option<Task> {
        let task = tasks::task_of(value, list)?;
        self.memo().index.insert(task.id.clone(), known(&task, value));
        Some(task)
    }

    /// The list of a task an add made, which Google's answer does not name:
    /// its own link does, else the list asked for (`asked`), else the default
    /// one, which is the first.
    fn placed(&self, value: &Value, asked: Option<&str>) -> Option<String> {
        tasks::list_from_self_link(value).or(asked.map(str::to_string)).or_else(|| self.memo().lists.first().cloned())
    }

    /// Looks in the list the add went to for the task it made, updated from
    /// a little before `since_ms` on and not `known`.
    async fn added(&self, secret: &str, task: &NewTask, since_ms: u64, known: &HashSet<String>) -> Result<Option<Task>, ApiError> {
        Self::allowed(secret)?;
        // An add refused before it is sent made nothing.
        let title = task.text.trim();
        let Ok(list) = list_to_add_to(task) else { return Ok(None) };
        if tasks::check_title(title).is_err() {
            return Ok(None);
        }
        let items = match self.pages(secret, &tasks_of(list), &tasks::added_query(since_ms), MAX_PAGES_ADDED).await {
            Ok((items, _, _)) => items,
            // The list is gone, and what was added to it with it.
            Err(failure) if failure.status() == Some(404) => return Ok(None),
            Err(failure) => return Err(failure.into_api(Api::Tasks)),
        };
        let Some(item) = tasks::added_item(&items, title, task.due.as_ref(), known) else { return Ok(None) };
        Ok(match self.placed(item, list) {
            Some(list) => self.remember(item, &list),
            // Made, though no list can be named for it: taken all the same, so that it is not made again.
            None => tasks::task_of(item, "").map(|found| Task { project_id: None, ..found }),
        })
    }

    /// Makes one change; the tasks as Google answered.
    async fn make(&self, secret: &str, change: &Change) -> Result<Vec<Task>, Made> {
        let task_id = target(&change.kind);
        if !plausible_id(task_id) {
            return Err(Made::NotMade("That is not a Google task.".to_string()));
        }
        // What Google Tasks cannot hold is refused before anything is sent.
        let update = match &change.kind {
            ChangeKind::Update { priority: Some(_), .. } => return Err(Made::NotMade(NO_PRIORITIES.to_string())),
            ChangeKind::Update { content, description, due, .. } => {
                Some(tasks::update_body(content.as_deref(), description.as_deref(), due.as_ref().map(Option::as_ref)).map_err(Made::NotMade)?)
            }
            _ => None,
        };
        let list = self.list_of(secret, task_id).await?;
        let path = task_path(&list, task_id);
        match &change.kind {
            ChangeKind::Close { .. } => {
                let mut answered: Vec<Task> =
                    self.send_one(secret, task_id, Method::Patch, &path, json!({ "status": "completed" }), &list).await?.into_iter().collect();
                answered.extend(self.close_subtasks(secret, task_id).await);
                Ok(answered)
            }
            ChangeKind::Uncomplete { .. } | ChangeKind::UncompleteOccurrence { .. } => {
                let body = json!({ "status": "needsAction", "completed": null });
                let mut answered: Vec<Task> = self.send_one(secret, task_id, Method::Patch, &path, body, &list).await?.into_iter().collect();
                answered.extend(self.reopen_subtasks(secret, task_id).await);
                Ok(answered)
            }
            ChangeKind::Update { .. } => {
                let body = update.unwrap_or_else(|| json!({}));
                Ok(self.send_one(secret, task_id, Method::Patch, &path, body, &list).await?.into_iter().collect())
            }
            ChangeKind::Move { project_id, .. } => {
                if *project_id == list {
                    return Ok(Vec::new());
                }
                if !plausible_id(project_id) {
                    return Err(Made::NotMade("That is not a Google Tasks list.".to_string()));
                }
                let moving = format!("{path}/move?destinationTasklist={}", http::query_value(project_id));
                let moved: Vec<Task> = self.send_one(secret, task_id, Method::Post, &moving, json!({}), project_id).await?.into_iter().collect();
                // The subtasks go along with their parent.
                let mut memo = self.memo();
                for id in descendants(&memo.index, task_id) {
                    if let Some(known) = memo.index.get_mut(&id) {
                        known.list = project_id.clone();
                    }
                }
                Ok(moved)
            }
        }
    }

    /// Completes the open subtasks of a task just completed, as Google
    /// Tasks' apps do. Best effort: one that fails stays open and is only logged.
    async fn close_subtasks(&self, secret: &str, task_id: &str) -> Vec<Task> {
        let open: Vec<(String, String)> = {
            let memo = self.memo();
            descendants(&memo.index, task_id)
                .into_iter()
                .filter_map(|id| memo.index.get(&id).filter(|known| known.open).map(|known| (id.clone(), known.list.clone())))
                .collect()
        };
        let (mut answered, mut closed) = (Vec::new(), Vec::new());
        for (id, list) in open {
            match self.send_one(secret, &id, Method::Patch, &task_path(&list, &id), json!({ "status": "completed" }), &list).await {
                Ok(task) => {
                    answered.extend(task);
                    closed.push((id, list));
                }
                Err(Made::Refused(_) | Made::NotMade(_)) => eprintln!("google tasks: a subtask was not completed with its parent (refused)"),
                Err(Made::Failed(error)) => eprintln!("google tasks: a subtask was not completed with its parent ({})", error.describe(SourceKind::GoogleTasks)),
            }
        }
        if !closed.is_empty() {
            self.memo().closed_with.insert(task_id.to_string(), closed);
        }
        answered
    }

    /// Reopens the subtasks that completing `task_id` completed, now that it
    /// is taken back (Restore). Best effort, like closing them. Known only
    /// while the app runs: after a restart the subtasks stay completed.
    async fn reopen_subtasks(&self, secret: &str, task_id: &str) -> Vec<Task> {
        let closed = self.memo().closed_with.remove(task_id).unwrap_or_default();
        let mut answered = Vec::new();
        for (id, list) in closed {
            let body = json!({ "status": "needsAction", "completed": null });
            match self.send_one(secret, &id, Method::Patch, &task_path(&list, &id), body, &list).await {
                Ok(task) => answered.extend(task),
                Err(Made::Refused(_) | Made::NotMade(_)) => eprintln!("google tasks: a subtask was not reopened with its parent (refused)"),
                Err(Made::Failed(error)) => eprintln!("google tasks: a subtask was not reopened with its parent ({})", error.describe(SourceKind::GoogleTasks)),
            }
        }
        answered
    }

    /// Makes the changes one after another. A change Google or this source
    /// refuses is noted and the next one made; anything else stops them all,
    /// and then none counts as made. Every change sets a value, so making one
    /// again is harmless.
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

    /// The lists to read completed tasks from: as last read, else read now.
    async fn known_lists(&self, secret: &str) -> Result<Vec<String>, ApiError> {
        let lists = self.memo().lists.clone();
        if !lists.is_empty() {
            return Ok(lists);
        }
        Ok(self.lists(secret).await?.0.into_iter().map(|list| list.id).collect())
    }
}

/// What the index keeps of a task.
fn known(task: &Task, value: &Value) -> Known {
    Known {
        list: task.project_id.clone().unwrap_or_default(),
        parent: task.parent_id.clone(),
        open: !task.checked && !task.is_deleted,
        link: tasks::web_link(value),
    }
}

/// The subtasks of a task in the index, at any depth.
fn descendants(index: &HashMap<String, Known>, id: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut parents = vec![id.to_string()];
    while let Some(parent) = parents.pop() {
        for (child, known) in index {
            if known.parent.as_deref() == Some(parent.as_str()) && !found.contains(child) && child != id {
                found.push(child.clone());
                parents.push(child.clone());
            }
        }
    }
    found
}

impl Source for GoogleTasksSource {
    fn kind(&self) -> SourceKind {
        SourceKind::GoogleTasks
    }

    fn capabilities(&self) -> Capabilities {
        capabilities()
    }

    /// Signed in without Tasks: nothing to read until a sign-in allows it.
    fn setup_needed(&self) -> Option<String> {
        let status = self.auth.status();
        (status.signed_in && !status.tasks_allowed).then(|| http::not_allowed_sentence(Api::Tasks))
    }

    fn refuses_switch(&self) -> Option<String> {
        self.setup_needed()
    }

    /// Lists the task lists and reads everything, so that connecting shows the tasks at once.
    fn check<'a>(&'a self, secret: &'a str) -> Fut<'a, Result<Option<SyncDelta>, ApiError>> {
        Box::pin(async move {
            Self::allowed(secret)?;
            self.read_all(secret, now_ms()).await.map(Some)
        })
    }

    fn sync<'a>(&'a self, secret: &'a str, cursor: &'a str) -> Fut<'a, Result<SyncDelta, ApiError>> {
        Box::pin(async move {
            Self::allowed(secret)?;
            let now = now_ms();
            let full_needed = self.memo().full_needed;
            let previous = (cursor != FULL_SYNC_TOKEN).then(|| Cursor::parse(cursor)).flatten();
            match previous.filter(|previous| !full_needed && now.saturating_sub(previous.full_ms) < FULL_EVERY_MS) {
                Some(previous) => self.read_changes(secret, previous, now).await,
                None => self.read_all(secret, now).await,
            }
        })
    }

    /// Each change is one request; the tasks Google answers with are the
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

    /// A task in the given list, or in Google's default one. Google Tasks
    /// takes no key that would keep a task from being made twice; the key is
    /// not sent. `find_added` looks for a task an attempt made.
    fn add<'a>(&'a self, secret: &'a str, task: NewTask, _key: &'a str) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async move {
            Self::allowed(secret)?;
            let refused = |message: String| ApiError::Rejected { status: 400, message };
            let body = tasks::insert_body(task.text.trim(), task.due.as_ref()).map_err(refused)?;
            let list = list_to_add_to(&task).map_err(refused)?;
            let answer = http::call(&self.auth, secret, Api::Tasks, Method::Post, &tasks_of(list), Some(body)).await.map_err(|failure| failure.into_api(Api::Tasks))?;
            Ok(self.placed(&answer.body, list).and_then(|list| self.remember(&answer.body, &list)))
        })
    }

    /// The task an add whose answer was lost made, if it did: in the list the
    /// add went to (`@default` when it named none), the task updated last
    /// from half a minute before `since_ms` on (the PC's clock may be ahead of
    /// Google's), named as the add names it, due on its date when it gave one,
    /// and not `known`. One read of that list's tasks updated since, page
    /// after page, completed and hidden ones included, deleted ones not.
    fn find_added<'a>(&'a self, secret: &'a str, task: &'a NewTask, since_ms: u64, known: &'a HashSet<String>) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(self.added(secret, task, since_ms, known))
    }

    /// Google Tasks has no filters; the pages offer none for it.
    fn filter<'a>(&'a self, _secret: &'a str, _query: &'a str) -> Fut<'a, Result<Vec<Task>, ApiError>> {
        Box::pin(async { Err(ApiError::Rejected { status: 400, message: "Google Tasks has no filters.".to_string() }) })
    }

    /// The tasks of every list completed in the window, by Google's completion time.
    fn completed_between<'a>(&'a self, secret: &'a str, since_ms: u64, until_ms: u64) -> Fut<'a, Result<Vec<CompletedTask>, ApiError>> {
        Box::pin(async move {
            Self::allowed(secret)?;
            let query = format!(
                "showCompleted=true&showHidden=true&completedMin={}&completedMax={}&maxResults=100",
                http::query_value(&crate::source::model::format_instant(since_ms)),
                http::query_value(&crate::source::model::format_instant(until_ms))
            );
            let mut completed = Vec::new();
            for list in self.known_lists(secret).await? {
                let path = format!("lists/{}/tasks", segment(&list));
                let items = match self.pages(secret, &path, &query, MAX_PAGES_COMPLETED).await {
                    Ok((items, _, _)) => items,
                    Err(failure) if failure.status() == Some(404) => continue,
                    Err(failure) => return Err(failure.into_api(Api::Tasks)),
                };
                let mut memo = self.memo();
                for item in &items {
                    let Some(task) = tasks::task_of(item, &list) else { continue };
                    // Kept for taking a completion back, which needs the list.
                    memo.index.insert(task.id.clone(), known(&task, item));
                    let completed_at = item.get("completed").and_then(Value::as_str).and_then(parse_instant);
                    if task.checked && !task.is_deleted && completed_at.is_some_and(|at| at >= since_ms && at < until_ms) {
                        completed.push(CompletedTask { task, completed_at });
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

    /// The task's own page when Google gave one on tasks.google.com, else Google Tasks' start page.
    fn task_link(&self, task_id: &str, _app_installed: bool) -> Result<String, String> {
        let link = self.memo().index.get(task_id).and_then(|known| known.link.clone());
        Ok(tasks::link_to_open(link.as_deref()))
    }

    /// Signing out: the sign-in's entry and everything known of it here go
    /// first, then it is revoked at Google (best effort). So an entry that
    /// cannot be removed leaves everything as it was, the sign-in at Google
    /// included. The OAuth client stays.
    fn forget_account<'a>(&'a self, secret: Option<&'a str>) -> Fut<'a, Result<Option<String>, String>> {
        Box::pin(async move {
            let secret = secret.map(str::to_string).or_else(|| self.auth.sign_in_secret());
            self.auth.sign_out_local()?;
            *self.memo() = Memo::default();
            let mut note = None;
            if let Some(secret) = secret {
                if let Err(error) = self.auth.revoke(&secret).await {
                    eprintln!("google: the sign-in could not be revoked ({})", error.describe(SourceKind::GoogleTasks));
                    note = Some(REVOKE_FAILED.to_string());
                }
            }
            Ok(note)
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::credentials::MemoryStore;
    use crate::google::http::script::{self, dated, Script};
    use crate::google::http::Reply;
    use crate::google::testing::{self, every_scope};
    use crate::google::{client_entry, sign_in_entry, CALENDAR_EVENTS_SCOPE, CALENDAR_LIST_SCOPE, TASKS_SCOPE};
    use crate::source::model::DueInput;

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    fn item(id: &str, title: &str) -> Value {
        json!({ "kind": "tasks#task", "id": id, "title": title, "status": "needsAction", "position": "00000000000000000001", "webViewLink": format!("https://tasks.google.com/task/{id}") })
    }

    fn child(id: &str, title: &str, parent: &str) -> Value {
        let mut value = item(id, title);
        value["parent"] = json!(parent);
        value
    }

    fn page(items: Vec<Value>, next: Option<&str>) -> Reply {
        let mut body = json!({ "kind": "tasks#tasks", "items": items });
        if let Some(next) = next {
            body["nextPageToken"] = json!(next);
        }
        script::ok(body)
    }

    fn lists(ids: &[(&str, &str)]) -> Reply {
        let items: Vec<Value> = ids.iter().map(|(id, title)| json!({ "kind": "tasks#taskList", "id": id, "title": title })).collect();
        dated(script::ok(json!({ "items": items })), "Thu, 12 Nov 2026 09:00:05 GMT")
    }

    /// The scripted Google with a fresh access token, and a source signed in with `scope`.
    fn source_with(script: Script, scope: &str) -> (GoogleTasksSource, Arc<Script>, String) {
        let script = Arc::new(script.on(Method::Post, "/token", vec![script::access("access-1")]));
        let store = testing::store(Some(("refresh-1", scope)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        (GoogleTasksSource::new(auth), script, secret)
    }

    fn source(script: Script) -> (GoogleTasksSource, Arc<Script>, String) {
        source_with(script, TASKS_SCOPE)
    }

    /// The API requests, without the token's.
    fn api(script: &Script) -> Vec<String> {
        script.paths().into_iter().filter(|path| !path.ends_with("/token")).collect()
    }

    const L: &str = "/tasks/v1/";

    #[test]
    fn what_google_tasks_can_do_and_where_its_tasks_open() {
        let all = capabilities();
        assert!(all.projects && all.subtasks && all.completed_today && all.edit_descriptions && all.choose_project_on_add);
        assert!(!all.labels && !all.priorities && !all.times_of_day && !all.repeating && !all.natural_language_add && !all.filters);
        assert_eq!(all.descriptions, Descriptions::Inline);
        assert_eq!(
            serde_json::to_value(&all).unwrap(),
            json!({
                "projects": true, "labels": false, "priorities": false, "timesOfDay": false, "repeating": false, "subtasks": true,
                "descriptions": "inline", "naturalLanguageAdd": false, "completedToday": true, "filters": false,
                "editDescriptions": true, "chooseProjectOnAdd": true, "moveTasks": true
            })
        );
        let (source, _, _) = source(Script::new());
        assert_eq!(source.kind(), SourceKind::GoogleTasks);
        assert_eq!(source.app_scheme(), None);
        assert_eq!(source.task_link("unknown", true).unwrap(), "https://tasks.google.com/");
        source.memo().index.insert("t1".into(), Known { list: "l".into(), parent: None, open: true, link: Some("https://tasks.google.com/task/t1".into()) });
        assert_eq!(source.task_link("t1", false).unwrap(), "https://tasks.google.com/task/t1");
        source.memo().index.insert("t2".into(), Known { list: "l".into(), parent: None, open: true, link: Some("https://evil.example.com/".into()) });
        assert_eq!(source.task_link("t2", false).unwrap(), "https://tasks.google.com/");
        assert!(crate::links::checked(&source.task_link("t1", false).unwrap(), source.app_scheme()).is_ok());
    }

    #[test]
    fn without_tasks_allowed_nothing_is_read_and_switching_to_it_is_refused() {
        let (source, script, secret) = source_with(Script::new(), &format!("{CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE}"));
        let not_allowed = "Google Tasks was not allowed when you signed in. Sign in with Google again and leave Tasks ticked.";
        assert_eq!(source.setup_needed().as_deref(), Some(not_allowed));
        assert_eq!(source.refuses_switch().as_deref(), Some(not_allowed));
        let setup = |result: Result<(), ApiError>| matches!(result, Err(ApiError::Setup(message)) if message == not_allowed);
        assert!(setup(run(source.check(&secret)).map(|_| ())));
        assert!(setup(run(source.sync(&secret, FULL_SYNC_TOKEN)).map(|_| ())));
        assert!(setup(run(source.apply(&secret, "*", &[Change::close("t1")])).map(|_| ())));
        assert!(setup(run(source.add(&secret, NewTask { text: "x".into(), due: None, project_id: None, ..NewTask::default() }, "key")).map(|_| ())));
        assert!(setup(run(source.completed_between(&secret, 0, 1)).map(|_| ())));
        assert!(script.sent().is_empty());
        assert!(matches!(run(source.filter(&secret, "today")), Err(ApiError::Rejected { status: 400, message }) if message == "Google Tasks has no filters."));
        assert_eq!(run(source.description(&secret, "t1")).unwrap(), None);
        // Allowed, or not signed in at all: nothing to set up first.
        let (allowed, _, _) = source_with(Script::new(), &every_scope());
        assert_eq!(allowed.setup_needed(), None);
        let lone = GoogleTasksSource::new(testing::auth(&Arc::new(MemoryStore::default()), &Arc::new(Script::new())));
        assert_eq!((lone.setup_needed(), lone.refuses_switch()), (None, None));
    }

    #[test]
    fn a_full_read_pages_through_every_list_and_the_next_read_asks_for_what_changed() {
        let script = Script::new()
            .on(Method::Get, "/tasks/v1/users/@me/lists", vec![lists(&[("l1", "My Tasks"), ("l2", "Work")])])
            .on(
                Method::Get,
                "/tasks/v1/lists/l1/tasks",
                vec![
                    page(vec![item("t1", "First"), child("t2", "Sub", "t1")], Some("p2")),
                    page(vec![item("t3", "Third")], None),
                    // The incremental read: one completed elsewhere, one deleted, one renamed.
                    dated(
                        page(
                            vec![
                                json!({ "id": "t1", "title": "First", "status": "completed", "completed": "2026-11-12T09:01:00.000Z" }),
                                json!({ "id": "t3", "title": "Third", "status": "needsAction", "deleted": true }),
                                item("t2", "Sub, renamed"),
                            ],
                            None,
                        ),
                        "Thu, 12 Nov 2026 09:05:00 GMT",
                    ),
                ],
            )
            .on(Method::Get, "/tasks/v1/lists/l2/tasks", vec![page(vec![item("w1", "Report")], None), page(vec![], None)]);
        let (source, script, secret) = source(script);
        let full = run(source.sync(&secret, FULL_SYNC_TOKEN)).unwrap();
        assert!(full.full_sync && !full.writes_only);
        let found: Vec<(&str, Option<&str>)> = full.tasks.iter().map(|task| (task.id.as_str(), task.project_id.as_deref())).collect();
        assert_eq!(found, [("t1", Some("l1")), ("t2", Some("l1")), ("t3", Some("l1")), ("w1", Some("l2"))]);
        assert_eq!(full.tasks[1].parent_id.as_deref(), Some("t1"));
        let projects: Vec<(&str, &str, bool)> = full.projects.iter().map(|project| (project.id.as_str(), project.name.as_str(), project.inbox_project)).collect();
        assert_eq!(projects, [("l1", "My Tasks", true), ("l2", "Work", false)]);
        assert!(full.labels.is_empty() && full.sections.is_empty() && full.filters.is_empty());
        let cursor = Cursor::parse(&full.sync_token).unwrap();
        // From when Google answered the first request, five seconds earlier.
        assert_eq!(cursor.since_ms, crate::notion::dates::http_date("Thu, 12 Nov 2026 09:00:00 GMT").unwrap());
        assert_eq!(
            api(&script),
            [
                "Get /tasks/v1/users/@me/lists?maxResults=100",
                &format!("Get {L}lists/l1/tasks?{OPEN_TASKS}"),
                &format!("Get {L}lists/l1/tasks?{OPEN_TASKS}&pageToken=p2"),
                &format!("Get {L}lists/l2/tasks?{OPEN_TASKS}"),
            ]
        );
        assert!(script.sent().iter().filter(|sent| sent.path.starts_with(L)).all(|sent| sent.bearer.as_deref() == Some("access-1")));

        let changes = run(source.sync(&secret, &full.sync_token)).unwrap();
        assert!(!changes.full_sync);
        let changed: Vec<(&str, bool, bool)> = changes.tasks.iter().map(|task| (task.id.as_str(), task.checked, task.is_deleted)).collect();
        assert_eq!(changed, [("t1", true, false), ("t3", false, true), ("t2", false, false)]);
        let sent = api(&script);
        assert_eq!(
            sent[4],
            format!("Get {L}lists/l1/tasks?maxResults=100&showCompleted=true&showHidden=true&showDeleted=true&updatedMin=2026-11-12T09%3A00%3A00Z")
        );
        assert!(sent[5].starts_with(&format!("Get {L}lists/l2/tasks?maxResults=100&showCompleted=true")));
        let next = Cursor::parse(&changes.sync_token).unwrap();
        assert_eq!((next.full_ms, next.since_ms), (cursor.full_ms, crate::notion::dates::http_date("Thu, 12 Nov 2026 09:04:55 GMT").unwrap()));

        // A cursor ten minutes old, or one that cannot be read, asks for everything.
        let old = Cursor { full_ms: now_ms() - FULL_EVERY_MS, since_ms: cursor.since_ms }.text();
        assert!(run(source.sync(&secret, &old)).unwrap().full_sync);
        assert!(run(source.sync(&secret, "notion1|full=1|since=2026-11-11T21:13:00Z")).unwrap().full_sync);
    }

    #[test]
    fn the_first_read_after_starting_is_a_full_one_whatever_the_cursor() {
        let script = Script::new().on(Method::Get, "/tasks/v1/users/@me/lists", vec![lists(&[("l1", "My Tasks")])]).on(Method::Get, "/tasks/v1/lists/l1/tasks", vec![page(vec![], None)]);
        let (source, _, secret) = source(script);
        let fresh = Cursor { full_ms: now_ms(), since_ms: now_ms() }.text();
        assert!(run(source.sync(&secret, &fresh)).unwrap().full_sync);
        assert!(!run(source.sync(&secret, &fresh)).unwrap().full_sync);
    }

    #[test]
    fn a_capped_incremental_read_or_a_gone_list_makes_the_next_read_a_full_one() {
        let many = |next: &str| page(vec![item("t1", "x")], Some(next));
        let two = || lists(&[("l1", "My Tasks"), ("l2", "Gone")]);
        let empty = || page(vec![], None);
        let script = Script::new()
            .on(Method::Get, "/tasks/v1/users/@me/lists", vec![two(), two(), lists(&[("l1", "My Tasks")])])
            .on(
                Method::Get,
                "/tasks/v1/lists/l1/tasks",
                vec![empty(), many("a"), many("b"), many("c"), many("d"), many("e"), many("f"), many("g"), many("h"), many("i"), many("j"), empty()],
            )
            .on(Method::Get, "/tasks/v1/lists/l2/tasks", vec![empty(), empty(), empty(), script::error(404, "notFound", "Task list not found.")]);
        let (source, script, secret) = source(script);
        let full = run(source.sync(&secret, FULL_SYNC_TOKEN)).unwrap();
        // Ten pages of changes and more to come: the next read is a full one.
        let capped = run(source.sync(&secret, &full.sync_token)).unwrap();
        assert!(!capped.full_sync);
        assert!(source.memo().full_needed);
        let again = run(source.sync(&secret, &capped.sync_token)).unwrap();
        assert!(again.full_sync);
        // A known list that answers 404 in an incremental read: everything is read again, without it.
        let without = run(source.sync(&secret, &again.sync_token)).unwrap();
        assert!(without.full_sync);
        assert_eq!(without.projects.len(), 1);
        assert_eq!(source.memo().lists, ["l1"]);
        assert!(api(&script).len() > 15);
    }

    fn known_task(source: &GoogleTasksSource, id: &str, list: &str, parent: Option<&str>) {
        source.memo().index.insert(id.into(), Known { list: list.into(), parent: parent.map(str::to_string), open: true, link: None });
    }

    #[test]
    fn closing_a_task_closes_its_open_subtasks_and_each_answer_is_in_the_delta() {
        let done = |id: &str, parent: Option<&str>| {
            let mut value = json!({ "id": id, "title": id, "status": "completed", "completed": "2026-11-12T09:00:00.000Z" });
            if let Some(parent) = parent {
                value["parent"] = json!(parent);
            }
            script::ok(value)
        };
        let script = Script::new()
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/p", vec![done("p", None)])
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/c1", vec![done("c1", Some("p"))])
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/g1", vec![script::error(503, "backendError", "Try later")]);
        let (source, script, secret) = source(script);
        known_task(&source, "p", "l1", None);
        known_task(&source, "c1", "l1", Some("p"));
        known_task(&source, "g1", "l1", Some("c1"));
        known_task(&source, "other", "l1", None);
        source.memo().index.insert("c2".into(), Known { list: "l1".into(), parent: Some("p".into()), open: false, link: None });
        let cursor = "gtasks1|full=1|since=2026-11-12T09:00:00Z";
        let (delta, refused) = run(source.apply(&secret, cursor, &[Change::close("p")])).unwrap();
        assert!(refused.is_empty());
        assert!(delta.writes_only && !delta.full_sync);
        assert_eq!(delta.sync_token, cursor);
        let answered: Vec<(&str, bool)> = delta.tasks.iter().map(|task| (task.id.as_str(), task.checked)).collect();
        assert_eq!(answered, [("p", true), ("c1", true)]);
        let mut sent = api(&script);
        sent[1..].sort();
        assert_eq!(sent, ["Patch /tasks/v1/lists/l1/tasks/p", "Patch /tasks/v1/lists/l1/tasks/c1", "Patch /tasks/v1/lists/l1/tasks/g1"]);
        assert!(script.sent().iter().filter(|each| each.method == Method::Patch).all(|each| each.json == Some(json!({ "status": "completed" }))));
    }

    #[test]
    fn restoring_a_task_reopens_the_subtasks_its_completion_closed() {
        let answer = |id: &str, status: &str| script::ok(json!({ "id": id, "title": id, "status": status }));
        let script = Script::new()
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/p", vec![answer("p", "completed"), answer("p", "needsAction"), answer("p", "needsAction")])
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/c1", vec![answer("c1", "completed"), answer("c1", "needsAction")])
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/c2", vec![script::error(503, "backendError", "Try later")]);
        let (source, script, secret) = source(script);
        known_task(&source, "p", "l1", None);
        known_task(&source, "c1", "l1", Some("p"));
        known_task(&source, "c2", "l1", Some("p"));
        // Closed earlier by hand: not reopened.
        source.memo().index.insert("c3".into(), Known { list: "l1".into(), parent: Some("p".into()), open: false, link: None });
        run(source.apply(&secret, "gtasks1|full=1|since=2026-11-12T09:00:00Z", &[Change::close("p")])).unwrap();
        let closed = api(&script).len();

        let (delta, refused) = run(source.apply(&secret, "gtasks1|full=1|since=2026-11-12T09:00:00Z", &[Change::uncomplete("p")])).unwrap();
        assert!(refused.is_empty());
        let answered: Vec<(&str, bool)> = delta.tasks.iter().map(|task| (task.id.as_str(), task.checked)).collect();
        // c1 was closed with it; c2 could not be, and c3 was closed before.
        assert_eq!(answered, [("p", false), ("c1", false)]);
        assert_eq!(api(&script)[closed..], ["Patch /tasks/v1/lists/l1/tasks/p", "Patch /tasks/v1/lists/l1/tasks/c1"]);
        let patches: Vec<_> = script.sent().into_iter().filter(|each| each.method == Method::Patch).collect();
        assert!(patches[patches.len() - 2..].iter().all(|each| each.json == Some(json!({ "status": "needsAction", "completed": null }))));

        // Taken back once: a second restore reopens only the task.
        run(source.apply(&secret, "gtasks1|full=1|since=2026-11-12T09:00:00Z", &[Change::uncomplete("p")])).unwrap();
        assert_eq!(api(&script).len(), closed + 3);
    }

    #[test]
    fn each_change_is_one_request_with_only_what_changes() {
        let answer = |id: &str| script::ok(item(id, "answered"));
        let script = Script::new()
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/t1", vec![answer("t1")])
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/t2", vec![answer("t2")])
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/t3", vec![answer("t3")])
            .on(Method::Post, "/tasks/v1/lists/l1/tasks/t4/move", vec![answer("t4")])
            .on(Method::Post, "/tasks/v1/lists/l1/tasks/t5/move", vec![script::error(400, "invalid", "Recurring tasks cannot be moved to another list.")])
            .on(Method::Patch, "/tasks/v1/lists/l1/tasks/t6", vec![script::error(404, "notFound", "Task not found.")]);
        let (source, script, secret) = source(script);
        for id in ["t1", "t2", "t3", "t4", "t5", "t6", "t7"] {
            known_task(&source, id, "l1", None);
        }
        known_task(&source, "t4-child", "l1", Some("t4"));
        let day = DueInput { date: "2026-11-13".into(), timezone: None, string: None, lang: None, is_recurring: false };
        let changes = [
            Change::update("t1", Some("Call"), Some("Ask about the bill"), None, Some(Some(&day))).unwrap(),
            Change::update("t2", None, None, None, Some(None)).unwrap(),
            Change::uncomplete("t3"),
            Change::move_to_project("t4", "l2"),
            Change::move_to_project("t5", "l2"),
            Change::update("t6", Some("Gone"), None, None, None).unwrap(),
            Change::update("t7", None, None, Some(4), None).unwrap(),
            Change::update("t7", Some(&"x".repeat(1_025)), None, None, None).unwrap(),
            Change::update("t7", None, Some(&"x".repeat(8_193)), None, None).unwrap(),
        ];
        let (delta, refused) = run(source.apply(&secret, "*", &changes)).unwrap();
        let answered: Vec<(&str, Option<&str>)> = delta.tasks.iter().map(|task| (task.id.as_str(), task.project_id.as_deref())).collect();
        assert_eq!(answered, [("t1", Some("l1")), ("t2", Some("l1")), ("t3", Some("l1")), ("t4", Some("l2"))]);
        assert_eq!(refused.len(), 5);
        assert_eq!(refused[changes[4].id()], "Recurring tasks cannot be moved to another list.");
        assert_eq!(refused[changes[5].id()], GONE);
        assert!(!refused.made_here(changes[4].id()) && !refused.made_here(changes[5].id()));
        assert_eq!(refused[changes[6].id()], NO_PRIORITIES);
        assert_eq!(refused[changes[7].id()], "Google Tasks keeps names up to 1024 characters.");
        assert_eq!(refused[changes[8].id()], "Google Tasks keeps notes up to 8192 characters.");
        assert!(refused.made_here(changes[6].id()) && refused.made_here(changes[7].id()) && refused.made_here(changes[8].id()));

        let sent: Vec<_> = script.sent().into_iter().filter(|sent| sent.path.starts_with(L)).collect();
        let bodies: Vec<(String, Option<Value>)> = sent.iter().map(|sent| (format!("{:?} {}", sent.method, sent.path), sent.json.clone())).collect();
        assert_eq!(
            bodies,
            [
                ("Patch /tasks/v1/lists/l1/tasks/t1".to_string(), Some(json!({ "title": "Call", "notes": "Ask about the bill", "due": "2026-11-13T00:00:00.000Z" }))),
                ("Patch /tasks/v1/lists/l1/tasks/t2".to_string(), Some(json!({ "due": null }))),
                ("Patch /tasks/v1/lists/l1/tasks/t3".to_string(), Some(json!({ "status": "needsAction", "completed": null }))),
                ("Post /tasks/v1/lists/l1/tasks/t4/move?destinationTasklist=l2".to_string(), Some(json!({}))),
                ("Post /tasks/v1/lists/l1/tasks/t5/move?destinationTasklist=l2".to_string(), Some(json!({}))),
                ("Patch /tasks/v1/lists/l1/tasks/t6".to_string(), Some(json!({ "title": "Gone" }))),
            ]
        );
        // The moved task's subtask is in the new list now; the gone one is forgotten.
        let memo = source.memo();
        assert_eq!(memo.index["t4-child"].list, "l2");
        assert!(!memo.index.contains_key("t6"));
    }

    #[test]
    fn a_task_not_in_the_index_is_looked_for_in_each_list_and_a_failure_stops_the_batch() {
        let script = Script::new()
            .on(Method::Get, "/tasks/v1/users/@me/lists", vec![lists(&[("l1", "My Tasks"), ("l2", "Work")])])
            .on(Method::Get, "/tasks/v1/lists/l1/tasks/t9", vec![script::error(404, "notFound", "Not Found")])
            .on(Method::Get, "/tasks/v1/lists/l2/tasks/t9", vec![script::ok(json!({ "id": "t9", "title": "Late", "status": "completed" }))])
            .on(Method::Get, "/tasks/v1/lists/l1/tasks/zz", vec![script::error(404, "notFound", "Not Found")])
            .on(Method::Get, "/tasks/v1/lists/l2/tasks/zz", vec![script::error(404, "notFound", "Not Found")])
            .on(Method::Patch, "/tasks/v1/lists/l2/tasks/t9", vec![script::ok(item("t9", "Late"))])
            .on_results(Method::Patch, "/tasks/v1/lists/l2/tasks/t8", vec![Err("no connection".into())]);
        let (source, script, secret) = source(script);
        let changes = [Change::uncomplete("t9"), Change::close("zz"), Change::close("../users")];
        let (delta, refused) = run(source.apply(&secret, "*", &changes)).unwrap();
        assert_eq!(delta.tasks.len(), 1);
        assert_eq!(delta.tasks[0].project_id.as_deref(), Some("l2"));
        assert_eq!(refused.len(), 2);
        assert_eq!(refused[changes[1].id()], GONE);
        assert!(refused.made_here(changes[1].id()));
        // An id with a slash stays one segment of the address, and is not found either.
        assert_eq!(refused[changes[2].id()], GONE);
        assert!(api(&script).iter().any(|path| path == "Get /tasks/v1/lists/l1/tasks/..%2Fusers"));

        // A request that does not complete stops the batch: none counts as made, and the rest is not sent.
        known_task(&source, "t8", "l2", None);
        let stopped = run(source.apply(&secret, "*", &[Change::close("t8"), Change::close("t9")]));
        assert!(matches!(stopped, Err(ApiError::Network(reason)) if reason == "no connection"));
        assert_eq!(api(&script).iter().filter(|path| *path == "Patch /tasks/v1/lists/l2/tasks/t9").count(), 1);
    }

    #[test]
    fn adding_goes_to_the_chosen_list_or_google_s_default_one() {
        let made = |list: &str| {
            let mut value = item("n1", "Buy milk");
            value["selfLink"] = json!(format!("https://www.googleapis.com/tasks/v1/lists/{list}/tasks/n1"));
            value["due"] = json!("2026-11-13T00:00:00.000Z");
            script::ok(value)
        };
        let script = Script::new()
            .on(Method::Post, "/tasks/v1/lists/l2/tasks", vec![made("l2")])
            .on(Method::Post, "/tasks/v1/lists/@default/tasks", vec![made("l1"), script::ok(item("n2", "No link"))]);
        let (source, script, secret) = source(script);
        let day = DueInput { date: "2026-11-13".into(), timezone: None, string: None, lang: None, is_recurring: false };
        let added = run(source.add(&secret, NewTask { text: " Buy milk ".into(), due: Some(day), project_id: Some("l2".into()), ..NewTask::default() }, "key")).unwrap().unwrap();
        assert_eq!((added.id.as_str(), added.project_id.as_deref(), added.due.as_ref().map(|due| due.date.as_str())), ("n1", Some("l2"), Some("2026-11-13")));
        let to_default = run(source.add(&secret, NewTask { text: "Buy milk".into(), due: None, project_id: None, ..NewTask::default() }, "key")).unwrap().unwrap();
        assert_eq!(to_default.project_id.as_deref(), Some("l1"));
        // No link and no list known: the task is added, but cannot be placed.
        assert_eq!(run(source.add(&secret, NewTask { text: "No link".into(), due: None, project_id: None, ..NewTask::default() }, "key")).unwrap(), None);
        let sent: Vec<_> = script.sent().into_iter().filter(|sent| sent.method == Method::Post && sent.path.starts_with(L)).collect();
        assert_eq!(sent[0].json, Some(json!({ "title": "Buy milk", "due": "2026-11-13T00:00:00.000Z" })));
        assert_eq!(sent[1].path, "/tasks/v1/lists/@default/tasks");
        assert_eq!(sent[1].json, Some(json!({ "title": "Buy milk" })));
        assert!(matches!(run(source.add(&secret, NewTask { text: "x".repeat(1_025), due: None, project_id: None, ..NewTask::default() }, "key")), Err(ApiError::Rejected { status: 400, .. })));
        // The task added lately is known to the index, for its link.
        assert_eq!(source.task_link("n1", false).unwrap(), "https://tasks.google.com/task/n1");
    }

    #[test]
    fn a_priority_and_labels_are_left_out_of_what_google_tasks_is_sent() {
        let script = Script::new().on(Method::Post, "/tasks/v1/lists/@default/tasks", vec![script::ok(item("n1", "Buy milk")), script::ok(item("n2", "Buy milk"))]);
        let (source, script, secret) = source(script);
        let _ = run(source.add(&secret, NewTask { text: "Buy milk".into(), ..NewTask::default() }, "key"));
        let _ = run(source.add(&secret, NewTask { text: "Buy milk".into(), priority: Some(4), labels: vec!["home".into()], ..NewTask::default() }, "key"));
        let sent: Vec<_> = script.sent().into_iter().filter(|sent| sent.method == Method::Post && sent.path.starts_with(L)).collect();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].json, Some(json!({ "title": "Buy milk" })));
        assert_eq!(sent[1].json, sent[0].json);
    }

    #[test]
    fn a_lost_add_is_looked_for_in_its_list_among_the_tasks_updated_since() {
        let updated = |mut value: Value, at: &str, list: &str| {
            value["updated"] = json!(at);
            value["selfLink"] = json!(format!("https://www.googleapis.com/tasks/v1/lists/{list}/tasks/{}", value["id"].as_str().unwrap()));
            value
        };
        let script = Script::new()
            .on(
                Method::Get,
                "/tasks/v1/lists/l2/tasks",
                vec![
                    page(vec![updated(item("n-known", "Buy milk"), "2026-11-12T09:45:00.000Z", "l2"), updated(item("n-old", "Buy milk"), "2026-11-12T09:41:10.000Z", "l2")], Some("p2")),
                    page(vec![updated(item("n-lost", "Buy milk"), "2026-11-12T09:42:00.000Z", "l2")], None),
                    script::error(404, "notFound", "Task list not found."),
                    script::error(503, "backendError", "Try later"),
                ],
            )
            .on(Method::Get, "/tasks/v1/lists/@default/tasks", vec![page(vec![updated(item("n-mine", "Buy milk"), "2026-11-12T09:42:00.000Z", "l1")], None), page(vec![], None)]);
        let (source, script, secret) = source(script);
        let since = crate::source::model::parse_instant("2026-11-12T09:41:30Z").unwrap();
        let known: HashSet<String> = ["n-known".to_string()].into();
        let to_l2 = NewTask { text: " Buy milk ".into(), due: None, project_id: Some("l2".into()), ..NewTask::default() };

        // The one updated last that is not known, over two pages; kept in the index for its link.
        let found = run(source.find_added(&secret, &to_l2, since, &known)).unwrap().unwrap();
        assert_eq!((found.id.as_str(), found.content.as_str(), found.project_id.as_deref()), ("n-lost", "Buy milk", Some("l2")));
        assert_eq!(source.task_link("n-lost", false).unwrap(), "https://tasks.google.com/task/n-lost");
        let query = "maxResults=100&showCompleted=true&showHidden=true&showDeleted=false&updatedMin=2026-11-12T09%3A41%3A00Z";
        assert_eq!(api(&script), [format!("Get {L}lists/l2/tasks?{query}"), format!("Get {L}lists/l2/tasks?{query}&pageToken=p2")]);
        // The list is gone: nothing can have been made in it. Google unavailable: tried again later.
        assert_eq!(run(source.find_added(&secret, &to_l2, since, &known)).unwrap(), None);
        assert!(matches!(run(source.find_added(&secret, &to_l2, since, &known)), Err(ApiError::Server(_))));

        // No list named: Google's default one, as the add does, and the list from the task's own link.
        let to_default = NewTask { text: "Buy milk".into(), due: None, project_id: Some("  ".into()), ..NewTask::default() };
        let found = run(source.find_added(&secret, &to_default, since, &HashSet::new())).unwrap().unwrap();
        assert_eq!((found.id.as_str(), found.project_id.as_deref()), ("n-mine", Some("l1")));
        assert_eq!(api(&script).last().unwrap(), &format!("Get {L}lists/@default/tasks?{query}"));
        assert_eq!(run(source.find_added(&secret, &to_default, since, &HashSet::new())).unwrap(), None);

        // An add refused before it is sent made nothing: nothing is asked.
        let asked = api(&script).len();
        for refused in [NewTask { text: "Buy milk".into(), due: None, project_id: Some("a list".into()), ..NewTask::default() }, NewTask { text: "x".repeat(1_025), due: None, project_id: None, ..NewTask::default() }] {
            assert_eq!(run(source.find_added(&secret, &refused, since, &HashSet::new())).unwrap(), None);
        }
        assert_eq!(api(&script).len(), asked);
    }

    #[test]
    fn looking_for_a_lost_add_needs_tasks_allowed_and_a_connection() {
        let task = NewTask { text: "Buy milk".into(), due: None, project_id: None, ..NewTask::default() };
        let (calendar_only, script, secret) = source_with(Script::new(), CALENDAR_LIST_SCOPE);
        assert!(matches!(run(calendar_only.find_added(&secret, &task, 0, &HashSet::new())), Err(ApiError::Setup(_))));
        assert!(script.sent().is_empty());
        let (offline, _, secret) = source(Script::new().on_results(Method::Get, "/tasks/v1/lists/@default/tasks", vec![Err("no connection".into())]));
        assert!(matches!(run(offline.find_added(&secret, &task, 0, &HashSet::new())), Err(ApiError::Network(reason)) if reason == "no connection"));
    }

    #[test]
    fn completed_tasks_are_read_per_list_in_the_window_and_kept_for_taking_back() {
        let finished = |id: &str, at: &str| json!({ "id": id, "title": id, "status": "completed", "completed": at, "hidden": true });
        let script = Script::new()
            .on(Method::Get, "/tasks/v1/users/@me/lists", vec![lists(&[("l1", "My Tasks"), ("l2", "Work")])])
            .on(
                Method::Get,
                "/tasks/v1/lists/l1/tasks",
                vec![page(vec![finished("d1", "2026-11-12T08:00:00.000Z"), finished("late", "2026-11-13T08:00:00.000Z"), item("open", "Open")], None)],
            )
            .on(Method::Get, "/tasks/v1/lists/l2/tasks", vec![script::error(404, "notFound", "Task list not found.")]);
        let (source, script, secret) = source(script);
        let since = crate::source::model::parse_instant("2026-11-12T00:00:00Z").unwrap();
        let until = crate::source::model::parse_instant("2026-11-13T00:00:00Z").unwrap();
        let done = run(source.completed_between(&secret, since, until)).unwrap();
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].task.id, "d1");
        assert_eq!(done[0].completed_at, crate::source::model::parse_instant("2026-11-12T08:00:00Z"));
        assert_eq!(
            api(&script)[1],
            "Get /tasks/v1/lists/l1/tasks?showCompleted=true&showHidden=true&completedMin=2026-11-12T00%3A00%3A00Z&completedMax=2026-11-13T00%3A00%3A00Z&maxResults=100"
        );
        // Taking one back needs its list, which is known now; and the first read is still a full one.
        assert_eq!(source.memo().index["d1"].list, "l1");
        assert!(source.memo().full_needed);
    }

    #[test]
    fn signing_out_revokes_then_forgets_the_sign_in_and_keeps_the_client() {
        let script = Arc::new(Script::new().on_results(Method::Post, "/revoke", vec![Ok(script::ok(json!({}))), Err("no connection".into())]));
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let source = GoogleTasksSource::new(auth.clone());
        known_task(&source, "t1", "l1", None);
        let secret = auth.sign_in_secret().unwrap();
        assert_eq!(run(source.forget_account(Some(&secret))).unwrap(), None);
        assert_eq!(script.sent()[0].form("token"), Some("refresh-1"));
        assert!(store.secret(sign_in_entry(true)).is_none());
        assert!(store.secret(client_entry(true)).is_some());
        assert!(source.memo().index.is_empty() && source.memo().full_needed);
        assert!(!auth.status().signed_in);

        // Google cannot be reached: signed out here all the same, with a note.
        store.put(sign_in_entry(true), &testing::entry("refresh-2", TASKS_SCOPE));
        let auth = testing::auth(&store, &script);
        let source = GoogleTasksSource::new(auth.clone());
        assert_eq!(run(source.forget_account(None)).unwrap().as_deref(), Some(REVOKE_FAILED));
        assert!(store.secret(sign_in_entry(true)).is_none());
        assert_eq!(script.sent()[1].form("token"), Some("refresh-2"));
        // Not signed in at all: nothing to revoke, and nothing fails.
        assert_eq!(run(source.forget_account(None)).unwrap(), None);
        assert_eq!(script.sent().len(), 2);

        // The entry cannot be removed: an error, and the sign-in stands, at Google too.
        store.put(sign_in_entry(true), &testing::entry("refresh-3", TASKS_SCOPE));
        store.stick(sign_in_entry(true));
        let auth = testing::auth(&store, &script);
        let source = GoogleTasksSource::new(auth.clone());
        assert!(run(source.forget_account(None)).is_err());
        assert_eq!(script.sent().len(), 2, "nothing revoked");
        assert!(store.secret(sign_in_entry(true)).is_some());
        assert!(auth.status().signed_in);
    }

    #[test]
    fn google_signing_tickpane_out_is_unauthorized_for_the_engine() {
        let script = Script::new().on(Method::Post, "/token", vec![script::oauth(400, "invalid_grant")]);
        let script = Arc::new(script);
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let source = GoogleTasksSource::new(auth.clone());
        let secret = auth.sign_in_secret().unwrap();
        assert!(matches!(run(source.sync(&secret, FULL_SYNC_TOKEN)), Err(ApiError::Unauthorized)));
        assert_eq!(ApiError::Unauthorized.describe(SourceKind::GoogleTasks), crate::google::GOOGLE_SIGNED_OUT);
        assert_eq!(auth.status().problem.as_deref(), Some(crate::google::GOOGLE_SIGNED_OUT));
        // A client Google refuses is something to fix in Settings.
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::oauth(401, "invalid_client")]));
        let source = GoogleTasksSource::new(testing::auth(&store, &script));
        assert!(matches!(run(source.sync(&secret, FULL_SYNC_TOKEN)), Err(ApiError::Setup(message)) if message == crate::google::CLIENT_REFUSED));
    }
}
