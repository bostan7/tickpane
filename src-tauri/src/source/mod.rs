//! Where the tasks come from. The core (the sync engine, the cache, the pages'
//! payloads) talks to a task service only through the `Source` trait, and
//! one source is active at a time. Todoist is the first, and sends exactly
//! the requests it always has; Notion is the second.
//!
//! Each source keeps its own secret (in Credential Manager), its own cache
//! file and, in a test run, its own stand-in address.

pub mod model;
pub mod notion;
pub mod todoist;

#[cfg(test)]
pub mod fake;

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use self::model::{ApiError, CompletedTask, DueInput, Refusals, SyncDelta, Task};
use self::notion::{NotionMapping, NotionSource};
use self::todoist::TodoistSource;

/// What a source's requests return: a boxed future, so that the trait can be
/// used as `dyn Source`.
pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The task services Tickpane can show. Mirrored by `SourceKind` in src/lib/backend.ts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    #[default]
    Todoist,
    Notion,
}

impl SourceKind {
    /// Every source, in the order the pages list them.
    pub const ALL: [SourceKind; 2] = [SourceKind::Todoist, SourceKind::Notion];

    pub fn name(self) -> &'static str {
        match self {
            SourceKind::Todoist => "Todoist",
            SourceKind::Notion => "Notion",
        }
    }

    /// What the service calls the secret the user pastes.
    pub fn token_word(self) -> &'static str {
        match self {
            SourceKind::Todoist => "API token",
            SourceKind::Notion => "integration token",
        }
    }

    /// The name of its entry in Credential Manager. A test run against
    /// stand-ins uses entries of its own and never touches the real ones.
    /// Todoist's names are the ones every earlier version used.
    pub fn credential_target(self, mock: bool) -> &'static str {
        match (self, mock) {
            (SourceKind::Todoist, false) => "Tickpane: Todoist API token",
            (SourceKind::Todoist, true) => "Tickpane (mock API): Todoist API token",
            (SourceKind::Notion, false) => "Tickpane: Notion integration token",
            (SourceKind::Notion, true) => "Tickpane (mock API): Notion integration token",
        }
    }

    /// The user name the entry is saved with.
    pub fn credential_user(self) -> &'static str {
        self.name()
    }

    /// Its cache file, in the cache folder. Todoist's is the one every earlier version used.
    pub fn cache_file(self) -> &'static str {
        match self {
            SourceKind::Todoist => "cache.json",
            SourceKind::Notion => "cache-notion.json",
        }
    }

    /// What connecting says when the service turns the token down.
    pub fn rejected_on_connect(self) -> String {
        match self {
            SourceKind::Todoist => "Todoist did not accept that token. Check that you copied all of it.".to_string(),
            SourceKind::Notion => "Notion did not accept the integration token. Check that you copied all of it.".to_string(),
        }
    }
}

/// How a source gives a task's description.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Descriptions {
    /// With the task, in `Task::description`.
    Inline,
    /// Read when the task is opened (`task_description`).
    OnDemand,
    /// No source of this build is without descriptions; the pages know the value.
    #[allow(dead_code)]
    #[serde(rename = "none")]
    Absent,
}

/// What a source can do; the pages hide what it cannot. Mirrored by
/// `Capabilities` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// Tasks belong to projects: project views, moving between projects.
    pub projects: bool,
    /// Labels or tags shown on tasks.
    pub labels: bool,
    /// P1 to P4.
    pub priorities: bool,
    /// A due date can have a time of day.
    pub times_of_day: bool,
    pub repeating: bool,
    pub subtasks: bool,
    pub descriptions: Descriptions,
    /// The service reads the add text for a date, a project and so on.
    pub natural_language_add: bool,
    /// The service lists what was completed lately.
    pub completed_today: bool,
    /// Saved filters and filter queries.
    pub filters: bool,
}

/// One change to one task, with an id made when the change is made and used
/// for every attempt to send it, so that a retry cannot carry it out twice.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// A UUID (v4).
    pub id: String,
    pub kind: ChangeKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChangeKind {
    /// Completes a task the way the service's apps do: a repeating task moves to its next date.
    Close { task_id: String },
    /// Changes the fields that are set. For `due`, `Some(None)` removes the date.
    Update { task_id: String, content: Option<String>, priority: Option<u8>, due: Option<Option<DueInput>> },
    /// Makes the task the last top-level task of another project.
    Move { task_id: String, project_id: String },
    /// Brings a completed task back.
    Uncomplete { task_id: String },
    /// Takes back the completion of a repeating task: it goes back to `due`, the date that was done.
    UncompleteOccurrence { task_id: String, due: DueInput },
}

