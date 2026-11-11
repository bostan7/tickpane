//! Todoist API v1: the objects this app reads, the changes it sends, and a small HTTP client.
//!
//! Field names follow the API (snake_case), so the same structs serve the
//! wire, the on-disk cache and the page.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use reqwest::header::RETRY_AFTER;
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

const API_BASE: &str = "https://api.todoist.com";
/// Where a task opens in the web app: this, then the task's id. The form
/// Todoist's own SDK falls back to (`getTaskUrl` in `@doist/todoist-sdk`).
const WEB_TASK_BASE: &str = "https://app.todoist.com/app/task/";
/// The scheme the Todoist desktop app registers with Windows, when installed.
pub const APP_SCHEME: &str = "todoist";
const RESOURCE_TYPES: [&str; 5] = ["items", "projects", "sections", "labels", "filters"];
/// Passing this as the sync token asks for everything.
pub const FULL_SYNC_TOKEN: &str = "*";
const FILTER_PAGE_SIZE: &str = "200";
/// Stop paging a filter after this many pages (2,000 tasks).
const MAX_FILTER_PAGES: usize = 10;
const COMPLETED_PAGE_SIZE: &str = "200";
/// Stop paging the completed tasks after this many pages (1,000 tasks).
const MAX_COMPLETED_PAGES: usize = 5;

/// An open task ("item" in the Sync API).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub content: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub description: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub section_id: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub child_order: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub day_order: i64,
    /// 1 (normal) to 4 (urgent). The apps show 4 as "P1".
    #[serde(default = "normal_priority", deserialize_with = "priority")]
    pub priority: u8,
    #[serde(default, deserialize_with = "lenient")]
    pub due: Option<Due>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub labels: Vec<String>,
    /// Completed. Completed and deleted tasks are dropped from the snapshot.
    #[serde(default, deserialize_with = "null_as_default")]
    pub checked: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Due {
    /// `YYYY-MM-DD`, or a date-time when the task has a time of day.
    pub date: String,
    #[serde(default)]
    pub datetime: Option<String>,
    /// Set when the time is fixed to a time zone rather than "floating".
    #[serde(default)]
    pub timezone: Option<String>,
    /// The text the date was entered as, such as "every monday".
    #[serde(default, deserialize_with = "null_as_default")]
    pub string: String,
    /// The language `string` is in. Todoist needs it to work out a repeating task's next date.
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_recurring: bool,
}

/// A due date to give a task, in the shape the sync endpoint takes. Todoist
/// fills in whatever is left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DueInput {
    /// `YYYY-MM-DD` for a whole day, `YYYY-MM-DDTHH:MM:SS` for a wall-clock
    /// time, or the same ending in `Z` for a fixed instant in UTC.
    pub date: String,
    /// Kept when the time is fixed to a time zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// For a repeating task: the rule as it was typed. Sent back with `lang` and
    /// `is_recurring`, so that moving one occurrence does not stop the repeating.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default, deserialize_with = "null_as_default", skip_serializing_if = "is_false")]
    pub is_recurring: bool,
}

impl DueInput {
    /// The due date a task had, in the shape that gives it back to the task
    /// as it was: a repeating task goes on repeating.
    pub fn from_due(due: &Due) -> DueInput {
        DueInput {
            date: due.date.clone(),
            timezone: due.timezone.clone(),
            string: Some(due.string.clone()).filter(|string| !string.is_empty()),
            lang: due.lang.clone(),
            is_recurring: due.is_recurring,
        }
    }

    /// The due date as it will read once Todoist has accepted it; close enough to show until then.
    pub fn preview(&self) -> Due {
        Due {
            date: self.date.clone(),
            datetime: None,
            timezone: self.timezone.clone(),
            string: self.string.clone().unwrap_or_else(|| self.date.clone()),
            lang: self.lang.clone(),
            is_recurring: self.is_recurring,
        }
    }
}

/// One change for the sync endpoint to carry out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Command {
    #[serde(rename = "type")]
    kind: &'static str,
    /// Todoist carries out a command with a given id only once, so sending it again is safe.
    uuid: String,
    args: Value,
}

impl Command {
    fn new(kind: &'static str, args: Value) -> Command {
        Command { kind, uuid: Uuid::new_v4().to_string(), args }
    }

