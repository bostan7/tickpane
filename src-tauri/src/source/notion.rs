//! Notion as a source: a database (a data source, in Notion's API since
//! 2025-09-03) whose pages are the tasks, read through a mapping of its
//! properties that the user chooses in Settings.
//!
//! A full read (at the start, after the mapping changed, after a source
//! switch or a connect, and at least every ten minutes) reads the schema
//! again, checks the mapping against it and reads every open page; the reads
//! in between ask only for the pages edited since the last one. Each change
//! is one request. Requests start at least 340 ms apart and wait out what
//! Notion asks when it limits them (`notion::client`); only the ticked tasks
//! sent in a hurry (`send`: the app closing, a switch, a disconnect) go as a
//! burst, until Notion first asks to slow down.
//!
//! How nothing is done twice when an answer is lost (the queue sends again):
//! Notion takes no idempotency key. Every change is a PATCH that sets values
//! (done, a name, a date, an option), so making one again is harmless. An add
//! whose answer was lost may have made its page: before it is sent again,
//! `find_added` looks for that page (named the same, created since a little
//! before the first attempt, by this integration, not known yet, the newest)
//! and it is taken instead.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::model::{is_id, parse_instant, ApiError, CompletedTask, Project, Refusals, SyncDelta, Task};
use super::{mock_addresses, Capabilities, Change, ChangeKind, Descriptions, Fut, NewTask, Source, SourceKind};
use crate::notion::blocks;
use crate::notion::client::{self, Client, Http, Method, Pace, Purpose, Retries, Transport};
use crate::notion::dates::{self, http_date, NotionDate};
use crate::notion::mapping::{self, Schema};
use crate::notion::pages::{self, Cursor, OVERLAP_MS};

/// What the engine answers for the requests only Notion's own source makes
/// (its databases, their schemas, the mapping) when a stand-in takes the
/// place of that source, which only the tests do.
pub const NOT_AVAILABLE: &str = "Notion is not available in this build yet.";
/// What must be done before anything can be read.
pub const CHOOSE_DATABASE: &str = "Choose the Notion database to show in Settings → Source.";
/// Why a description change is not made: the user reads "Not changed." before it.
const NO_DESCRIPTION_EDITS: &str = "Notion page content cannot be edited from Tickpane.";
/// The scheme the Notion desktop app registers with Windows.
const APP_SCHEME: &str = "notion";
const WEB_PAGE_BASE: &str = "www.notion.so/";
/// A full read stops after this many pages of 100 (5,000 tasks).
const MAX_PAGES_FULL: usize = 50;
/// The pages a project relation points to: at most this many pages of 100.
const MAX_PAGES_RELATED: usize = 10;
/// The completed pages: at most this many pages of 100, the newest first.
const MAX_PAGES_COMPLETED: usize = 5;
/// The databases shared with the integration: at most this many pages of 100.
const MAX_PAGES_SEARCH: usize = 5;
/// A description read is kept this long before it is read again.
const DESCRIPTION_KEPT: Duration = Duration::from_secs(2 * 60);
/// The search for a page a lost add made: at most this many pages of `pages::ADDED_PAGE_SIZE`.
const MAX_PAGES_ADDED: usize = 3;

/// A property of the database, by Notion's id for it, which stays the same
/// when the property is renamed, and by its name when the mapping was made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertyRef {
    pub id: String,
    pub name: String,
}

/// What tells a done task from an open one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DoneMapping {
    /// Ticked means done.
    Checkbox { property: PropertyRef },
    /// Any of `done_option_ids` means done. Completing sets
    /// `set_done_option_id`, taking it back `set_open_option_id`.
    Status { property: PropertyRef, done_option_ids: Vec<String>, set_done_option_id: String, set_open_option_id: String },
}

/// One option of a select property standing for a priority.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityLevel {
    pub option_id: String,
    /// As the apps number it: 1 is P1, urgent.
    pub level: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityMapping {
    pub property: PropertyRef,
    pub levels: Vec<PriorityLevel>,
}

/// How a task's project is held: an option of a select property, or a page
/// of another database that a relation points to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectKind {
    Select,
    Relation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMapping {
    pub kind: ProjectKind,
    pub property: PropertyRef,
}

/// A multi-select property whose options are the labels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagsMapping {
    pub property: PropertyRef,
}

/// Which database is read, and which of its properties stand for what.
/// Mirrored by `NotionMapping` in src/lib/backend.ts; kept in the settings file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionMapping {
    pub data_source_id: String,
    pub database_id: String,
    pub database_name: String,
    /// The title property; every data source has exactly one.
    pub title: PropertyRef,
    /// A date property, which is required.
    pub date: PropertyRef,
    pub done: DoneMapping,
    pub priority: Option<PriorityMapping>,
    pub project: Option<ProjectMapping>,
    pub tags: Option<TagsMapping>,
}

/// A data source shared with the integration, for the settings page.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionDatabase {
    pub data_source_id: String,
    pub database_id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionOption {
    pub id: String,
    pub name: String,
    pub color: String,
}

/// A group of a status property's options, such as "Complete".
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionGroup {
    pub id: String,
    pub name: String,
    pub option_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionProperty {
    pub id: String,
    pub name: String,
    /// Notion's type: "title", "date", "checkbox", "status", "select", "multi_select", "relation", …
    #[serde(rename = "type")]
    pub kind: String,
    /// For select, multi-select and status; else empty.
    pub options: Vec<NotionOption>,
    /// For status; else empty.
    pub groups: Vec<NotionGroup>,
}

/// A data source's properties, with a mapping suggested from them.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionSchema {
    pub data_source_id: String,
    pub database_id: String,
    pub name: String,
    pub properties: Vec<NotionProperty>,
    /// Complete as far as the schema allows.
    pub suggested: NotionMapping,
    /// What stands in the way of using it, as sentences.
    pub problems: Vec<String>,
}

pub struct NotionSource {
    mapping: Mutex<Option<NotionMapping>>,
    client: Client,
    memo: Mutex<Memo>,
    /// The integration's own user id (`GET /v1/users/me`), which the pages it
    /// makes carry as `created_by`: asked for once, and again with each token
    /// checked, since another token can be another integration.
    bot: Mutex<Option<Bot>>,
}

/// What `GET /v1/users/me` said of the integration.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Bot {
    Id(String),
    /// Its answer held no id: the pages' makers are not looked at.
    Unknown,
}

/// What the source remembers between requests, for the mapped database.
struct Memo {
    /// Goes up with each change of the mapping.
    version: u64,
    /// The next read is a full one: just started, the mapping changed, or
    /// the last incremental read had more than it could take.
    full_needed: bool,
    /// The schema as the last full read found it: the names of status options.
    schema: Option<Schema>,
    /// Each page's date as last read, for keeping an end date when the date changes.
    dates: HashMap<String, Option<NotionDate>>,
    /// Descriptions read lately, with when.
    descriptions: HashMap<String, (Instant, Option<String>)>,
}

impl Default for Memo {
    fn default() -> Memo {
        Memo { version: 0, full_needed: true, schema: None, dates: HashMap::new(), descriptions: HashMap::new() }
    }
}

/// What became of one change.
enum Made {
    /// Notion refused it; the reason is for the user.
    Refused(String),
    /// Not sent at all: the mapping cannot hold it (no option for that
    /// priority, a name too long, no page id). The reason is for the user.
    NotMade(String),
    /// Nothing more can be tried just now.
    Failed(ApiError),
}

impl From<ApiError> for Made {
    fn from(error: ApiError) -> Made {
        match error {
            ApiError::Rejected { message, .. } => Made::Refused(message),
            other => Made::Failed(other),
        }
    }
}

impl NotionSource {
    /// Notion, or its stand-in in a test run. The unit tests never reach
    /// Notion: they give a stand-in of their own (`with_transport`).
    pub fn new(mapping: Option<NotionMapping>) -> Result<NotionSource, String> {
        let base = if cfg!(test) { Err("unit tests make no requests to Notion".to_string()) } else { mock_addresses().base(SourceKind::Notion, client::API_BASE) };
        Ok(NotionSource::with_transport(mapping, Arc::new(Http::new(base)?), Pace::NOTION))
    }

    pub fn with_transport(mapping: Option<NotionMapping>, transport: Arc<dyn Transport>, pace: Pace) -> NotionSource {
        NotionSource { mapping: Mutex::new(mapping), client: Client::new(transport, pace), memo: Mutex::new(Memo::default()), bot: Mutex::new(None) }
    }

    fn bot(&self) -> MutexGuard<'_, Option<Bot>> {
        self.bot.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The integration's user id, as kept or asked for now; `None` when Notion's answer holds none.
    async fn bot_id(&self, secret: &str, retries: &Retries) -> Result<Option<String>, ApiError> {
        let kept = self.bot().clone();
        let bot = match kept {
            Some(bot) => bot,
            None => {
                let answer = self.client.call(secret, Method::Get, "users/me", None, Purpose::Other, retries).await?;
                let bot = bot_of(&answer.body);
                *self.bot() = Some(bot.clone());
                bot
            }
        };
        Ok(match bot {
            Bot::Id(id) => Some(id),
            Bot::Unknown => None,
        })
    }