impl Change {
    fn new(kind: ChangeKind) -> Change {
        Change { id: Uuid::new_v4().to_string(), kind }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn close(task_id: &str) -> Change {
        Change::new(ChangeKind::Close { task_id: task_id.to_string() })
    }

    /// `None` when there is nothing to change.
    pub fn update(task_id: &str, content: Option<&str>, priority: Option<u8>, due: Option<Option<&DueInput>>) -> Option<Change> {
        if content.is_none() && priority.is_none() && due.is_none() {
            return None;
        }
        Some(Change::new(ChangeKind::Update {
            task_id: task_id.to_string(),
            content: content.map(str::to_string),
            priority,
            due: due.map(|due| due.cloned()),
        }))
    }

    pub fn move_to_project(task_id: &str, project_id: &str) -> Change {
        Change::new(ChangeKind::Move { task_id: task_id.to_string(), project_id: project_id.to_string() })
    }

    pub fn uncomplete(task_id: &str) -> Change {
        Change::new(ChangeKind::Uncomplete { task_id: task_id.to_string() })
    }

    pub fn uncomplete_occurrence(task_id: &str, due: &DueInput) -> Change {
        Change::new(ChangeKind::UncompleteOccurrence { task_id: task_id.to_string(), due: due.clone() })
    }
}

/// A task to add. A source that reads the text for dates and projects
/// (`natural_language_add`) leaves `due` and `project_id` aside.
#[derive(Clone, Debug, PartialEq)]
pub struct NewTask {
    pub text: String,
    pub due: Option<DueInput>,
    pub project_id: Option<String>,
}

/// A task service. Every request takes the source's secret; errors are
/// `ApiError`s, which the core puts into words naming the source.
pub trait Source: Send + Sync {
    fn kind(&self) -> SourceKind;
    fn capabilities(&self) -> Capabilities;
    /// What must be done in Settings before the source can be read, known
    /// without asking the service; `None` when nothing.
    fn setup_needed(&self) -> Option<String> {
        None
    }
    /// Checks a secret before it is saved. A source that reads everything to
    /// do so (Todoist's full sync) returns it, so connecting can show the tasks at once.
    fn check<'a>(&'a self, secret: &'a str) -> Fut<'a, Result<Option<SyncDelta>, ApiError>>;
    /// `cursor` is `FULL_SYNC_TOKEN` for everything, else the cursor the
    /// source put in the last delta's `sync_token`.
    fn sync<'a>(&'a self, secret: &'a str, cursor: &'a str) -> Fut<'a, Result<SyncDelta, ApiError>>;
    /// Makes changes and, where the service can, reads back what changed.
    /// Refusals are keyed by `Change::id`.
    fn apply<'a>(&'a self, secret: &'a str, cursor: &'a str, changes: &'a [Change]) -> Fut<'a, Result<(SyncDelta, Refusals), ApiError>>;
    /// Makes changes only, for when the app is closing. Refusals keyed by `Change::id`.
    fn send<'a>(&'a self, secret: &'a str, changes: &'a [Change]) -> Fut<'a, Result<Refusals, ApiError>>;
    /// `None` when the task was added but the answer could not be read.
    fn add<'a>(&'a self, secret: &'a str, task: NewTask) -> Fut<'a, Result<Option<Task>, ApiError>>;
    /// Open tasks matching a filter query, in the service's order.
    fn filter<'a>(&'a self, secret: &'a str, query: &'a str) -> Fut<'a, Result<Vec<Task>, ApiError>>;
    /// The tasks completed from `since_ms` (included) to `until_ms` (left out), Unix milliseconds.
    fn completed_between<'a>(&'a self, secret: &'a str, since_ms: u64, until_ms: u64) -> Fut<'a, Result<Vec<CompletedTask>, ApiError>>;
    /// A task's description, for `Descriptions::OnDemand`, in the light
    /// Markdown the page reads (links as `[text](https://…)`).
    fn description<'a>(&'a self, secret: &'a str, task_id: &'a str) -> Fut<'a, Result<Option<String>, ApiError>>;
    /// The scheme the service's desktop app registers with Windows, if it has one.
    fn app_scheme(&self) -> Option<&'static str>;
    /// Where "Open in …" goes. The error is a message for the user.
    fn task_link(&self, task_id: &str, app_installed: bool) -> Result<String, String>;
}