    pub fn id(&self) -> &str {
        &self.uuid
    }

    /// Completes a task the way the Todoist apps do: a repeating task moves to
    /// its next date instead.
    pub fn close(task_id: &str) -> Command {
        Command::new("item_close", json!({ "id": task_id }))
    }

    /// Changes the given fields of a task and leaves the rest alone. For `due`,
    /// `Some(None)` removes the date. Returns `None` when there is nothing to change.
    pub fn update(
        task_id: &str,
        content: Option<&str>,
        priority: Option<u8>,
        due: Option<Option<&DueInput>>,
    ) -> Option<Command> {
        let mut args = Map::new();
        if let Some(content) = content {
            args.insert("content".into(), json!(content));
        }
        if let Some(priority) = priority {
            args.insert("priority".into(), json!(priority.clamp(1, 4)));
        }
        if let Some(due) = due {
            args.insert("due".into(), json!(due));
        }
        if args.is_empty() {
            return None;
        }
        args.insert("id".into(), json!(task_id));
        Some(Command::new("item_update", Value::Object(args)))
    }

    /// Makes the task the last top-level task of another project.
    pub fn move_to_project(task_id: &str, project_id: &str) -> Command {
        Command::new("item_move", json!({ "id": task_id, "project_id": project_id }))
    }

    /// Brings a completed task back, and the tasks it is under with it. It
    /// comes back last among the open tasks of its parent or project.
    pub fn uncomplete(task_id: &str) -> Command {
        Command::new("item_uncomplete", json!({ "id": task_id }))
    }

    /// Takes back the completion of a repeating task: it goes back to `due`,
    /// the date that was done, the way "Undo" does in Todoist's apps
    /// (`item_update_date_complete` with `is_forward` off).
    pub fn uncomplete_occurrence(task_id: &str, due: &DueInput) -> Command {
        Command::new("item_update_date_complete", json!({ "id": task_id, "due": due, "is_forward": false }))
    }
}

/// The moment a due date names, as the page reads it: its date and time when
/// Todoist gives them apart, otherwise its date, which then holds the time if
/// there is one. What tells one occurrence of a repeating task from the next.
pub fn moment_of(due: &Due) -> &str {
    due.datetime.as_deref().filter(|datetime| !datetime.is_empty()).unwrap_or(&due.date)
}

/// A task as Todoist's list of completed tasks describes it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CompletedTask {
    #[serde(flatten)]
    pub task: Task,
    /// When it was completed, in Unix milliseconds; `None` if that could not be read.
    #[serde(default, deserialize_with = "instant")]
    pub completed_at: Option<u64>,
}

#[derive(Deserialize)]
struct CompletedPage {
    #[serde(default, deserialize_with = "null_as_default")]
    items: Vec<Value>,
    #[serde(default)]
    next_cursor: Option<String>,
}

/// The commands Todoist refused, by command id, each with the reason it gave.
/// A command that is not in here took effect.
pub type Refusals = HashMap<String, String>;

/// Where a task opens: in the Todoist desktop app when it is installed, which
/// Todoist's own link library reads as `todoist://task?id=…`, otherwise in
/// the web app. The error is a message for the user.
pub fn task_link(id: &str, app_installed: bool) -> Result<String, String> {
    if !is_id(id) {
        return Err("That is not a Todoist task.".to_string());
    }
    Ok(if app_installed { format!("{APP_SCHEME}://task?id={id}") } else { format!("{WEB_TASK_BASE}{id}") })
}

/// Todoist's ids are letters and digits, older ones digits only; nothing that
/// could change the address an id is put into.
pub fn is_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.chars().all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-')
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    /// A Todoist colour name such as `berry_red`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub color: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub child_order: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub inbox_project: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_archived: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub section_order: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_archived: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub color: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

/// A filter the user saved in Todoist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedFilter {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub query: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub item_order: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

/// What one call to the sync endpoint returned: everything on a full sync,
/// otherwise only what changed since the previous token.
#[derive(Debug, Default)]
pub struct SyncDelta {
    pub sync_token: String,
    pub full_sync: bool,
    pub tasks: Vec<Task>,
    pub projects: Vec<Project>,
    pub sections: Vec<Section>,
    pub labels: Vec<Label>,
    pub filters: Vec<SavedFilter>,
}

