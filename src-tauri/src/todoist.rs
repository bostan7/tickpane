//! Todoist API v1: the objects this app reads, the changes it sends, and a small HTTP client.
//!
//! Field names follow the API (snake_case), so the same structs serve the
//! wire, the on-disk cache and the page. The model itself lives in
//! `source::model` and is re-exported here, so `todoist::Task` and the rest
//! keep their old names; `source::todoist` puts this client behind the
//! `Source` trait.

use std::collections::HashMap;
use std::time::Duration;

use reqwest::header::RETRY_AFTER;
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

pub use crate::source::model::*;
use crate::source::{self, Change, ChangeKind, SourceKind};

const API_BASE: &str = "https://api.todoist.com";
/// Where a task opens in the web app: this, then the task's id. The form
/// Todoist's own SDK falls back to (`getTaskUrl` in `@doist/todoist-sdk`).
const WEB_TASK_BASE: &str = "https://app.todoist.com/app/task/";
/// The scheme the Todoist desktop app registers with Windows, when installed.
pub const APP_SCHEME: &str = "todoist";
const RESOURCE_TYPES: [&str; 5] = ["items", "projects", "sections", "labels", "filters"];
const FILTER_PAGE_SIZE: &str = "200";
/// Stop paging a filter after this many pages (2,000 tasks).
const MAX_FILTER_PAGES: usize = 10;
const COMPLETED_PAGE_SIZE: &str = "200";
/// The header that makes Todoist carry out a POST only once (`Client::quick_add`).
const REQUEST_ID: &str = "X-Request-Id";
/// Stop paging the completed tasks after this many pages (1,000 tasks).
const MAX_COMPLETED_PAGES: usize = 5;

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
    pub fn id(&self) -> &str {
        &self.uuid
    }
}

/// A change as the sync endpoint takes it, under the change's own id, so that
/// every attempt to send one change is the same command.
impl From<&Change> for Command {
    fn from(change: &Change) -> Command {
        let (kind, args) = match &change.kind {
            // Completes a task the way the Todoist apps do: a repeating task
            // moves to its next date instead.
            ChangeKind::Close { task_id } => ("item_close", json!({ "id": task_id })),
            ChangeKind::Update { task_id, content, description, priority, due } => {
                ("item_update", update_args(task_id, content.as_deref(), description.as_deref(), *priority, due.as_ref().map(Option::as_ref)))
            }
            // Makes the task the last top-level task of another project.
            ChangeKind::Move { task_id, project_id } => ("item_move", json!({ "id": task_id, "project_id": project_id })),
            // Brings a completed task back, and the tasks it is under with it. It
            // comes back last among the open tasks of its parent or project.
            ChangeKind::Uncomplete { task_id } => ("item_uncomplete", json!({ "id": task_id })),
            // Takes back the completion of a repeating task: it goes back to
            // `due`, the date that was done, the way "Undo" does in Todoist's
            // apps (`item_update_date_complete` with `is_forward` off).
            ChangeKind::UncompleteOccurrence { task_id, due } => {
                ("item_update_date_complete", json!({ "id": task_id, "due": due, "is_forward": false }))
            }
        };
        Command { kind, uuid: change.id.clone(), args }
    }
}

/// The arguments of `item_update`: the given fields of a task, and nothing
/// else. For `due`, `Some(None)` removes the date. The pages give no
/// description for Todoist, so what it is sent stays as it always was.
fn update_args(task_id: &str, content: Option<&str>, description: Option<&str>, priority: Option<u8>, due: Option<Option<&DueInput>>) -> Value {
    let mut args = Map::new();
    if let Some(content) = content {
        args.insert("content".into(), json!(content));
    }
    if let Some(description) = description {
        args.insert("description".into(), json!(description));
    }
    if let Some(priority) = priority {
        args.insert("priority".into(), json!(priority.clamp(1, 4)));
    }
    if let Some(due) = due {
        args.insert("due".into(), json!(due));
    }
    args.insert("id".into(), json!(task_id));
    Value::Object(args)
}

/// The commands as the tests below name them, each made from the change it stands for.
#[cfg(test)]
impl Command {
    pub fn close(task_id: &str) -> Command {
        Command::from(&Change::close(task_id))
    }

    /// `None` when there is nothing to change.
    pub fn update(task_id: &str, content: Option<&str>, priority: Option<u8>, due: Option<Option<&DueInput>>) -> Option<Command> {
        Change::update(task_id, content, None, priority, due).as_ref().map(Command::from)
    }

    pub fn move_to_project(task_id: &str, project_id: &str) -> Command {
        Command::from(&Change::move_to_project(task_id, project_id))
    }

    pub fn uncomplete(task_id: &str) -> Command {
        Command::from(&Change::uncomplete(task_id))
    }

    pub fn uncomplete_occurrence(task_id: &str, due: &DueInput) -> Command {
        Command::from(&Change::uncomplete_occurrence(task_id, due))
    }
}

#[derive(Deserialize)]
struct CompletedPage {
    #[serde(default, deserialize_with = "null_as_default")]
    items: Vec<Value>,
    #[serde(default)]
    next_cursor: Option<String>,
}