/// One instance of each source.
pub struct Sources {
    todoist: Arc<dyn Source>,
    notion: Arc<dyn Source>,
    /// The same Notion source, for what only it does: its databases, their
    /// schemas and the mapping. `None` when tests put a stand-in in its place.
    notion_source: Option<Arc<NotionSource>>,
}

impl Sources {
    pub fn new(notion_mapping: Option<NotionMapping>) -> Result<Sources, String> {
        let notion = Arc::new(NotionSource::new(notion_mapping)?);
        Ok(Sources { todoist: Arc::new(TodoistSource::new()?), notion: notion.clone(), notion_source: Some(notion) })
    }

    /// Stand-ins for both sources.
    #[cfg(test)]
    pub fn of(todoist: Arc<dyn Source>, notion: Arc<dyn Source>) -> Sources {
        Sources { todoist, notion, notion_source: None }
    }

    /// A stand-in for Todoist, and this build's Notion source.
    #[cfg(test)]
    pub fn with_notion(todoist: Arc<dyn Source>, notion: Arc<NotionSource>) -> Sources {
        Sources { todoist, notion: notion.clone(), notion_source: Some(notion) }
    }

    pub fn get(&self, kind: SourceKind) -> Arc<dyn Source> {
        match kind {
            SourceKind::Todoist => self.todoist.clone(),
            SourceKind::Notion => self.notion.clone(),
        }
    }

    pub fn notion(&self) -> Option<Arc<NotionSource>> {
        self.notion_source.clone()
    }
}

/// One source as the pages see it. Mirrored by `SourceInfo` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    pub kind: SourceKind,
    pub name: &'static str,
    pub capabilities: Capabilities,
    /// Its entry in Credential Manager.
    pub token_entry: &'static str,
    /// A secret is saved for it.
    pub connected: bool,
    pub active: bool,
    /// What must be done in Settings before it can sync, as a sentence.
    pub setup: Option<String>,
}

/// The addresses of the stand-ins a debug build was pointed at, one per source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MockAddresses {
    pub todoist: Option<String>,
    pub notion: Option<String>,
}

impl MockAddresses {
    /// What this run was given: for each source, the address built in when
    /// the program was built, which comes first, or the one given when it
    /// starts. The installer's test build has Todoist's built in
    /// (tools/installer-tests.ps1), so the copy it installs keeps to the
    /// stand-in however it is started. Release builds never use stand-ins.
    fn of_this_run() -> MockAddresses {
        if !cfg!(debug_assertions) {
            return MockAddresses::default();
        }
        MockAddresses {
            todoist: pick(option_env!("TICKPANE_BUILT_IN_API_BASE"), std::env::var("TICKPANE_API_BASE").ok()),
            notion: pick(option_env!("TICKPANE_BUILT_IN_NOTION_API_BASE"), std::env::var("TICKPANE_NOTION_API_BASE").ok()),
        }
    }

    /// A test run: any source has a stand-in.
    pub fn any(&self) -> bool {
        self.todoist.is_some() || self.notion.is_some()
    }

    /// Where a source's requests go: the real service outside a test run; in
    /// one, its stand-in, or, with none, nowhere at all: the error is the
    /// reason, for `ApiError::Network`.
    pub fn base(&self, kind: SourceKind, real: &str) -> Result<String, String> {
        if !self.any() {
            return Ok(real.to_string());
        }
        let own = match kind {
            SourceKind::Todoist => &self.todoist,
            SourceKind::Notion => &self.notion,
        };
        own.clone().ok_or_else(|| format!("this test run has no mock address for {}", kind.name()))
    }
}

/// The built-in address if there is one, else the one given at run time,
/// without spaces around or a slash at the end.
fn pick(built_in: Option<&str>, at_run_time: Option<String>) -> Option<String> {
    built_in
        .filter(|base| !base.trim().is_empty())
        .map(str::to_string)
        .or(at_run_time)
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
}

/// The stand-ins of this run, read once.
pub fn mock_addresses() -> &'static MockAddresses {
    static ADDRESSES: OnceLock<MockAddresses> = OnceLock::new();
    ADDRESSES.get_or_init(MockAddresses::of_this_run)
}