#[derive(Deserialize)]
struct RawSync {
    /// Empty when Todoist sends none, which makes the next sync a full one.
    #[serde(default, deserialize_with = "null_as_default")]
    sync_token: String,
    /// How each command sent along fared, by command id: `"ok"` or an error object.
    #[serde(default, deserialize_with = "null_as_default")]
    sync_status: HashMap<String, Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    full_sync: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    items: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    projects: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    sections: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    labels: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    filters: Vec<Value>,
}

impl From<RawSync> for SyncDelta {
    fn from(raw: RawSync) -> Self {
        SyncDelta {
            sync_token: raw.sync_token,
            full_sync: raw.full_sync,
            tasks: lenient_list(raw.items, "tasks"),
            projects: lenient_list(raw.projects, "projects"),
            sections: lenient_list(raw.sections, "sections"),
            labels: lenient_list(raw.labels, "labels"),
            filters: lenient_list(raw.filters, "filters"),
        }
    }
}

#[derive(Deserialize)]
struct FilterPage {
    #[serde(default, deserialize_with = "null_as_default")]
    results: Vec<Value>,
    #[serde(default)]
    next_cursor: Option<String>,
}

#[derive(Debug)]
pub enum ApiError {
    /// The token was rejected.
    Unauthorized,
    /// Too many requests; the number is how many seconds Todoist asked us to wait.
    RateLimited(Option<u64>),
    /// Todoist understood the request and refused it, for example an invalid filter.
    Rejected { status: u16, message: String },
    /// Todoist failed, or answered with something unreadable.
    Server(String),
    /// The request never completed: no connection, DNS, TLS, timeout.
    Network(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::Unauthorized => write!(f, "Todoist did not accept the API token"),
            ApiError::RateLimited(_) => write!(f, "Todoist is limiting requests; trying again shortly"),
            ApiError::Rejected { status, message } => write!(f, "Todoist refused the request ({status}): {message}"),
            ApiError::Server(message) => write!(f, "Todoist had a problem: {message}"),
            ApiError::Network(message) => write!(f, "could not reach Todoist: {message}"),
        }
    }
}

pub struct Client {
    http: reqwest::Client,
    base: String,
}