    /// Looks for the page an add of `task` made, created from `since_ms` on and not `known`.
    async fn added(&self, secret: &str, task: &NewTask, since_ms: u64, known: &HashSet<String>) -> Result<Option<Task>, ApiError> {
        let mapping = self.mapped()?;
        // The name as the add sends it; the add refuses an empty one.
        let text = task.text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        if !is_id(&mapping.data_source_id) {
            return Err(ApiError::Setup("That is not a Notion database.".to_string()));
        }
        let retries = Retries::default();
        let bot = self.bot_id(secret, &retries).await?;
        let path = format!("data_sources/{}/query", mapping.data_source_id);
        let mapped = mapping::mapped_words(&mapping);
        let purpose = Purpose::Pages { database: Some(mapping.database_name.as_str()), mapped: &mapped };
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES_ADDED {
            let body = pages::added_query_body(&mapping, text, since_ms, cursor.as_deref());
            let answer = self.client.call(secret, Method::Post, &path, Some(&body), purpose, &retries).await?;
            let list = pages::list_of(&answer.body).map_err(ApiError::Server)?;
            if let Some((task, date)) = pages::added_page(&list.results, &mapping, text, bot.as_deref(), known) {
                self.memo().dates.insert(task.id.clone(), date);
                return Ok(Some(task));
            }
            match list.next {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        Ok(None)
    }

    fn held(&self) -> MutexGuard<'_, Option<NotionMapping>> {
        self.mapping.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn memo(&self) -> MutexGuard<'_, Memo> {
        self.memo.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn mapping(&self) -> Option<NotionMapping> {
        self.held().clone()
    }

    /// Puts a mapping in use. The next read is a full one; what was known of
    /// another database is forgotten.
    pub fn set_mapping(&self, mapping: Option<NotionMapping>) {
        let moved = {
            let mut held = self.held();
            if *held == mapping {
                return;
            }
            let moved = held.as_ref().map(|old| &old.data_source_id) != mapping.as_ref().map(|new| &new.data_source_id);
            *held = mapping;
            moved
        };
        let mut memo = self.memo();
        memo.version += 1;
        memo.full_needed = true;
        if moved {
            memo.schema = None;
            memo.dates.clear();
            memo.descriptions.clear();
        }
    }

    fn mapped(&self) -> Result<NotionMapping, ApiError> {
        self.mapping().ok_or_else(|| ApiError::Setup(CHOOSE_DATABASE.to_string()))
    }

    /// The data sources shared with the integration.
    pub async fn databases(&self, secret: &str) -> Result<Vec<NotionDatabase>, ApiError> {
        let retries = Retries::default();
        let mut found = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES_SEARCH {
            let mut body = json!({ "filter": { "property": "object", "value": "data_source" }, "page_size": 100 });
            if let Some(cursor) = &cursor {
                body["start_cursor"] = json!(cursor);
            }
            let answer = self.client.call(secret, Method::Post, "search", Some(&body), Purpose::Other, &retries).await?;
            let list = pages::list_of(&answer.body).map_err(ApiError::Server)?;
            found.extend(list.results.iter().filter_map(database_of));
            match list.next {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        Ok(found)
    }

    /// A data source's properties and a suggested mapping.
    pub async fn schema(&self, secret: &str, data_source_id: &str) -> Result<NotionSchema, ApiError> {
        Ok(self.read_schema(secret, data_source_id, None, &Retries::default()).await?.0.for_page())
    }

    /// Checks a mapping against the database as it is now, before it is put
    /// in use. The error says what does not fit, as a sentence.
    pub async fn check_mapping(&self, secret: &str, mapping: &NotionMapping) -> Result<(), ApiError> {
        let (schema, _) = self.read_schema(secret, &mapping.data_source_id, Some(&mapping.database_name), &Retries::default()).await?;
        mapping::check(mapping, &schema).map_err(ApiError::Setup)
    }

    async fn read_schema(&self, secret: &str, data_source_id: &str, name: Option<&str>, retries: &Retries) -> Result<(Schema, Option<String>), ApiError> {
        if !is_id(data_source_id) {
            return Err(ApiError::Setup("That is not a Notion database.".to_string()));
        }
        let answer = self.client.call(secret, Method::Get, &format!("data_sources/{data_source_id}"), None, Purpose::Database(name), retries).await?;
        let schema = mapping::schema_of(&answer.body).map_err(ApiError::Server)?;
        Ok((schema, answer.date))
    }

    /// The pages of a query, page after page, up to `max_pages`. Also whether
    /// there were more, and when Notion answered the first.
    async fn query(
        &self,
        secret: &str,
        data_source_id: &str,
        filter: Option<&Value>,
        sorts: &Value,
        max_pages: usize,
        purpose: Purpose<'_>,
        retries: &Retries,
    ) -> Result<(Vec<Value>, bool, Option<String>), ApiError> {
        if !is_id(data_source_id) {
            return Err(ApiError::Setup("That is not a Notion database.".to_string()));
        }
        let path = format!("data_sources/{data_source_id}/query");
        let (mut results, mut cursor, mut date) = (Vec::new(), None::<String>, None);
        for _ in 0..max_pages {
            let body = pages::query_body(filter, sorts, cursor.as_deref());
            let answer = self.client.call(secret, Method::Post, &path, Some(&body), purpose, retries).await?;
            date = date.or(answer.date);
            let list = pages::list_of(&answer.body).map_err(ApiError::Server)?;
            results.extend(list.results);
            match list.next {
                Some(next) => cursor = Some(next),
                None => return Ok((results, false, date)),
            }
        }
        Ok((results, true, date))
    }

    /// Everything: the schema, checked against the mapping, every open page,
    /// the projects and the labels.
    async fn read_all(&self, secret: &str, mapping: &NotionMapping, now: u64, retries: &Retries) -> Result<SyncDelta, ApiError> {
        let version = self.memo().version;
        let name = Some(mapping.database_name.as_str());
        let (schema, date) = self.read_schema(secret, &mapping.data_source_id, name, retries).await?;
        mapping::check(mapping, &schema).map_err(remap)?;
        // Edits are read from when Notion answered, by its own clock.
        let since = date.as_deref().and_then(http_date).unwrap_or(now);
        let open = pages::open_filter(mapping, &schema).map_err(remap)?;
        let mapped = mapping::mapped_words(mapping);
        let purpose = Purpose::Pages { database: name, mapped: &mapped };
        let (results, more, _) = self.query(secret, &mapping.data_source_id, Some(&open), &pages::by_creation(), MAX_PAGES_FULL, purpose, retries).await?;
        if more {
            eprintln!("notion: the database has more open tasks than are shown");
        }
        let mut tasks = Vec::with_capacity(results.len());
        let mut known = HashMap::new();
        for page in &results {
            if let Some((task, date)) = pages::task_of(page, mapping) {
                known.insert(task.id.clone(), date);
                tasks.push(task);
            }
        }
        let projects = match &mapping.project {
            Some(project) if project.kind == ProjectKind::Relation => self.related_projects(secret, &schema, &project.property.id, retries).await?,
            _ => pages::select_projects(&schema, mapping),
        };
        let labels = pages::labels_of(&schema, mapping);
        {
            let mut memo = self.memo();
            // Not if another mapping was put in use meanwhile: that one needs its own full read.
            if memo.version == version {
                memo.full_needed = false;
                memo.schema = Some(schema);
                memo.dates = known;
            }
        }
        Ok(SyncDelta {
            sync_token: Cursor { full_ms: now, since_ms: since }.text(),
            full_sync: true,
            tasks,
            projects,
            labels,
            ..SyncDelta::default()
        })
    }

    /// The pages a project relation can point to, as projects. A related
    /// database that is not shared with the integration leaves the tasks
    /// without project names; it does not stop the read.
    async fn related_projects(&self, secret: &str, schema: &Schema, property_id: &str, retries: &Retries) -> Result<Vec<Project>, ApiError> {
        let target = schema.property(property_id).and_then(|property| schema.relations.get(&property.id)).cloned();
        let Some(target) = target.filter(|target| is_id(target)) else {
            return Ok(Vec::new());
        };
        match self.query(secret, &target, None, &pages::by_creation(), MAX_PAGES_RELATED, Purpose::Other, retries).await {
            Ok((related, _, _)) => Ok(pages::related_projects(&related)),
            Err(ApiError::Rejected { status, message }) => {
                eprintln!("notion: the projects' names could not be read ({status}): {message}");
                Ok(Vec::new())
            }
            Err(error) => Err(error),
        }
    }

    /// What changed since the last read: the pages edited since then, done or
    /// not, so that a page completed elsewhere leaves.
    async fn read_changes(&self, secret: &str, mapping: &NotionMapping, previous: Cursor, now: u64, retries: &Retries) -> Result<SyncDelta, ApiError> {
        let from = previous.since_ms.saturating_sub(OVERLAP_MS);
        let changed = pages::changed_filter(from);
        let name = Some(mapping.database_name.as_str());
        let mapped = mapping::mapped_words(mapping);
        let purpose = Purpose::Pages { database: name, mapped: &mapped };
        let (results, more, date) = self.query(secret, &mapping.data_source_id, Some(&changed), &pages::by_creation(), MAX_PAGES_FULL, purpose, retries).await?;
        // A page without a property the mapping reads was edited after that
        // property was deleted or retyped: read everything now, which looks
        // at the schema and says which property it was, rather than show
        // such pages without their dates until the next full read.
        if !results.iter().all(|page| pages::has_mapped_properties(page, mapping)) {
            return self.read_all(secret, mapping, now, retries).await;
        }
        let since = date.as_deref().and_then(http_date).unwrap_or(now);
        let mut tasks = Vec::with_capacity(results.len());
        {
            let mut memo = self.memo();
            for page in &results {
                if let Some((task, date)) = pages::task_of(page, mapping) {
                    memo.dates.insert(task.id.clone(), date);
                    tasks.push(task);
                }
            }
            // More than one read can take: the next one reads everything.
            if more {
                memo.full_needed = true;
            }
        }
        Ok(SyncDelta { sync_token: Cursor { full_ms: previous.full_ms, since_ms: since }.text(), full_sync: false, tasks, ..SyncDelta::default() })
    }

    /// Makes one change; the page as Notion answered, when it could be read.
    async fn make(&self, secret: &str, mapping: &NotionMapping, change: &Change, retries: &Retries) -> Result<Option<Task>, Made> {
        let page_id = pages::page_of(&change.kind);
        if !is_id(page_id) {
            return Err(Made::NotMade("That is not a Notion page.".to_string()));
        }
        // The page's content is what Tickpane shows as the description; it is only read.
        if matches!(change.kind, ChangeKind::Update { description: Some(_), .. }) {
            return Err(Made::NotMade(NO_DESCRIPTION_EDITS.to_string()));
        }
        let old = if pages::sets_a_date(&change.kind) { self.date_of(secret, mapping, page_id, retries).await? } else { None };
        let body = pages::change_body(&change.kind, mapping, old.as_ref(), &dates::local_offset_at).map_err(Made::NotMade)?;
        let answer = self.client.call(secret, Method::Patch, &format!("pages/{page_id}"), Some(&body), Purpose::Page, retries).await?;
        Ok(self.remember(&answer.body, mapping))
    }

    /// A page's date as it is, for keeping its end: as last read, or asked for.
    async fn date_of(&self, secret: &str, mapping: &NotionMapping, page_id: &str, retries: &Retries) -> Result<Option<NotionDate>, Made> {
        let known = self.memo().dates.get(page_id).cloned();
        if let Some(known) = known {
            return Ok(known);
        }
        let answer = self.client.call(secret, Method::Get, &format!("pages/{page_id}"), None, Purpose::Page, retries).await?;
        let page: Value = serde_json::from_str(&answer.body).map_err(|error| Made::Failed(ApiError::Server(format!("its answer could not be read ({error})"))))?;
        Ok(pages::task_of(&page, mapping).and_then(|(_, date)| date))
    }

    /// Reads a page Notion answered with as a task, and keeps its date.
    fn remember(&self, body: &str, mapping: &NotionMapping) -> Option<Task> {
        let page: Value = serde_json::from_str(body).ok()?;
        let (task, date) = pages::task_of(&page, mapping)?;
        self.memo().dates.insert(task.id.clone(), date);
        Some(task)
    }

    /// Makes the changes one after another. A change Notion or the mapping
    /// refuses is noted and the next one made; anything else stops them all,
    /// and then none counts as made. Every change sets a value, so making one
    /// again is harmless. `retries` says whether the requests keep the spacing.
    async fn make_all(&self, secret: &str, changes: &[Change], retries: Retries) -> Result<(Vec<Task>, Refusals), ApiError> {
        // What cannot be made names the properties as they are called now.
        let mapping = self.named_now(&self.mapped()?);
        let (mut tasks, mut refused) = (Vec::new(), Refusals::new());
        for change in changes {
            match self.make(secret, &mapping, change, &retries).await {
                Ok(Some(task)) => tasks.push(task),
                Ok(None) => {}
                Err(Made::Refused(reason)) => refused.insert(change.id.clone(), reason),
                Err(Made::NotMade(reason)) => refused.insert_here(change.id.clone(), reason),
                Err(Made::Failed(error)) => return Err(error),
            }
        }
        Ok((tasks, refused))
    }

    /// The mapping with each property under the name it has now, as the last
    /// full read found the schema; the saved names where it is not known.
    fn named_now(&self, mapping: &NotionMapping) -> NotionMapping {
        let schema = self.memo().schema.clone().filter(|schema| same_source(&schema.data_source_id, &mapping.data_source_id));
        match schema {
            Some(schema) => mapping::named_now(mapping, &schema),
            None => mapping.clone(),
        }
    }

    /// The schema for the status filters: as the last full read found it, or
    /// read now. A checkbox needs none.
    async fn schema_for(&self, secret: &str, mapping: &NotionMapping, retries: &Retries) -> Result<Schema, ApiError> {
        let known = self.memo().schema.clone().filter(|schema| same_source(&schema.data_source_id, &mapping.data_source_id));
        if let Some(schema) = known {
            return Ok(schema);
        }
        if let DoneMapping::Checkbox { .. } = mapping.done {
            return Ok(Schema {
                data_source_id: mapping.data_source_id.clone(),
                database_id: mapping.database_id.clone(),
                name: mapping.database_name.clone(),
                properties: Vec::new(),
                relations: HashMap::new(),
            });
        }
        Ok(self.read_schema(secret, &mapping.data_source_id, Some(&mapping.database_name), retries).await?.0)
    }
}

fn same_source(a: &str, b: &str) -> bool {
    pages::same_notion_id(a, b)
}

/// The integration's user id in the answer of `GET /v1/users/me`.
fn bot_of(body: &str) -> Bot {
    let id = serde_json::from_str::<Value>(body).ok().and_then(|user| user.get("id").and_then(Value::as_str).map(str::trim).filter(|id| !id.is_empty()).map(str::to_string));
    id.map_or(Bot::Unknown, Bot::Id)
}

/// A mapping that no longer fits the database: what to change, and where.
fn remap(problem: String) -> ApiError {
    ApiError::Setup(format!("{problem} Choose the properties again in Settings → Source."))
}

/// A search result that is a data source in use.
fn database_of(value: &Value) -> Option<NotionDatabase> {
    if value.get("object")?.as_str()? != "data_source" {
        return None;
    }
    let gone = |name: &str| value.get(name).and_then(Value::as_bool).unwrap_or(false);
    if gone("in_trash") || gone("archived") {
        return None;
    }
    let name: String = value.get("title").and_then(Value::as_array).map(|items| items.iter().map(blocks::plain_of).collect()).unwrap_or_default();
    Some(NotionDatabase {
        data_source_id: value.get("id")?.as_str()?.to_string(),
        database_id: value.pointer("/parent/database_id").and_then(Value::as_str).unwrap_or_default().to_string(),
        name: if name.trim().is_empty() { "Untitled".to_string() } else { name.trim().to_string() },
    })
}

/// What Notion can do, which depends on what the mapping holds.
pub fn capabilities_of(mapping: Option<&NotionMapping>) -> Capabilities {
    Capabilities {
        projects: mapping.is_some_and(|mapping| mapping.project.is_some()),
        labels: mapping.is_some_and(|mapping| mapping.tags.is_some()),
        priorities: mapping.is_some_and(|mapping| mapping.priority.as_ref().is_some_and(|priority| !priority.levels.is_empty())),
        times_of_day: true,
        repeating: false,
        subtasks: false,
        descriptions: Descriptions::OnDemand,
        natural_language_add: false,
        completed_today: true,
        filters: false,
        edit_descriptions: false,
        choose_project_on_add: false,
        move_tasks: true,
    }
}

/// A Notion page id, with or without its dashes: 32 hexadecimal digits.
fn page_id_without_dashes(id: &str) -> Option<String> {
    let bare: String = id.chars().filter(|character| *character != '-').collect();
    (bare.len() == 32 && bare.chars().all(|character| character.is_ascii_hexdigit()) && id.len() <= 36).then_some(bare)
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

impl Source for NotionSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Notion
    }

    fn capabilities(&self) -> Capabilities {
        capabilities_of(self.held().as_ref())
    }

    /// Nothing can be read before a database is chosen. A mapping that no
    /// longer fits is found by the next full read.
    fn setup_needed(&self) -> Option<String> {
        self.held().is_none().then(|| CHOOSE_DATABASE.to_string())
    }

    /// Asks who the token belongs to: accepted means it works. The answer
    /// names the integration, whose pages `find_added` looks for.
    fn check<'a>(&'a self, secret: &'a str) -> Fut<'a, Result<Option<SyncDelta>, ApiError>> {
        Box::pin(async move {
            let answer = self.client.call(secret, Method::Get, "users/me", None, Purpose::Other, &Retries::default()).await?;
            *self.bot() = Some(bot_of(&answer.body));
            Ok(None)
        })
    }

    fn sync<'a>(&'a self, secret: &'a str, cursor: &'a str) -> Fut<'a, Result<SyncDelta, ApiError>> {
        Box::pin(async move {
            let mapping = self.mapped()?;
            let now = now_ms();
            let retries = Retries::default();
            let full_needed = self.memo().full_needed;
            match Cursor::parse(cursor).filter(|previous| !full_needed && !previous.full_due(now)) {
                Some(previous) => self.read_changes(secret, &mapping, previous, now, &retries).await,
                None => self.read_all(secret, &mapping, now, &retries).await,
            }
        })
    }

    /// Each change is one request; the pages Notion answers with are the
    /// delta, and the cursor stays where it was, for the next read. Nothing
    /// else is read, so the delta does not count as a sync.
    fn apply<'a>(&'a self, secret: &'a str, cursor: &'a str, changes: &'a [Change]) -> Fut<'a, Result<(SyncDelta, Refusals), ApiError>> {
        Box::pin(async move {
            let (tasks, refused) = self.make_all(secret, changes, Retries::default()).await?;
            Ok((SyncDelta { sync_token: cursor.to_string(), full_sync: false, tasks, writes_only: true, ..SyncDelta::default() }, refused))
        })
    }

    /// For when the app is closing or the tasks are about to go: the changes
    /// go out without the spacing, which Notion allows for a short burst,
    /// until Notion first asks to slow down.
    fn send<'a>(&'a self, secret: &'a str, changes: &'a [Change]) -> Fut<'a, Result<Refusals, ApiError>> {
        Box::pin(async move { self.make_all(secret, changes, Retries::burst()).await.map(|(_, refused)| refused) })
    }

    /// A page with the name, the date when there is one, open, and in the
    /// project when there is one and projects are mapped.
    /// Notion takes no key that would keep a page from being made twice; the
    /// key is not sent. `find_added` looks for a page an attempt made.
    fn add<'a>(&'a self, secret: &'a str, task: NewTask, _key: &'a str) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async move {
            let mapping = self.mapped()?;
            let body = pages::create_body(&task, &mapping, &dates::local_offset_at).map_err(|message| ApiError::Rejected { status: 400, message })?;
            let answer = self.client.call(secret, Method::Post, "pages", Some(&body), Purpose::Create(&mapping.database_name), &Retries::default()).await?;
            Ok(self.remember(&answer.body, &mapping))
        })
    }

    /// The page an add whose answer was lost made, if it did: the newest page
    /// of the mapped database named exactly as the add names it, created from
    /// the minute of `since_ms` on, by this integration, and not `known`.
    /// One `GET /v1/users/me` the first time (the integration's id is kept),
    /// then a query of a few pages at a time, the newest first, spaced as
    /// every request. A page that is done by now counts: it was made.
    fn find_added<'a>(&'a self, secret: &'a str, task: &'a NewTask, since_ms: u64, known: &'a HashSet<String>) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(self.added(secret, task, since_ms, known))
    }

    /// Notion has no filter queries; the pages offer none for it.
    fn filter<'a>(&'a self, _secret: &'a str, _query: &'a str) -> Fut<'a, Result<Vec<Task>, ApiError>> {
        Box::pin(async { Err(ApiError::Rejected { status: 400, message: "Filters are not available for Notion".to_string() }) })
    }

    /// The done pages last edited in the window: Notion records no time of
    /// completion, so the last edit stands for it.
    fn completed_between<'a>(&'a self, secret: &'a str, since_ms: u64, until_ms: u64) -> Fut<'a, Result<Vec<CompletedTask>, ApiError>> {
        Box::pin(async move {
            let mapping = self.mapped()?;
            let retries = Retries::default();
            let schema = self.schema_for(secret, &mapping, &retries).await?;
            let filter = pages::completed_filter(&mapping, &schema, since_ms, until_ms).map_err(remap)?;
            let mapped = mapping::mapped_words(&mapping);
            let purpose = Purpose::Pages { database: Some(mapping.database_name.as_str()), mapped: &mapped };
            let (results, _, _) = self.query(secret, &mapping.data_source_id, Some(&filter), &pages::by_edit_newest_first(), MAX_PAGES_COMPLETED, purpose, &retries).await?;
            Ok(results
                .iter()
                .filter_map(|page| {
                    let (task, _) = pages::task_of(page, &mapping)?;
                    let completed_at = page.get("last_edited_time").and_then(Value::as_str).and_then(parse_instant);
                    Some(CompletedTask { task, completed_at })
                })
                .collect())
        })
    }

    /// The page's top-level blocks as text, kept for two minutes.
    fn description<'a>(&'a self, secret: &'a str, task_id: &'a str) -> Fut<'a, Result<Option<String>, ApiError>> {
        Box::pin(async move {
            if !is_id(task_id) {
                return Err(ApiError::Rejected { status: 400, message: "That is not a Notion page".to_string() });
            }
            let kept = self.memo().descriptions.get(task_id).filter(|(at, _)| at.elapsed() < DESCRIPTION_KEPT).map(|(_, text)| text.clone());
            if let Some(text) = kept {
                return Ok(text);
            }
            let path = format!("blocks/{task_id}/children?page_size=100");
            let answer = self.client.call(secret, Method::Get, &path, None, Purpose::Page, &Retries::default()).await?;
            let list = pages::list_of(&answer.body).map_err(ApiError::Server)?;
            let text = blocks::text_of(&list.results, list.next.is_some());
            let mut memo = self.memo();
            memo.descriptions.retain(|_, (at, _)| at.elapsed() < DESCRIPTION_KEPT);
            memo.descriptions.insert(task_id.to_string(), (Instant::now(), text.clone()));
            Ok(text)
        })
    }

    fn app_scheme(&self) -> Option<&'static str> {
        Some(APP_SCHEME)
    }

    /// The page on notion.so, or in the desktop app when it is installed.
    fn task_link(&self, task_id: &str, app_installed: bool) -> Result<String, String> {
        let id = page_id_without_dashes(task_id).ok_or("That is not a Notion page.")?;
        Ok(if app_installed { format!("{APP_SCHEME}://{WEB_PAGE_BASE}{id}") } else { format!("https://{WEB_PAGE_BASE}{id}") })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::notion::client::script::{self, Script};
    use crate::notion::client::Reply;
    use crate::notion::mapping::tests::{BOARD, TASKS};
    use crate::source::model::{DueInput, FULL_SYNC_TOKEN};

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    fn property(id: &str, name: &str) -> PropertyRef {
        PropertyRef { id: id.into(), name: name.into() }
    }

    fn board() -> NotionMapping {
        NotionMapping {
            data_source_id: "ds1".into(),
            database_id: "db1".into(),
            database_name: "Board".into(),
            title: property("title", "Task"),
            date: property("a%3Fb", "When"),
            done: DoneMapping::Status {
                property: property("st", "Status"),
                done_option_ids: vec!["o-done".into(), "o-archived".into()],
                set_done_option_id: "o-done".into(),
                set_open_option_id: "o-todo".into(),
            },
            priority: Some(PriorityMapping { property: property("pr", "Priority"), levels: vec![PriorityLevel { option_id: "o-urgent".into(), level: 1 }] }),
            project: Some(ProjectMapping { kind: ProjectKind::Relation, property: property("rel", "Project") }),
            tags: None,
        }
    }

    #[test]
    fn the_mapping_has_the_shape_the_pages_send() {
        let value = serde_json::to_value(board()).unwrap();
        assert_eq!(
            value,
            json!({
                "dataSourceId": "ds1", "databaseId": "db1", "databaseName": "Board",
                "title": { "id": "title", "name": "Task" },
                "date": { "id": "a%3Fb", "name": "When" },
                "done": {
                    "kind": "status", "property": { "id": "st", "name": "Status" },
                    "doneOptionIds": ["o-done", "o-archived"], "setDoneOptionId": "o-done", "setOpenOptionId": "o-todo"
                },
                "priority": { "property": { "id": "pr", "name": "Priority" }, "levels": [{ "optionId": "o-urgent", "level": 1 }] },
                "project": { "kind": "relation", "property": { "id": "rel", "name": "Project" } },
                "tags": null
            })
        );
        assert_eq!(serde_json::from_value::<NotionMapping>(value).unwrap(), board());
        let checkbox: DoneMapping = serde_json::from_value(json!({ "kind": "checkbox", "property": { "id": "d", "name": "Done" } })).unwrap();
        assert_eq!(checkbox, DoneMapping::Checkbox { property: property("d", "Done") });
    }

    #[test]
    fn what_notion_can_do_follows_the_mapping() {
        let none = capabilities_of(None);
        assert!(!none.projects && !none.labels && !none.priorities);
        assert!(none.times_of_day && none.completed_today);
        assert!(!none.repeating && !none.subtasks && !none.natural_language_add && !none.filters);
        assert_eq!(none.descriptions, Descriptions::OnDemand);

        let mapped = capabilities_of(Some(&board()));
        assert!(mapped.projects && mapped.priorities && !mapped.labels);
        let no_levels = NotionMapping { priority: Some(PriorityMapping { property: property("pr", "Priority"), levels: vec![] }), ..board() };
        assert!(!capabilities_of(Some(&no_levels)).priorities);

        let source = NotionSource::new(None).unwrap();
        assert!(!source.capabilities().projects);
        source.set_mapping(Some(board()));
        assert!(source.capabilities().projects);
        assert_eq!(source.mapping(), Some(board()));
    }

    #[test]
    fn without_a_database_nothing_is_read_and_the_unit_tests_never_reach_notion() {
        let source = NotionSource::new(None).unwrap();
        assert_eq!(source.setup_needed().as_deref(), Some(CHOOSE_DATABASE));
        let setup = |result: Result<(), ApiError>| matches!(result, Err(ApiError::Setup(message)) if message == CHOOSE_DATABASE);
        assert!(setup(run(source.sync("secret", FULL_SYNC_TOKEN)).map(|_| ())));
        assert!(setup(run(source.apply("secret", "*", &[Change::close("p1")])).map(|_| ())));
        assert!(setup(run(source.send("secret", &[Change::close("p1")])).map(|_| ())));
        assert!(setup(run(source.add("secret", NewTask { text: "x".into(), due: None, project_id: None, ..NewTask::default() }, "key")).map(|_| ())));
        assert!(setup(run(source.completed_between("secret", 0, 1)).map(|_| ())));
        assert!(matches!(run(source.filter("secret", "today")), Err(ApiError::Rejected { .. })));
        // A source made the ordinary way in a unit test sends nothing anywhere.
        let unsent = |result: Result<(), ApiError>| matches!(result, Err(ApiError::Network(reason)) if reason == "unit tests make no requests to Notion");
        assert!(unsent(run(source.check("secret")).map(|_| ())));
        assert!(unsent(run(source.databases("secret")).map(|_| ())));
        assert!(unsent(run(source.description("secret", "p1")).map(|_| ())));
        source.set_mapping(Some(board()));
        assert_eq!(source.setup_needed(), None);
        assert_eq!(source.kind(), SourceKind::Notion);
    }

    #[test]
    fn a_page_opens_on_notion_so_or_in_the_app() {
        let source = NotionSource::new(None).unwrap();
        assert_eq!(source.app_scheme(), Some("notion"));
        let id = "1429989f-e8ac-4eff-bc8f-57f56486db54";
        assert_eq!(source.task_link(id, false).unwrap(), "https://www.notion.so/1429989fe8ac4effbc8f57f56486db54");
        assert_eq!(source.task_link(id, true).unwrap(), "notion://www.notion.so/1429989fe8ac4effbc8f57f56486db54");
        assert!(crate::links::checked(&source.task_link(id, true).unwrap(), source.app_scheme()).is_ok());
        for odd in ["", "abc", "1429989f-e8ac-4eff-bc8f-57f56486db5g", "1429989f/e8ac4effbc8f57f56486db54", "-----1429989fe8ac4effbc8f57f56486db54"] {
            assert!(source.task_link(odd, false).is_err(), "{odd:?}");
        }
    }

    // ------------------------------------------------------------ against a script

    fn rich(text: &str) -> Value {
        json!([{ "type": "text", "text": { "content": text, "link": null }, "plain_text": text, "href": null }])
    }

    /// A page of the scripted "Tasks", as Notion returns one.
    fn page(id: &str, title: &str, due: Value, done: bool) -> Value {
        json!({
            "object": "page", "id": id, "created_time": "2026-11-08T10:15:00.000Z", "last_edited_time": "2026-11-11T09:01:00.000Z",
            "in_trash": false, "archived": false,
            "properties": {
                "Name": { "id": "title", "type": "title", "title": rich(title) },
                "Due": { "id": "%3AUPp", "type": "date", "date": due },
                "Done": { "id": "Kq%7BN", "type": "checkbox", "checkbox": done },
                "Priority": { "id": "r%40Bd", "type": "select", "select": { "id": "o-hi", "name": "High", "color": "orange" } },
                "Project": { "id": "h%5DwZ", "type": "select", "select": { "id": "o-work", "name": "Work", "color": "blue" } },
                "Tags": { "id": "%3FmLs", "type": "multi_select", "multi_select": [] }
            }
        })
    }

    fn list(results: Vec<Value>, next: Option<&str>) -> Value {
        json!({ "object": "list", "results": results, "next_cursor": next, "has_more": next.is_some(), "type": "page_or_data_source" })
    }

    fn dated(reply: Reply, date: &str) -> Reply {
        Reply { date: Some(date.to_string()), ..reply }
    }

    fn tasks_mapping() -> NotionMapping {
        mapping::suggest(&mapping::schema_of(TASKS).unwrap()).0
    }

    fn scripted(mapping: Option<NotionMapping>, script: &Arc<Script>) -> NotionSource {
        NotionSource::with_transport(mapping, script.clone(), script::QUICK)
    }

    #[test]
    fn a_full_read_pages_through_and_the_next_read_asks_only_for_what_changed() {
        let day = json!({ "start": "2026-11-12", "end": null, "time_zone": null });
        let script = Arc::new(
            Script::new().on(Method::Get, "data_sources/ds-tasks", vec![dated(script::ok_text(TASKS), "Wed, 11 Nov 2026 21:15:03 GMT")]).on(
                Method::Post,
                "data_sources/ds-tasks/query",
                vec![
                    script::ok(list(vec![page("p-1", "First", day.clone(), false), page("p-2", "Second", Value::Null, false)], Some("c2"))),
                    script::ok(list(vec![page("p-3", "Third", day.clone(), false)], None)),
                    dated(script::ok(list(vec![page("p-2", "Second, renamed", Value::Null, false), page("p-1", "First", day.clone(), true)], None)), "Wed, 11 Nov 2026 21:20:00 GMT"),
                ],
            ),
        );
        let source = scripted(Some(tasks_mapping()), &script);
        let full = run(source.sync("secret", FULL_SYNC_TOKEN)).unwrap();
        assert!(full.full_sync);
        let ids: Vec<&str> = full.tasks.iter().map(|task| task.id.as_str()).collect();
        assert_eq!(ids, ["p-1", "p-2", "p-3"]);
        assert_eq!(full.tasks[0].priority, 3);
        assert_eq!(full.tasks[0].project_id.as_deref(), Some("o-work"));
        let projects: Vec<&str> = full.projects.iter().map(|project| project.name.as_str()).collect();
        assert_eq!(projects, ["Home", "Work", "Errands"]);
        assert_eq!(full.labels.len(), 2);
        assert!(full.sections.is_empty() && full.filters.is_empty());
        let cursor = Cursor::parse(&full.sync_token).unwrap();
        // Since when Notion answered, by its clock.
        assert_eq!(cursor.since_ms, http_date("Wed, 11 Nov 2026 21:15:03 GMT").unwrap());

        let sent = script.sent();
        assert_eq!(sent.len(), 3);
        assert_eq!((sent[0].method, sent[0].path.as_str()), (Method::Get, "data_sources/ds-tasks"));
        assert_eq!(
            sent[1].body.as_ref().unwrap(),
            &json!({ "filter": { "property": "Kq%7BN", "checkbox": { "equals": false } }, "sorts": [{ "timestamp": "created_time", "direction": "ascending" }], "page_size": 100 })
        );
        assert_eq!(sent[2].body.as_ref().unwrap()["start_cursor"], "c2");

        // Within ten minutes: only what was edited since, two minutes back, done or not.
        let changes = run(source.sync("secret", &full.sync_token)).unwrap();
        assert!(!changes.full_sync);
        assert_eq!(changes.tasks.len(), 2);
        assert_eq!(changes.tasks[0].content, "Second, renamed");
        assert!(changes.tasks[1].checked);
        let sent = script.sent();
        assert_eq!(sent.len(), 4);
        assert_eq!(sent[3].body.as_ref().unwrap()["filter"], pages::changed_filter(cursor.since_ms - OVERLAP_MS));
        let next = Cursor::parse(&changes.sync_token).unwrap();
        assert_eq!((next.full_ms, next.since_ms), (cursor.full_ms, http_date("Wed, 11 Nov 2026 21:20:00 GMT").unwrap()));

        // Another mapping: the next read is a full one, however fresh the cursor.
        source.set_mapping(Some(NotionMapping { tags: None, ..tasks_mapping() }));
        let again = run(source.sync("secret", &changes.sync_token)).unwrap();
        assert!(again.full_sync);
        assert!(again.labels.is_empty());
        // A cursor ten minutes old, or one that cannot be read, asks for everything too.
        let old = Cursor { full_ms: now_ms() - pages::FULL_EVERY_MS, since_ms: cursor.since_ms }.text();
        assert!(run(source.sync("secret", &old)).unwrap().full_sync);
        assert!(run(source.sync("secret", "notion1|full=1")).unwrap().full_sync);
        assert!(!run(source.sync("secret", &again.sync_token)).unwrap().full_sync);
    }

    #[test]
    fn a_page_without_a_mapped_property_makes_the_incremental_read_a_full_one_that_names_it() {
        let day = json!({ "start": "2026-11-12", "end": null, "time_zone": null });
        let mut without_due: Value = serde_json::from_str(TASKS).unwrap();
        without_due["properties"].as_object_mut().unwrap().remove("Due");
        let mut edited = page("p-1", "First, edited after Due went", Value::Null, false);
        edited["properties"].as_object_mut().unwrap().remove("Due");
        let script = Arc::new(
            Script::new()
                .on(Method::Get, "data_sources/ds-tasks", vec![script::ok_text(TASKS), script::ok(without_due)])
                .on(Method::Post, "data_sources/ds-tasks/query", vec![script::ok(list(vec![page("p-1", "First", day, false)], None)), script::ok(list(vec![edited], None))]),
        );
        let source = scripted(Some(tasks_mapping()), &script);
        let full = run(source.sync("secret", FULL_SYNC_TOKEN)).unwrap();
        // The page comes without its date: no task without a date is shown, the schema is asked for again and names the property.
        match run(source.sync("secret", &full.sync_token)) {
            Err(ApiError::Setup(message)) => assert!(message.contains("Due"), "{message}"),
            other => panic!("expected the mapping to be found broken, got {other:?}"),
        }
        let sent = script.sent();
        assert_eq!(sent.len(), 4);
        assert_eq!((sent[3].method, sent[3].path.as_str()), (Method::Get, "data_sources/ds-tasks"));
    }

    #[test]
    fn one_read_waits_out_three_rate_limits_in_all() {
        let script = Arc::new(
            Script::new()
                .on(Method::Get, "data_sources/ds-tasks", vec![script::limited("1"), script::limited("1"), script::ok_text(TASKS)])
                .on(Method::Post, "data_sources/ds-tasks/query", vec![script::limited("1"), script::limited("1"), script::ok(list(vec![], None))]),
        );
        let source = scripted(Some(tasks_mapping()), &script);
        assert!(matches!(run(source.sync("secret", FULL_SYNC_TOKEN)), Err(ApiError::RateLimited(Some(1)))));
        assert_eq!(script.sent().len(), 5);
        // The next read has three of its own.
        assert!(run(source.sync("secret", FULL_SYNC_TOKEN)).unwrap().full_sync);
    }

    #[test]
    fn a_relation_reads_its_projects_from_the_related_database() {
        let board = mapping::suggest(&mapping::schema_of(BOARD).unwrap()).0;
        let related = vec![
            json!({ "object": "page", "id": "p-web", "properties": { "Name": { "id": "title", "type": "title", "title": rich("Website launch") } } }),
            json!({ "object": "page", "id": "p-tax", "properties": { "Name": { "id": "title", "type": "title", "title": rich("Taxes") } } }),
        ];
        let script = Arc::new(
            Script::new()
                .on(Method::Get, "data_sources/ds-board", vec![script::ok_text(BOARD)])
                .on(Method::Post, "data_sources/ds-board/query", vec![script::ok(list(vec![], None))])
                .on(Method::Post, "data_sources/ds-projects/query", vec![script::ok(list(related, None)), script::error(404, "object_not_found", "Could not find data_source.")]),
        );
        let source = scripted(Some(board), &script);
        let full = run(source.sync("secret", FULL_SYNC_TOKEN)).unwrap();
        let projects: Vec<(&str, &str)> = full.projects.iter().map(|project| (project.id.as_str(), project.name.as_str())).collect();
        assert_eq!(projects, [("p-web", "Website launch"), ("p-tax", "Taxes")]);
        // The open pages: those in none of the done options, by name.
        let open = script.sent()[1].body.clone().unwrap();
        assert_eq!(open["filter"]["and"][1], json!({ "property": "sT%60k", "status": { "does_not_equal": "Archived" } }));
        // A related database that is not shared leaves the projects unnamed and the read goes on.
        let again = run(source.sync("secret", FULL_SYNC_TOKEN)).unwrap();
        assert!(again.full_sync && again.projects.is_empty());
    }

    #[test]
    fn a_database_that_no_longer_fits_stops_the_reads_with_what_to_change() {
        let without_due = TASKS.replace(r#""Due": { "id": "%3AUPp", "name": "Due", "type": "date", "date": {} },"#, "");
        assert_ne!(without_due, TASKS);
        let script = Arc::new(Script::new().on(
            Method::Get,
            "data_sources/ds-tasks",
            vec![
                script::ok_text(&without_due),
                script::error(404, "object_not_found", "Could not find data_source with ID: ds-tasks."),
                script::error(401, "unauthorized", "API token is invalid."),
                script::error(400, "validation_error", "Could not find property with name or id: %3AUPp."),
            ],
        ));
        let source = scripted(Some(tasks_mapping()), &script);
        let setup = |expected: &str| match run(source.sync("secret", FULL_SYNC_TOKEN)) {
            Err(ApiError::Setup(message)) => assert_eq!(message, expected),
            other => panic!("{other:?}"),
        };
        setup("The property “Due” is no longer in the Notion database “Tasks”. Choose the properties again in Settings → Source.");
        setup("The Notion database “Tasks” is not shared with the Tickpane integration any more. In Notion, open it, choose ··· → Connections and add the integration, or choose another database in Settings.");
        assert!(matches!(run(source.sync("secret", FULL_SYNC_TOKEN)), Err(ApiError::Unauthorized)));
        setup("Notion could not read the database “Tasks” with the properties chosen for it (Could not find property with name or id: %3AUPp). Choose them again in Settings → Source.");
        // No query was sent: the schema came first each time.
        assert!(script.sent().iter().all(|sent| sent.method == Method::Get));
    }

    #[test]
    fn changes_go_out_one_request_each_and_refusals_are_by_change() {
        let range = json!({ "start": "2026-11-12", "end": "2026-11-14", "time_zone": null });
        let moved = json!({ "start": "2026-11-13", "end": "2026-11-14", "time_zone": null });
        let script = Arc::new(
            Script::new()
                .on(Method::Patch, "pages/p-1", vec![script::ok(page("p-1", "First", Value::Null, true))])
                .on(Method::Get, "pages/p-2", vec![script::ok(page("p-2", "Second", range, false))])
                .on(Method::Patch, "pages/p-2", vec![script::ok(page("p-2", "Second", moved, false))])
                .on(Method::Patch, "pages/p-3", vec![script::error(400, "validation_error", "Project is expected to be select.")])
                .on(Method::Patch, "pages/p-5", vec![script::error(404, "object_not_found", "Could not find page with ID: p-5.")]),
        );
        let source = scripted(Some(tasks_mapping()), &script);
        let day = DueInput { date: "2026-11-13".into(), timezone: None, string: None, lang: None, is_recurring: false };
        let changes = [
            Change::close("p-1"),
            Change::update("p-2", None, None, None, Some(Some(&day))).unwrap(),
            Change::move_to_project("p-3", "o-work"),
            Change::update("p-4", Some(&"x".repeat(2_001)), None, None, None).unwrap(),
            Change::uncomplete("p-5"),
            Change::close("../users"),
        ];
        let cursor = "notion1|full=1|since=2026-11-11T21:13:00Z";
        let (delta, refused) = run(source.apply("secret", cursor, &changes)).unwrap();
        assert_eq!(delta.sync_token, cursor);
        assert!(!delta.full_sync);
        let answered: Vec<(&str, bool)> = delta.tasks.iter().map(|task| (task.id.as_str(), task.checked)).collect();
        assert_eq!(answered, [("p-1", true), ("p-2", false)]);
        assert_eq!(refused.len(), 4);
        assert_eq!(refused[changes[2].id()], "Project is expected to be select.");
        assert_eq!(refused[changes[3].id()], "Notion takes names of up to 2,000 characters, and this one has 2001.");
        assert!(refused[changes[4].id()].starts_with("Notion could not find that page"));
        assert_eq!(refused[changes[5].id()], "That is not a Notion page.");

        let sent = script.sent();
        let paths: Vec<String> = sent.iter().map(|each| format!("{:?} {}", each.method, each.path)).collect();
        // Nothing for the name that is too long, nor for what is no page id.
        assert_eq!(paths, ["Patch pages/p-1", "Get pages/p-2", "Patch pages/p-2", "Patch pages/p-3", "Patch pages/p-5"]);
        assert_eq!(sent[0].body.as_ref().unwrap(), &json!({ "properties": { "Kq%7BN": { "checkbox": true } } }));
        // The end of the range stays: it is after the new start.
        assert_eq!(sent[2].body.as_ref().unwrap(), &json!({ "properties": { "%3AUPp": { "date": { "start": "2026-11-13", "end": "2026-11-14" } } } }));

        // The date is known now: moving it again asks nothing first, and past the end drops the end.
        let later = DueInput { date: "2026-11-20".into(), ..day };
        let refused = run(source.send("secret", &[Change::update("p-2", None, None, None, Some(Some(&later))).unwrap()])).unwrap();
        assert!(refused.is_empty());
        let sent = script.sent();
        assert_eq!(sent.len(), 6);
        assert_eq!(sent[5].body.as_ref().unwrap(), &json!({ "properties": { "%3AUPp": { "date": { "start": "2026-11-20" } } } }));
    }

    #[test]
    fn a_description_change_is_refused_before_anything_is_sent() {
        let script = Arc::new(Script::new());
        let source = scripted(Some(tasks_mapping()), &script);
        let change = Change::update("p-1", Some("Renamed"), Some("New notes"), None, None).unwrap();
        let refused = run(source.send("secret", std::slice::from_ref(&change))).unwrap();
        assert_eq!(refused[change.id()], "Notion page content cannot be edited from Tickpane.");
        assert!(refused.made_here(change.id()));
        assert!(script.sent().is_empty());
        assert!(!source.capabilities().edit_descriptions && !source.capabilities().choose_project_on_add);
    }

    #[test]
    fn what_cannot_be_made_is_refused_before_sending_under_the_name_the_property_has_now() {
        // "Priority" has been renamed "Prio" in Notion since it was mapped, and only P1 has an option.
        let renamed = TASKS.replace(r#""Priority": { "id": "r%40Bd", "name": "Priority""#, r#""Prio": { "id": "r%40Bd", "name": "Prio""#);
        assert_ne!(renamed, TASKS);
        let mut mapping = tasks_mapping();
        mapping.priority = Some(PriorityMapping { property: property("r%40Bd", "Priority"), levels: vec![PriorityLevel { option_id: "o-urg".into(), level: 1 }] });
        let routes = Arc::new(
            Script::new()
                .on(Method::Get, "data_sources/ds-tasks", vec![script::ok_text(&renamed)])
                .on(Method::Post, "data_sources/ds-tasks/query", vec![script::ok(list(vec![], None))])
                .on(Method::Patch, "pages/p-2", vec![script::error(400, "validation_error", "Project is expected to be select.")]),
        );
        let source = scripted(Some(mapping), &routes);
        let to_p2 = || Change::update("p-1", None, None, Some(3), None).unwrap();

        // Before a full read the schema is not known: the name it was saved with.
        let early = to_p2();
        let refused = run(source.send("secret", std::slice::from_ref(&early))).unwrap();
        assert_eq!(refused[early.id()], "No option of “Priority” stands for P2.");
        assert!(refused.made_here(early.id()));

        run(source.sync("secret", FULL_SYNC_TOKEN)).unwrap();
        let changes = [to_p2(), Change::close("../users"), Change::move_to_project("p-2", "o-work")];
        let (delta, refused) = run(source.apply("secret", "notion1|full=1|since=2026-11-11T21:13:00Z", &changes)).unwrap();
        assert_eq!(refused[changes[0].id()], "No option of “Prio” stands for P2.");
        assert!(refused.made_here(changes[0].id()) && refused.made_here(changes[1].id()));
        // What Notion refuses is Notion's.
        assert_eq!(refused[changes[2].id()], "Project is expected to be select.");
        assert!(!refused.made_here(changes[2].id()));
        // Only the move was sent, and the answers read nothing else.
        let patches: Vec<String> = routes.sent().into_iter().filter(|sent| sent.method == Method::Patch).map(|sent| sent.path).collect();
        assert_eq!(patches, ["pages/p-2"]);
        assert!(delta.writes_only && delta.tasks.is_empty());
    }

    #[test]
    fn a_refused_page_query_is_for_settings_only_when_it_names_a_mapped_property() {
        let routes = Arc::new(
            Script::new().on(Method::Get, "data_sources/ds-tasks", vec![script::ok_text(TASKS)]).on(
                Method::Post,
                "data_sources/ds-tasks/query",
                vec![
                    script::error(400, "validation_error", "Could not find sort property with name or id: Created."),
                    script::error(400, "validation_error", "Could not find property with name or id: Kq%7BN."),
                ],
            ),
        );
        let source = scripted(Some(tasks_mapping()), &routes);
        // "Created" is not mapped: a refusal of that read, not something to change in Settings.
        assert!(matches!(run(source.sync("secret", FULL_SYNC_TOKEN)), Err(ApiError::Rejected { status: 400, .. })));
        // The done checkbox is.
        match run(source.sync("secret", FULL_SYNC_TOKEN)) {
            Err(ApiError::Setup(message)) => assert!(message.contains("Kq%7BN") && message.ends_with("Choose them again in Settings → Source."), "{message}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_last_ticks_go_out_without_the_spacing_and_other_changes_keep_it() {
        let ids = ["p-1", "p-2", "p-3", "p-4", "p-5", "p-6"];
        let routes = ids.iter().fold(Script::new(), |routes, id| routes.on(Method::Patch, &format!("pages/{id}"), vec![script::ok(page(id, "Done", Value::Null, true))]));
        let routes = Arc::new(routes);
        let gap = Duration::from_millis(50);
        let source = NotionSource::with_transport(Some(tasks_mapping()), routes.clone(), Pace { gap, second: Duration::from_millis(1) });
        let closes: Vec<Change> = ids.iter().map(|id| Change::close(id)).collect();

        let started = Instant::now();
        assert!(run(source.send("secret", &closes)).unwrap().is_empty());
        let burst = started.elapsed();
        // Six requests in far less than the five gaps they would otherwise wait.
        assert!(burst < gap * 3, "{burst:?}");
        assert_eq!(routes.sent().len(), 6);

        // Changes made while the widget runs keep the spacing.
        let started = Instant::now();
        let (delta, refused) = run(source.apply("secret", "*", &closes)).unwrap();
        assert!(refused.is_empty() && delta.tasks.len() == 6);
        assert!(started.elapsed() >= gap * 5, "{:?}", started.elapsed());
    }

    #[test]
    fn trouble_reaching_notion_stops_the_changes_so_that_they_are_tried_again() {
        let script = Arc::new(
            Script::new()
                .on(Method::Patch, "pages/p-1", vec![script::ok(page("p-1", "First", Value::Null, true))])
                .on(Method::Patch, "pages/p-2", vec![script::error(503, "service_unavailable", "Unavailable.")]),
        );
        let source = scripted(Some(tasks_mapping()), &script);
        let changes = [Change::close("p-1"), Change::close("p-2"), Change::close("p-3")];
        assert!(matches!(run(source.apply("secret", "*", &changes)), Err(ApiError::Server(message)) if message == "it answered 503"));
        assert!(matches!(run(source.send("secret", &changes)), Err(ApiError::Server(_))));
        // The third was not tried.
        assert!(!script.sent().iter().any(|sent| sent.path == "pages/p-3"));
    }

    #[test]
    fn a_task_is_added_as_a_page_of_the_database() {
        let due = DueInput { date: "2026-11-12".into(), timezone: None, string: None, lang: None, is_recurring: false };
        let script = Arc::new(
            Script::new()
                .on(Method::Post, "pages", vec![script::ok(page("p-new", "Buy milk", json!({ "start": "2026-11-12" }), false)), script::error(404, "object_not_found", "Could not find data_source.")]),
        );
        let source = scripted(Some(tasks_mapping()), &script);
        let task = run(source.add("secret", NewTask { text: "Buy milk".into(), due: Some(due.clone()), project_id: Some("o-err".into()), ..NewTask::default() }, "key")).unwrap().unwrap();
        assert_eq!((task.id.as_str(), task.content.as_str()), ("p-new", "Buy milk"));
        assert_eq!(task.due.unwrap().date, "2026-11-12");
        let body = script.sent()[0].body.clone().unwrap();
        assert_eq!(body["parent"], json!({ "type": "data_source_id", "data_source_id": "ds-tasks" }));
        assert_eq!(body["properties"]["h%5DwZ"], json!({ "select": { "id": "o-err" } }));
        assert_eq!(body["properties"]["Kq%7BN"], json!({ "checkbox": false }));
        // Not shared any more: something to change in Settings.
        assert!(matches!(run(source.add("secret", NewTask { text: "Again".into(), due: None, project_id: None, ..NewTask::default() }, "key")), Err(ApiError::Setup(message)) if message.contains("“Tasks” is not shared")));
        // Refused before anything is sent.
        let long = NewTask { text: "x".repeat(2_001), due: None, project_id: None, ..NewTask::default() };
        assert!(matches!(run(source.add("secret", long, "key")), Err(ApiError::Rejected { message, .. }) if message.starts_with("Notion takes names")));
        assert_eq!(script.sent().len(), 2);
    }

    #[test]
    fn done_today_is_the_done_pages_edited_in_the_window() {
        let mut done = page("p-9", "Pay the bill", Value::Null, true);
        done["last_edited_time"] = json!("2026-11-11T08:30:00.000Z");
        let script = Arc::new(Script::new().on(Method::Post, "data_sources/ds-tasks/query", vec![script::ok(list(vec![done], None))]));
        let source = scripted(Some(tasks_mapping()), &script);
        let (since, until) = (parse_instant("2026-11-10T00:00:00Z").unwrap(), parse_instant("2026-11-11T23:00:00Z").unwrap());
        let completed = run(source.completed_between("secret", since, until)).unwrap();
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].task.content, "Pay the bill");
        assert!(completed[0].task.checked);
        assert_eq!(completed[0].completed_at, parse_instant("2026-11-11T08:30:00Z"));
        // A checkbox needs no schema: one request, the newest first.
        let sent = script.sent();
        assert_eq!(sent.len(), 1);
        let body = sent[0].body.clone().unwrap();
        assert_eq!(body["filter"], pages::completed_filter(&tasks_mapping(), &mapping::schema_of(TASKS).unwrap(), since, until).unwrap());
        assert_eq!(body["sorts"], pages::by_edit_newest_first());

        // A status needs the names of its options: the schema is read first.
        let board = mapping::suggest(&mapping::schema_of(BOARD).unwrap()).0;
        let script = Arc::new(
            Script::new()
                .on(Method::Get, "data_sources/ds-board", vec![script::ok_text(BOARD)])
                .on(Method::Post, "data_sources/ds-board/query", vec![script::ok(list(vec![], None))]),
        );
        let source = scripted(Some(board), &script);
        assert!(run(source.completed_between("secret", since, until)).unwrap().is_empty());
        let sent = script.sent();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1].body.as_ref().unwrap()["filter"]["and"][0]["or"][0], json!({ "property": "sT%60k", "status": { "equals": "Done" } }));
    }

    #[test]
    fn a_description_is_read_when_asked_and_kept_for_a_while() {
        let paragraph = json!({ "object": "block", "type": "paragraph", "has_children": false, "paragraph": { "rich_text": rich("Bring the receipts") } });
        let script = Arc::new(
            Script::new()
                .on(Method::Get, "blocks/p-1/children", vec![script::ok(list(vec![paragraph], Some("more")))])
                .on(Method::Get, "blocks/p-2/children", vec![script::ok(list(vec![], None))]),
        );
        let source = scripted(Some(tasks_mapping()), &script);
        assert_eq!(run(source.description("secret", "p-1")).unwrap().as_deref(), Some("Bring the receipts\n\nMore in Notion."));
        assert_eq!(run(source.description("secret", "p-1")).unwrap().as_deref(), Some("Bring the receipts\n\nMore in Notion."));
        assert_eq!(run(source.description("secret", "p-2")).unwrap(), None);
        let sent = script.sent();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].path, "blocks/p-1/children?page_size=100");
        assert!(matches!(run(source.description("secret", "a/b")), Err(ApiError::Rejected { .. })));
    }

    #[test]
    fn the_settings_page_gets_the_databases_and_a_suggestion() {
        let tasks = json!({ "object": "data_source", "id": "ds-tasks", "title": rich("Tasks"), "parent": { "type": "database_id", "database_id": "db-tasks" } });
        let untitled = json!({ "object": "data_source", "id": "ds-x", "title": [], "parent": { "type": "database_id", "database_id": "db-x" } });
        let trashed = json!({ "object": "data_source", "id": "ds-old", "title": rich("Old"), "in_trash": true });
        let script = Arc::new(
            Script::new()
                .on(Method::Post, "search", vec![script::ok(list(vec![tasks, json!({ "object": "page", "id": "p-1" })], Some("c2"))), script::ok(list(vec![untitled, trashed], None))])
                .on(Method::Get, "data_sources/ds-board", vec![script::ok_text(BOARD)]),
        );
        let source = scripted(None, &script);
        let databases = run(source.databases("secret")).unwrap();
        assert_eq!(
            databases,
            [
                NotionDatabase { data_source_id: "ds-tasks".into(), database_id: "db-tasks".into(), name: "Tasks".into() },
                NotionDatabase { data_source_id: "ds-x".into(), database_id: "db-x".into(), name: "Untitled".into() },
            ]
        );
        let sent = script.sent();
        assert_eq!(sent[0].body.as_ref().unwrap(), &json!({ "filter": { "property": "object", "value": "data_source" }, "page_size": 100 }));
        assert_eq!(sent[1].body.as_ref().unwrap()["start_cursor"], "c2");

        let schema = run(source.schema("secret", "ds-board")).unwrap();
        assert_eq!((schema.name.as_str(), schema.database_id.as_str(), schema.properties.len()), ("Board", "db-board", 4));
        assert!(matches!(schema.suggested.done, DoneMapping::Status { .. }));
        assert!(schema.problems.is_empty());
        assert!(matches!(run(source.schema("secret", "../pages")), Err(ApiError::Setup(_))));
    }

    #[test]
    fn a_mapping_is_checked_against_the_database_as_it_is_now() {
        let script = Arc::new(Script::new().on(Method::Get, "data_sources/ds-tasks", vec![script::ok_text(TASKS)]));
        let source = scripted(None, &script);
        assert!(run(source.check_mapping("secret", &tasks_mapping())).is_ok());
        let wrong = NotionMapping { date: property("Kq%7BN", "Done"), ..tasks_mapping() };
        match run(source.check_mapping("secret", &wrong)) {
            Err(ApiError::Setup(message)) => assert_eq!(message, "The property “Done” of the Notion database “Tasks” is not a date property."),
            other => panic!("{other:?}"),
        }
        assert_eq!(script.sent().len(), 2);
    }

    /// A page of "Tasks" made by the user `maker`.
    fn made(id: &str, title: &str, maker: &str) -> Value {
        let mut made = page(id, title, json!({ "start": "2026-11-12", "end": null, "time_zone": null }), false);
        made["created_by"] = json!({ "object": "user", "id": maker });
        made
    }

    fn me(id: &str) -> Reply {
        script::ok(json!({ "object": "user", "id": id, "type": "bot", "bot": {} }))
    }

    #[test]
    fn a_lost_add_is_looked_for_among_the_pages_this_integration_made_lately() {
        let script = Arc::new(Script::new().on(Method::Get, "users/me", vec![me("bot-1"), me("bot-2")]).on(
            Method::Post,
            "data_sources/ds-tasks/query",
            vec![
                script::ok(list(vec![made("p-user", "Buy milk", "user-1"), made("p-known", "Buy milk", "bot-1")], Some("c2"))),
                script::ok(list(vec![made("p-lost", "Buy milk", "bot-1"), made("p-old", "Buy milk", "bot-1")], None)),
                script::ok(list(vec![made("p-lost", "Buy milk", "bot-1")], None)),
                script::ok(list(vec![made("p-lost", "Buy milk", "bot-1"), made("p-two", "Buy milk", "bot-2")], None)),
                script::ok(list(vec![], None)),
            ],
        ));
        let source = scripted(Some(tasks_mapping()), &script);
        let since = parse_instant("2026-11-12T09:41:30Z").unwrap();
        let task = NewTask { text: "  Buy milk ".into(), due: None, project_id: None, ..NewTask::default() };
        let known: HashSet<String> = ["p-known".to_string()].into();

        // Not the user's page, not the known one: the newest this integration made, from the second page of results.
        let found = run(source.find_added("secret", &task, since, &known)).unwrap().unwrap();
        assert_eq!((found.id.as_str(), found.content.as_str()), ("p-lost", "Buy milk"));
        assert_eq!(found.due.unwrap().date, "2026-11-12");
        assert!(source.memo().dates.contains_key("p-lost"));
        let sent = script.sent();
        let paths: Vec<String> = sent.iter().map(|each| format!("{:?} {}", each.method, each.path)).collect();
        assert_eq!(paths, ["Get users/me", "Post data_sources/ds-tasks/query", "Post data_sources/ds-tasks/query"]);
        // The name as the add sends it, from the start of the minute, newest first.
        assert_eq!(sent[1].body.as_ref().unwrap(), &pages::added_query_body(&tasks_mapping(), "Buy milk", since, None));
        assert_eq!(sent[1].body.as_ref().unwrap()["filter"]["and"][1]["created_time"]["on_or_after"], "2026-11-12T09:41:00Z");
        assert_eq!(sent[2].body.as_ref().unwrap()["start_cursor"], "c2");

        // The integration is asked for once.
        assert_eq!(run(source.find_added("secret", &task, since, &known)).unwrap().unwrap().id, "p-lost");
        assert_eq!(script.sent().len(), 4);
        // Another token checked can be another integration: its pages from then on.
        assert!(run(source.check("other")).unwrap().is_none());
        assert_eq!(run(source.find_added("other", &task, since, &known)).unwrap().unwrap().id, "p-two");
        // None made: nothing found.
        assert_eq!(run(source.find_added("other", &task, since, &known)).unwrap(), None);
        let me_asked = script.sent().iter().filter(|each| each.path == "users/me").count();
        assert_eq!(me_asked, 2);
    }

    #[test]
    fn looking_for_a_lost_add_fails_as_every_read_does() {
        // No database chosen: nothing is asked.
        let script = Arc::new(Script::new());
        let task = NewTask { text: "Buy milk".into(), due: None, project_id: None, ..NewTask::default() };
        let none = HashSet::new();
        let unmapped = scripted(None, &script);
        assert!(matches!(run(unmapped.find_added("secret", &task, 0, &none)), Err(ApiError::Setup(message)) if message == CHOOSE_DATABASE));
        assert!(script.sent().is_empty());
        // Notion cannot be reached: the unit tests' source reaches nothing.
        let away = NotionSource::new(Some(tasks_mapping())).unwrap();
        assert!(matches!(run(away.find_added("secret", &task, 0, &none)), Err(ApiError::Network(_))));

        let script = Arc::new(
            Script::new()
                .on(Method::Get, "users/me", vec![script::error(401, "unauthorized", "API token is invalid."), script::ok(json!({ "object": "user" }))])
                .on(
                    Method::Post,
                    "data_sources/ds-tasks/query",
                    vec![
                        script::error(404, "object_not_found", "Could not find data_source with ID: ds-tasks."),
                        script::error(503, "service_unavailable", "Unavailable."),
                        script::ok(list(vec![made("p-user", "Buy milk", "user-1")], None)),
                    ],
                ),
        );
        let source = scripted(Some(tasks_mapping()), &script);
        assert!(matches!(run(source.find_added("bad", &task, 0, &none)), Err(ApiError::Unauthorized)));
        // The database not shared any more is for Settings; Notion unavailable is tried again later.
        assert!(matches!(run(source.find_added("secret", &task, 0, &none)), Err(ApiError::Setup(message)) if message.contains("“Tasks” is not shared")));
        assert!(matches!(run(source.find_added("secret", &task, 0, &none)), Err(ApiError::Server(_))));
        // users/me answered without the integration's id: the makers are not looked at.
        assert_eq!(run(source.find_added("secret", &task, 0, &none)).unwrap().unwrap().id, "p-user");
        assert_eq!(script.sent().iter().filter(|each| each.path == "users/me").count(), 2);
    }

    #[test]
    fn connecting_asks_notion_who_the_token_belongs_to() {
        let script = Arc::new(Script::new().on(
            Method::Get,
            "users/me",
            vec![script::ok(json!({ "object": "user", "type": "bot" })), script::error(401, "unauthorized", "API token is invalid.")],
        ));
        let source = scripted(None, &script);
        assert!(run(source.check("good")).unwrap().is_none());
        assert!(matches!(run(source.check("bad")), Err(ApiError::Unauthorized)));
        let tokens: Vec<String> = script.sent().into_iter().map(|sent| sent.token).collect();
        assert_eq!(tokens, ["good", "bad"]);
    }
}