/// A test run against stand-ins (debug builds only): it uses the mock
/// credential entries, settings and cache folders and startup entry, opens no
/// links and labels its notifications.
pub fn mock_mode() -> bool {
    mock_addresses().any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_source_has_its_own_entry_and_cache_and_todoist_keeps_its_old_ones() {
        assert_eq!(SourceKind::Todoist.credential_target(false), "Tickpane: Todoist API token");
        assert_eq!(SourceKind::Todoist.credential_target(true), "Tickpane (mock API): Todoist API token");
        assert_eq!(SourceKind::Notion.credential_target(false), "Tickpane: Notion integration token");
        assert_eq!(SourceKind::Notion.credential_target(true), "Tickpane (mock API): Notion integration token");
        assert_eq!((SourceKind::Todoist.credential_user(), SourceKind::Notion.credential_user()), ("Todoist", "Notion"));
        assert_eq!((SourceKind::Todoist.cache_file(), SourceKind::Notion.cache_file()), ("cache.json", "cache-notion.json"));
        assert_eq!(SourceKind::ALL, [SourceKind::Todoist, SourceKind::Notion]);
    }

    #[test]
    fn sources_and_capabilities_have_the_shapes_the_pages_read() {
        assert_eq!(serde_json::to_value(SourceKind::Notion).unwrap(), "notion");
        assert_eq!(serde_json::from_str::<SourceKind>(r#""todoist""#).unwrap(), SourceKind::Todoist);
        let capabilities = Capabilities {
            projects: true,
            labels: false,
            priorities: true,
            times_of_day: true,
            repeating: false,
            subtasks: false,
            descriptions: Descriptions::OnDemand,
            natural_language_add: false,
            completed_today: true,
            filters: false,
        };
        assert_eq!(
            serde_json::to_value(&capabilities).unwrap(),
            serde_json::json!({
                "projects": true, "labels": false, "priorities": true, "timesOfDay": true, "repeating": false,
                "subtasks": false, "descriptions": "onDemand", "naturalLanguageAdd": false, "completedToday": true, "filters": false
            })
        );
        assert_eq!(serde_json::to_value(Descriptions::Inline).unwrap(), "inline");
        assert_eq!(serde_json::to_value(Descriptions::Absent).unwrap(), "none");
    }

    #[test]
    fn a_change_keeps_its_id_and_an_update_needs_something_to_change() {
        let close = Change::close("t1");
        assert_eq!(close.id().len(), 36);
        assert_ne!(Change::close("t1").id(), close.id());
        assert_eq!(close.clone().id(), close.id());
        assert!(Change::update("t1", None, None, None).is_none());
        let cleared = Change::update("t1", None, None, Some(None)).unwrap();
        assert_eq!(cleared.kind, ChangeKind::Update { task_id: "t1".into(), content: None, priority: None, due: Some(None) });
    }

    #[test]
    fn a_test_run_with_only_a_notion_stand_in_keeps_todoist_off_the_real_service() {
        let only_notion = MockAddresses { todoist: None, notion: Some("http://127.0.0.1:8788".into()) };
        assert!(only_notion.any());
        assert_eq!(only_notion.base(SourceKind::Notion, "https://api.notion.com").unwrap(), "http://127.0.0.1:8788");
        assert_eq!(
            only_notion.base(SourceKind::Todoist, "https://api.todoist.com").unwrap_err(),
            "this test run has no mock address for Todoist"
        );
        let only_todoist = MockAddresses { todoist: Some("http://127.0.0.1:8787".into()), notion: None };
        assert_eq!(only_todoist.base(SourceKind::Notion, "https://api.notion.com").unwrap_err(), "this test run has no mock address for Notion");
        // Not a test run: the real services.
        let none = MockAddresses::default();
        assert!(!none.any());
        assert_eq!(none.base(SourceKind::Todoist, "https://api.todoist.com").unwrap(), "https://api.todoist.com");
    }

    #[test]
    fn a_built_in_address_comes_first_and_empty_ones_count_as_none() {
        assert_eq!(pick(Some("http://127.0.0.1:9000/"), Some("http://127.0.0.1:8787".into())).as_deref(), Some("http://127.0.0.1:9000"));
        assert_eq!(pick(Some("  "), Some(" http://127.0.0.1:8787/ ".into())).as_deref(), Some("http://127.0.0.1:8787"));
        assert_eq!(pick(None, Some("   ".into())), None);
        assert_eq!(pick(None, None), None);
    }
}