impl Client {
    pub fn new() -> Result<Client, String> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Tickpane/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| format!("could not set up networking: {error}"))?;
        Ok(Client { http, base: mock_base().unwrap_or_else(|| API_BASE.to_string()) })
    }

    /// One sync request. `sync_token` is `FULL_SYNC_TOKEN` or the token from the previous response.
    pub async fn sync(&self, token: &str, sync_token: &str) -> Result<SyncDelta, ApiError> {
        self.sync_with(token, sync_token, &[]).await.map(|(delta, _)| delta)
    }

    /// Carries out `commands` and syncs in the same request, so the answer
    /// already includes what they changed.
    pub async fn sync_with(
        &self,
        token: &str,
        sync_token: &str,
        commands: &[Command],
    ) -> Result<(SyncDelta, Refusals), ApiError> {
        let mut body = json!({ "sync_token": sync_token, "resource_types": RESOURCE_TYPES });
        if !commands.is_empty() {
            body["commands"] = json!(commands);
        }
        let response = self.http.post(self.url("sync")).bearer_auth(token).json(&body).send().await.map_err(network)?;
        let raw: RawSync = read(response, true).await?;
        let refused = refusals(commands, &raw.sync_status);
        Ok((raw.into(), refused))
    }

    /// Carries out `commands` and reads nothing back. For when the app is closing
    /// and only the sending matters.
    pub async fn send(&self, token: &str, commands: &[Command]) -> Result<Refusals, ApiError> {
        let body = json!({ "commands": commands });
        let response = self.http.post(self.url("sync")).bearer_auth(token).json(&body).send().await.map_err(network)?;
        let raw: RawSync = read(response, true).await?;
        Ok(refusals(commands, &raw.sync_status))
    }

    /// Adds a task from one line of text, read the way Todoist's own Quick Add
    /// reads it ("Call dentist tomorrow 9am #Personal p1 @phone"). `None` means
    /// the task was added but Todoist's description of it could not be read.
    pub async fn quick_add(&self, token: &str, text: &str) -> Result<Option<Task>, ApiError> {
        let body = json!({ "text": text });
        let response = self.http.post(self.url("tasks/quick")).bearer_auth(token).json(&body).send().await.map_err(network)?;
        // A 403 here can be a plan limit rather than a bad token.
        let response = check(response, false).await?;
        let added = response.text().await.unwrap_or_default();
        Ok(serde_json::from_str(&added).ok())
    }

    /// Open tasks matching a Todoist filter query, in the order Todoist returns them.
    pub async fn tasks_by_filter(&self, token: &str, query: &str) -> Result<Vec<Task>, ApiError> {
        let mut tasks = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_FILTER_PAGES {
            let mut request = self
                .http
                .get(self.url("tasks/filter"))
                .bearer_auth(token)
                .query(&[("query", query), ("limit", FILTER_PAGE_SIZE)]);
            if let Some(cursor) = &cursor {
                request = request.query(&[("cursor", cursor.as_str())]);
            }
            // A 403 here can be a plan restriction rather than a bad token.
            let page: FilterPage = read(request.send().await.map_err(network)?, false).await?;
            tasks.extend(lenient_list::<Task>(page.results, "filtered tasks"));
            match page.next_cursor {
                Some(next) if !next.is_empty() => cursor = Some(next),
                _ => break,
            }
        }
        Ok(tasks)
    }

    /// The tasks completed from `since` (included) to `until` (left out), both
    /// in Unix milliseconds, from every project of the account.
    pub async fn completed_between(&self, token: &str, since: u64, until: u64) -> Result<Vec<CompletedTask>, ApiError> {
        let (since, until) = (format_instant(since), format_instant(until));
        let mut tasks = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_COMPLETED_PAGES {
            let mut request = self
                .http
                .get(self.url("tasks/completed/by_completion_date"))
                .bearer_auth(token)
                .query(&[("since", since.as_str()), ("until", until.as_str()), ("limit", COMPLETED_PAGE_SIZE)]);
            if let Some(cursor) = &cursor {
                request = request.query(&[("cursor", cursor.as_str())]);
            }
            // A 403 here can be the plan rather than the token.
            let page: CompletedPage = read(request.send().await.map_err(network)?, false).await?;
            tasks.extend(lenient_list::<CompletedTask>(page.items, "completed tasks"));
            match page.next_cursor {
                Some(next) if !next.is_empty() => cursor = Some(next),
                _ => break,
            }
        }
        Ok(tasks)
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1/{path}", self.base)
    }
}

/// Debug builds can be pointed at a local stand-in for the API with
/// `TICKPANE_API_BASE`. Release builds always talk to Todoist.
pub fn uses_mock_api() -> bool {
    mock_base().is_some()
}

/// The stand-in's address: `TICKPANE_API_BASE` when the program starts, or
/// `TICKPANE_BUILT_IN_API_BASE` when it was built, which comes first. The
/// installer's test build has it built in (tools/installer-tests.ps1), so the
/// copy it installs keeps to the stand-in however it is started: from the
/// installer's last page, a shortcut or Windows at sign-in, none of which
/// pass the variable on.
fn mock_base() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let built_in = option_env!("TICKPANE_BUILT_IN_API_BASE").filter(|base| !base.trim().is_empty()).map(str::to_string);
    built_in
        .or_else(|| std::env::var("TICKPANE_API_BASE").ok())
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
}

async fn read<T: DeserializeOwned>(response: reqwest::Response, forbidden_means_bad_token: bool) -> Result<T, ApiError> {
    let response = check(response, forbidden_means_bad_token).await?;
    response.json::<T>().await.map_err(|error| ApiError::Server(format!("its answer could not be read ({error})")))
}

/// Turns every answer that is not a success into the matching error.
async fn check(response: reqwest::Response, forbidden_means_bad_token: bool) -> Result<reqwest::Response, ApiError> {
    let status = response.status();
    if status == StatusCode::UNAUTHORIZED || (forbidden_means_bad_token && status == StatusCode::FORBIDDEN) {
        return Err(ApiError::Unauthorized);
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        let wait = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok());
        return Err(ApiError::RateLimited(wait));
    }
    if status.is_server_error() {
        return Err(ApiError::Server(format!("it answered {status}")));
    }
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(ApiError::Rejected { status: status.as_u16(), message: error_message(&body) });
    }
    Ok(response)
}