/// Where a task opens: in the Todoist desktop app when it is installed, which
/// Todoist's own link library reads as `todoist://task?id=…`, otherwise in
/// the web app. The error is a message for the user.
pub fn task_link(id: &str, app_installed: bool) -> Result<String, String> {
    if !is_id(id) {
        return Err("That is not a Todoist task.".to_string());
    }
    Ok(if app_installed { format!("{APP_SCHEME}://task?id={id}") } else { format!("{WEB_TASK_BASE}{id}") })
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
            // Every answer of Todoist's sync endpoint is a read, with or without commands.
            writes_only: false,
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

pub struct Client {
    http: reqwest::Client,
    /// Where requests go; an error is the reason none may be made at all.
    base: Result<String, String>,
}

impl Client {
    /// A client for Todoist, or for its stand-in in a test run (`source::MockAddresses`).
    pub fn new() -> Result<Client, String> {
        Client::with_base(source::mock_addresses().base(SourceKind::Todoist, API_BASE))
    }

    pub fn with_base(base: Result<String, String>) -> Result<Client, String> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Tickpane/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| format!("could not set up networking: {error}"))?;
        Ok(Client { http, base })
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
        let response = self.http.post(self.url("sync")?).bearer_auth(token).json(&body).send().await.map_err(network)?;
        let raw: RawSync = read(response, true).await?;
        let refused = refusals(commands, &raw.sync_status);
        Ok((raw.into(), refused))
    }

    /// Carries out `commands` and reads nothing back. For when the app is closing
    /// and only the sending matters.
    pub async fn send(&self, token: &str, commands: &[Command]) -> Result<Refusals, ApiError> {
        let body = json!({ "commands": commands });
        let response = self.http.post(self.url("sync")?).bearer_auth(token).json(&body).send().await.map_err(network)?;
        let raw: RawSync = read(response, true).await?;
        Ok(refusals(commands, &raw.sync_status))
    }

    /// Adds a task from one line of text, read the way Todoist's own Quick Add
    /// reads it ("Call dentist tomorrow 9am #Personal p1 @phone"). `None` means
    /// the task was added but Todoist's description of it could not be read.
    ///
    /// `key` goes out as the `X-Request-Id` header, the same on every attempt
    /// to add this task: Todoist API v1 takes such a header on POST requests
    /// "to ensure modifications apply only once", so an attempt whose answer
    /// was lost is not carried out a second time. It is the one header this
    /// request has that earlier versions did not send.
    pub async fn quick_add(&self, token: &str, text: &str, key: &str) -> Result<Option<Task>, ApiError> {
        let request = self.quick_add_request(token, text, key)?;
        let response = self.http.execute(request).await.map_err(network)?;
        // A 403 here can be a plan limit rather than a bad token.
        let response = check(response, false).await?;
        let added = response.text().await.unwrap_or_default();
        Ok(serde_json::from_str(&added).ok())
    }

    fn quick_add_request(&self, token: &str, text: &str, key: &str) -> Result<reqwest::Request, ApiError> {
        let body = json!({ "text": text });
        self.http
            .post(self.url("tasks/quick")?)
            .bearer_auth(token)
            .header(REQUEST_ID, key)
            .json(&body)
            .build()
            .map_err(network)
    }

    /// Open tasks matching a Todoist filter query, in the order Todoist returns them.
    pub async fn tasks_by_filter(&self, token: &str, query: &str) -> Result<Vec<Task>, ApiError> {
        let mut tasks = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_FILTER_PAGES {
            let mut request = self
                .http
                .get(self.url("tasks/filter")?)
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
                .get(self.url("tasks/completed/by_completion_date")?)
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

    /// The address of an endpoint; in a test run with no stand-in for Todoist,
    /// the reason no request may be made.
    fn url(&self, path: &str) -> Result<String, ApiError> {
        match &self.base {
            Ok(base) => Ok(format!("{base}/api/v1/{path}")),
            Err(reason) => Err(ApiError::Network(reason.clone())),
        }
    }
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
        let reason = match statuses.get(command.id()) {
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
    fn a_quick_add_carries_its_key_as_x_request_id_and_the_body_it_always_had() {
        let client = Client::with_base(Ok("http://127.0.0.1:9".into())).unwrap();
        let key = "1c2b4a6e-0000-4a5b-9c8d-123456789abc";
        let request = client.quick_add_request("a-token", "Call dentist tomorrow 9am #Personal", key).unwrap();
        assert_eq!(request.method(), reqwest::Method::POST);
        assert_eq!(request.url().as_str(), "http://127.0.0.1:9/api/v1/tasks/quick");
        assert_eq!(request.headers().get("x-request-id").and_then(|value| value.to_str().ok()), Some(key));
        assert_eq!(request.headers().get("content-type").and_then(|value| value.to_str().ok()), Some("application/json"));
        let body = request.body().and_then(|body| body.as_bytes()).unwrap();
        assert_eq!(std::str::from_utf8(body).unwrap(), r#"{"text":"Call dentist tomorrow 9am #Personal"}"#);
        // Every other header is the one it always was.
        let mut names: Vec<&str> = request.headers().keys().map(|name| name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["authorization", "content-type", "x-request-id"]);
    }

    #[test]
    fn extracts_the_error_text_todoist_sends() {
        assert_eq!(error_message(r#"{"error":"Invalid search query","http_code":400}"#), "Invalid search query");
        assert_eq!(error_message("plain text"), "plain text");
        assert_eq!(error_message(""), "no details given");
    }
}
