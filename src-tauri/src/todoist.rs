//! Todoist API v1: the objects this app reads, and a small HTTP client.
//!
//! Field names follow the API (snake_case), so the same structs serve the
//! wire, the on-disk cache and the page.

use std::fmt;
use std::time::Duration;

use reqwest::header::RETRY_AFTER;
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

const API_BASE: &str = "https://api.todoist.com";
const RESOURCE_TYPES: [&str; 5] = ["items", "projects", "sections", "labels", "filters"];
/// Passing this as the sync token asks for everything.
pub const FULL_SYNC_TOKEN: &str = "*";
const FILTER_PAGE_SIZE: &str = "200";
/// Stop paging a filter after this many pages (2,000 tasks).
const MAX_FILTER_PAGES: usize = 10;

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
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_recurring: bool,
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
    sync_token: String,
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
        let body = serde_json::json!({ "sync_token": sync_token, "resource_types": RESOURCE_TYPES });
        let response = self.http.post(self.url("sync")).bearer_auth(token).json(&body).send().await.map_err(network)?;
        let raw: RawSync = read(response, true).await?;
        Ok(raw.into())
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

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1/{path}", self.base)
    }
}

/// Debug builds can be pointed at a local stand-in for the API with
/// `TICKPANE_API_BASE`. Release builds always talk to Todoist.
pub fn uses_mock_api() -> bool {
    mock_base().is_some()
}

fn mock_base() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var("TICKPANE_API_BASE").ok().map(|base| base.trim_end_matches('/').to_string()).filter(|base| !base.is_empty())
}

async fn read<T: DeserializeOwned>(response: reqwest::Response, forbidden_means_bad_token: bool) -> Result<T, ApiError> {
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
    response.json::<T>().await.map_err(|error| ApiError::Server(format!("its answer could not be read ({error})")))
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

    #[test]
    fn extracts_the_error_text_todoist_sends() {
        assert_eq!(error_message(r#"{"error":"Invalid search query","http_code":400}"#), "Invalid search query");
        assert_eq!(error_message("plain text"), "plain text");
        assert_eq!(error_message(""), "no details given");
    }
}