/// Picks out the commands that did not take effect. A command Todoist says
/// nothing about is not assumed to have worked.
fn refusals(commands: &[Command], statuses: &HashMap<String, Value>) -> Refusals {
    let mut refused = Refusals::new();
    for command in commands {
        let reason = match statuses.get(&command.uuid) {
            Some(Value::String(status)) if status == "ok" => continue,
            Some(status) => status.get("error").and_then(Value::as_str).unwrap_or("no reason given").to_string(),
            None => "Todoist did not confirm it".to_string(),
        };
        refused.insert(command.uuid.clone(), reason);
    }
    refused
}

/// Todoist reports errors as JSON with an `error` text; fall back to the raw body.
fn error_message(body: &str) -> String {
    let from_json = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_owned));
    let text = from_json.unwrap_or_else(|| body.trim().to_owned());
    if text.is_empty() {
        "no details given".to_string()
    } else {
        text.chars().take(200).collect()
    }
}

fn network(error: reqwest::Error) -> ApiError {
    let message = if error.is_timeout() {
        "the request timed out".to_string()
    } else if error.is_connect() {
        "no connection".to_string()
    } else {
        error.without_url().to_string()
    };
    ApiError::Network(message)
}

/// Keeps the objects that parse and drops the rest, so one odd object cannot block a whole sync.
fn lenient_list<T: DeserializeOwned>(values: Vec<Value>, what: &str) -> Vec<T> {
    let total = values.len();
    let parsed: Vec<T> = values.into_iter().filter_map(|value| serde_json::from_value(value).ok()).collect();
    if parsed.len() != total {
        eprintln!("todoist: skipped {} unreadable {what}", total - parsed.len());
    }
    parsed
}

/// Reads `null` as the type's default (a missing field is covered by `#[serde(default)]`).
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn normal_priority() -> u8 {
    1
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn priority<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    Ok(Option::<i64>::deserialize(deserializer)?.unwrap_or(1).clamp(1, 4) as u8)
}

/// A nested object in a shape we do not understand becomes `None` instead of failing its parent.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(Option::<Value>::deserialize(deserializer)?.and_then(|value| serde_json::from_value(value).ok()))
}

/// An instant as Todoist writes one, read into Unix milliseconds; anything
/// else becomes `None` instead of failing its parent.
fn instant<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    Ok(Option::<Value>::deserialize(deserializer)?.as_ref().and_then(Value::as_str).and_then(parse_instant))
}

/// Reads an instant such as `2025-01-16T10:30:00Z`, `2025-01-16T10:30:00.123456Z`
/// or `2025-01-16T12:30:00+02:00` as Unix milliseconds. Times of day without
/// an offset name no instant, so they give `None`.
pub fn parse_instant(text: &str) -> Option<u64> {
    let text = text.trim();
    let bytes = text.as_bytes();
    let number = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b't' | b' ') || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let mut rest = &text[19..];
    let mut millis = 0;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let first = &fraction[..digits.min(3)];
        millis = first.parse::<i64>().ok()? * 10_i64.pow(3 - first.len() as u32);
        rest = &fraction[digits..];
    }
    let offset_minutes = match rest {
        "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let zone = rest[1..].replace(':', "");
            if zone.len() != 4 || !zone.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let (hours, minutes): (i64, i64) = (zone[..2].parse().ok()?, zone[2..].parse().ok()?);
            sign * (hours * 60 + minutes)
        }
    };

    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second - offset_minutes * 60;
    u64::try_from(seconds).ok().map(|seconds| seconds * 1_000 + millis as u64)
}

/// Unix milliseconds as an instant in UTC to the second, the way Todoist's
/// own examples write one: `2025-02-01T00:00:00Z`.
pub fn format_instant(ms: u64) -> String {
    let seconds = (ms / 1_000) as i64;
    let (days, of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", of_day / 3_600, of_day % 3_600 / 60, of_day % 60)
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar
/// (Howard Hinnant's `days_from_civil`, a public-domain algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = (if year >= 0 { year } else { year - 399 }) / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The other way round: the date that many days after 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = (if shifted >= 0 { shifted } else { shifted - 146_096 }) / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_task_as_the_api_sends_it() {
        let task: Task = serde_json::from_value(serde_json::json!({
            "id": "6X7rM8997g3RQmvh", "user_id": "1", "project_id": "6Jf8VQXxpwv56VQ7", "section_id": null,
            "parent_id": null, "labels": ["phone"], "checked": false, "is_deleted": false,
            "due": { "date": "2026-11-10T09:00:00", "string": "tomorrow 9am", "is_recurring": false, "timezone": null, "lang": "en" },
            "priority": 4, "child_order": 3, "content": "Call dentist", "description": "", "day_order": -1
        }))
        .unwrap();
        assert_eq!(task.content, "Call dentist");
        assert_eq!(task.priority, 4);
        assert_eq!(task.due.as_ref().unwrap().date, "2026-11-10T09:00:00");
        assert_eq!(task.due.as_ref().unwrap().lang.as_deref(), Some("en"));
        assert_eq!(task.labels, ["phone"]);
    }

    #[test]
    fn tolerates_nulls_missing_fields_and_odd_values() {
        let task: Task = serde_json::from_value(serde_json::json!({
            "id": "1", "content": null, "labels": null, "priority": 9, "due": { "unexpected": true }
        }))
        .unwrap();
        assert_eq!(task.content, "");
        assert!(task.labels.is_empty());
        assert_eq!(task.priority, 4);
        assert_eq!(task.due, None);
        assert_eq!(task.project_id, None);
    }

    #[test]
    fn skips_objects_that_cannot_be_read() {
        let raw: RawSync = serde_json::from_value(serde_json::json!({
            "sync_token": "t1", "full_sync": true,
            "items": [{ "id": "1", "content": "ok" }, { "content": "no id" }, 42],
            "projects": null
        }))
        .unwrap();
        let delta = SyncDelta::from(raw);
        assert_eq!(delta.tasks.len(), 1);
        assert!(delta.projects.is_empty());
        assert!(delta.full_sync);
    }

    fn args(command: &Command) -> Value {
        serde_json::to_value(command).unwrap()["args"].clone()
    }

    #[test]
    fn commands_have_the_shape_the_sync_endpoint_documents() {
        let close = serde_json::to_value(Command::close("t1")).unwrap();
        assert_eq!(close["type"], "item_close");
        assert_eq!(close["args"], json!({ "id": "t1" }));
        assert_eq!(close["uuid"].as_str().unwrap().len(), 36);
        assert_ne!(Command::close("t1").id(), Command::close("t1").id());

        let moved = Command::move_to_project("t1", "p2");
        assert_eq!(serde_json::to_value(&moved).unwrap()["type"], "item_move");
        assert_eq!(args(&moved), json!({ "id": "t1", "project_id": "p2" }));
    }

    #[test]
    fn an_update_sends_only_what_changes() {
        assert!(Command::update("t1", None, None, None).is_none());

        let rename = Command::update("t1", Some("New name"), None, None).unwrap();
        assert_eq!(serde_json::to_value(&rename).unwrap()["type"], "item_update");
        assert_eq!(args(&rename), json!({ "id": "t1", "content": "New name" }));

        // Todoist stores 4 for what the apps call P1, and takes nothing above it.
        assert_eq!(args(&Command::update("t1", None, Some(9), None).unwrap()), json!({ "id": "t1", "priority": 4 }));

        let cleared = Command::update("t1", None, None, Some(None)).unwrap();
        assert_eq!(args(&cleared), json!({ "id": "t1", "due": null }));
    }

    #[test]
    fn due_dates_are_sent_with_only_the_fields_that_are_set() {
        let day: DueInput = serde_json::from_value(json!({ "date": "2026-11-12" })).unwrap();
        assert_eq!(args(&Command::update("t1", None, None, Some(Some(&day))).unwrap())["due"], json!({ "date": "2026-11-12" }));

        // What the page sends for one occurrence of a repeating task with a fixed time zone.
        let repeating: DueInput = serde_json::from_value(json!({
            "date": "2026-11-12T08:00:00Z", "timezone": "Europe/Madrid", "string": "every day at 9", "lang": "en", "is_recurring": true
        }))
        .unwrap();
        assert_eq!(
            args(&Command::update("t1", None, None, Some(Some(&repeating))).unwrap())["due"],
            json!({ "date": "2026-11-12T08:00:00Z", "timezone": "Europe/Madrid", "string": "every day at 9", "lang": "en", "is_recurring": true })
        );
        let shown = repeating.preview();
        assert!(shown.is_recurring);
        assert_eq!(shown.string, "every day at 9");
        assert_eq!(day.preview().string, "2026-11-12");
    }

    #[test]
    fn tells_refused_commands_from_accepted_ones() {
        let (accepted, refused, unmentioned) = (Command::close("1"), Command::close("2"), Command::close("3"));
        let raw: RawSync = serde_json::from_value(json!({
            "sync_token": "t2",
            "sync_status": {
                accepted.id(): "ok",
                refused.id(): { "error_tag": "ITEM_NOT_FOUND", "error_code": 22, "error": "Item not found", "http_code": 404, "error_extra": {} }
            }
        }))
        .unwrap();
        let result = refusals(&[accepted.clone(), refused.clone(), unmentioned.clone()], &raw.sync_status);
        assert!(!result.contains_key(accepted.id()));
        assert_eq!(result[refused.id()], "Item not found");
        assert_eq!(result[unmentioned.id()], "Todoist did not confirm it");
    }

    #[test]
    fn an_answer_to_commands_alone_needs_no_sync_token() {
        let raw: RawSync = serde_json::from_value(json!({ "sync_status": { "abc": "ok" } })).unwrap();
        assert_eq!(raw.sync_token, "");
        assert_eq!(raw.sync_status.len(), 1);
    }

    #[test]
    fn a_task_opens_in_the_app_when_it_is_installed_and_in_the_browser_otherwise() {
        assert_eq!(task_link("6X7rM8997g3RQmvh", false).unwrap(), "https://app.todoist.com/app/task/6X7rM8997g3RQmvh");
        assert_eq!(task_link("6X7rM8997g3RQmvh", true).unwrap(), "todoist://task?id=6X7rM8997g3RQmvh");
        // The numeric ids of older tasks and the mock's short ones are ids too.
        assert_eq!(task_link("2995104339", false).unwrap(), "https://app.todoist.com/app/task/2995104339");
        assert!(task_link("t6", true).is_ok());
        // What could turn the address into another one is no id.
        for odd in ["", "a/b", "a?b", "a&b", "a b", "../x", "a#b", "é", "a%2Fb", &"7".repeat(65)] {
            assert!(task_link(odd, false).is_err(), "{odd:?}");
        }
    }

    #[test]
    fn instants_are_read_the_ways_todoist_writes_them() {
        // 2025-01-16T10:30:00Z, worked out by hand: 20104 days and 10.5 hours.
        let expected = (20_104 * 86_400 + 10 * 3_600 + 30 * 60) * 1_000;
        assert_eq!(parse_instant("2025-01-16T10:30:00Z"), Some(expected));
        assert_eq!(parse_instant("2025-01-16T10:30:00.000000Z"), Some(expected));
        assert_eq!(parse_instant("2025-01-16T10:30:00.123456Z"), Some(expected + 123));
        assert_eq!(parse_instant("2025-01-16T10:30:00.5Z"), Some(expected + 500));
        assert_eq!(parse_instant("2025-01-16T12:30:00+02:00"), Some(expected));
        assert_eq!(parse_instant("2025-01-16T05:00:00-0530"), Some(expected));
        assert_eq!(parse_instant(" 2025-01-16T10:30:00Z "), Some(expected));
        assert_eq!(parse_instant("1970-01-01T00:00:00Z"), Some(0));
        // A leap day, and the turn of a century that is not a leap year.
        assert_eq!(parse_instant("2024-02-29T00:00:00Z"), Some(19_782 * 86_400_000));
        assert_eq!(parse_instant("2100-03-01T00:00:00Z"), Some(47_541 * 86_400_000));
        // A wall-clock time names no instant; the rest are not dates at all.
        for odd in ["2025-01-16T10:30:00", "2025-01-16", "", "2025-13-01T00:00:00Z", "2025-01-16T25:00:00Z", "2025-01-16T10:30:00.Z", "2025-01-16T10:30:00+2:00", "yesterday", "1969-12-31T23:59:59Z", "２０２５-01-16T10:30:00Z"] {
            assert_eq!(parse_instant(odd), None, "{odd:?}");
        }
    }

    #[test]
    fn instants_are_written_as_todoist_reads_them_and_read_back() {
        assert_eq!(format_instant(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_instant(1_737_023_400_999), "2025-01-16T10:30:00Z");
        assert_eq!(format_instant(19_782 * 86_400_000), "2024-02-29T00:00:00Z");
        for ms in [0_u64, 951_782_400_000, 1_700_000_000_000, 1_762_819_200_000, 4_102_444_800_000] {
            assert_eq!(parse_instant(&format_instant(ms)), Some(ms), "{ms}");
        }
        // Every day for a few years each way of 2026: the two algorithms agree.
        for days in 19_000..22_000 {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, day), days);
        }
    }

    #[test]
    fn reads_a_completed_task_as_the_api_sends_it() {
        let raw: CompletedPage = serde_json::from_value(json!({
            "items": [{
                "id": "6XGgmFVcrG5RRjVr", "content": "Buy milk", "project_id": "6XGgm6PHrGgMpCFX", "parent_id": null,
                "checked": true, "completed_at": "2025-01-16T10:30:00.000000Z", "completed_by_uid": "1234567",
                "due": { "date": "2025-02-12", "is_recurring": false, "lang": "en", "string": "tomorrow" }, "priority": 1
            }, {
                "id": "2", "content": "No time given", "completed_at": null
            }, { "no": "id" }],
            "next_cursor": "14540000435w8hj8pXXwPQJJch.X9DBH8ya2Xenok55"
        }))
        .unwrap();
        assert_eq!(raw.next_cursor.as_deref(), Some("14540000435w8hj8pXXwPQJJch.X9DBH8ya2Xenok55"));
        let tasks: Vec<CompletedTask> = lenient_list(raw.items, "completed tasks");
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].task.content, "Buy milk");
        assert_eq!(tasks[0].task.project_id.as_deref(), Some("6XGgm6PHrGgMpCFX"));
        assert_eq!(tasks[0].completed_at, parse_instant("2025-01-16T10:30:00Z"));
        assert_eq!(tasks[1].completed_at, None);
    }

    #[test]
    fn restoring_uses_the_commands_the_sync_endpoint_documents() {
        let back = serde_json::to_value(Command::uncomplete("t1")).unwrap();
        assert_eq!(back["type"], "item_uncomplete");
        assert_eq!(back["args"], json!({ "id": "t1" }));

        // A repeating task done at 9:00 in Madrid goes back to that date, still repeating.
        let done: Due = serde_json::from_value(json!({
            "date": "2026-11-11T08:00:00Z", "timezone": "Europe/Madrid", "string": "every day at 9", "lang": "en", "is_recurring": true
        }))
        .unwrap();
        let undo = serde_json::to_value(Command::uncomplete_occurrence("t3", &DueInput::from_due(&done))).unwrap();
        assert_eq!(undo["type"], "item_update_date_complete");
        assert_eq!(
            undo["args"],
            json!({
                "id": "t3", "is_forward": false,
                "due": { "date": "2026-11-11T08:00:00Z", "timezone": "Europe/Madrid", "string": "every day at 9", "lang": "en", "is_recurring": true }
            })
        );
    }

    #[test]
    fn the_moment_of_a_due_date_is_read_as_the_page_reads_it() {
        let floating: Due = serde_json::from_value(json!({ "date": "2026-11-11T09:30:00", "string": "at 9:30" })).unwrap();
        assert_eq!(moment_of(&floating), "2026-11-11T09:30:00");
        let apart: Due = serde_json::from_value(json!({ "date": "2026-11-11", "datetime": "2026-11-11T08:30:00Z", "string": "" })).unwrap();
        assert_eq!(moment_of(&apart), "2026-11-11T08:30:00Z");
        let empty: Due = serde_json::from_value(json!({ "date": "2026-11-11", "datetime": "", "string": "" })).unwrap();
        assert_eq!(moment_of(&empty), "2026-11-11");
    }

    #[test]
    fn extracts_the_error_text_todoist_sends() {
        assert_eq!(error_message(r#"{"error":"Invalid search query","http_code":400}"#), "Invalid search query");
        assert_eq!(error_message("plain text"), "plain text");
        assert_eq!(error_message(""), "no details given");
    }
}
