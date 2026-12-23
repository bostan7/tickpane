//! Where the tasks come from. The core (the sync engine, the cache, the pages'
//! payloads) talks to a task service only through the `Source` trait, and
//! one source is active at a time. Todoist is the first, and sends exactly
//! the requests it always has; Notion is the second, Google Tasks the third,
//! a folder of Markdown notes (an Obsidian vault) the fourth, and Microsoft
//! To Do the fifth.
//!
//! Each source keeps its own secret (in Credential Manager; the Markdown
//! notes' "secret" is the folder's path, which is no secret, and is kept in a
//! file of the config folder instead), its own cache file and, in a test run,
//! its own stand-in address (Markdown: its own test folder).

pub mod google_tasks;
pub mod markdown;
pub mod microsoft_todo;
pub mod model;
pub mod notion;
pub mod todoist;

#[cfg(test)]
pub mod fake;

use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use self::google_tasks::GoogleTasksSource;
use self::markdown::MarkdownSource;
use self::microsoft_todo::MicrosoftTodoSource;
use self::model::{ApiError, CompletedTask, DueInput, Refusals, SyncDelta, Task};
use self::notion::{NotionMapping, NotionSource};
use self::todoist::TodoistSource;
use crate::google::GoogleAuth;
use crate::microsoft::MicrosoftAuth;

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
    /// Signed in with Google rather than given a token (`google`).
    GoogleTasks,
    /// A folder of Markdown notes, such as an Obsidian vault; its secret is
    /// the folder's path (`markdown`).
    Markdown,
    /// Signed in with Microsoft rather than given a token (`microsofttodo`).
    MicrosoftTodo,
}

impl SourceKind {
    /// Every source, in the order the pages list them. A new one goes last,
    /// so that the places of the others never move.
    pub const ALL: [SourceKind; 5] = [SourceKind::Todoist, SourceKind::Notion, SourceKind::GoogleTasks, SourceKind::Markdown, SourceKind::MicrosoftTodo];

    pub fn name(self) -> &'static str {
        match self {
            SourceKind::Todoist => "Todoist",
            SourceKind::Notion => "Notion",
            SourceKind::GoogleTasks => "Google Tasks",
            SourceKind::Markdown => "Markdown notes",
            SourceKind::MicrosoftTodo => "Microsoft To Do",
        }
    }

    /// What the service calls the secret the user pastes.
    pub fn token_word(self) -> &'static str {
        match self {
            SourceKind::Todoist => "API token",
            SourceKind::Notion => "integration token",
            SourceKind::GoogleTasks => "sign-in",
            SourceKind::Markdown => "notes folder",
            SourceKind::MicrosoftTodo => "sign-in",
        }
    }

    /// Its secret is not one: the Markdown notes' folder is kept in a file of
    /// the config folder (`credentials::LocalStore`), not in Credential Manager.
    pub fn keeps_secret_locally(self) -> bool {
        self == SourceKind::Markdown
    }

    /// Why a task cannot be moved to another project from the widget, for a
    /// source without `move_tasks`; `None` for a source that moves tasks.
    pub fn move_refusal(self) -> Option<&'static str> {
        match self {
            SourceKind::Markdown => Some("Move the line to another note in Obsidian."),
            // Graph has no way to move a task to another list.
            SourceKind::MicrosoftTodo => Some("Microsoft To Do cannot move a task to another list from another app. Move it in Microsoft To Do."),
            _ => None,
        }
    }

    /// Why a repeating task that was completed cannot be restored from the
    /// widget when it does not know which date was done, and where to take the
    /// completion back.
    pub fn repeats_elsewhere(self) -> String {
        match self {
            // Notes are no app, and it may have been completed here all the
            // same: with another folder chosen, and then this one again, the
            // widget has forgotten which date that was.
            SourceKind::Markdown => "It repeats, and which date was done is not known here. Take it back in the note itself.".to_string(),
            other => format!(
                "It repeats, and it was completed outside this widget, so the date that was done is not known here. Restore it in {}.",
                other.name()
            ),
        }
    }

    /// What connecting says when it is given no secret at all.
    pub fn missing_secret(self) -> String {
        match self {
            SourceKind::Markdown => "Choose your notes folder first.".to_string(),
            other => format!("Paste your {} first.", other.token_word()),
        }
    }

    /// What connecting says when the source cannot be reached to check the secret.
    pub fn unreachable_on_connect(self) -> String {
        match self {
            SourceKind::Markdown => "Tickpane cannot reach that folder. Check that its drive is connected, then try again.".to_string(),
            other => format!("Could not reach {}. Check your connection and try again.", other.name()),
        }
    }

    /// The name of its entry in Credential Manager, such as "Tickpane:
    /// Todoist API token". A test run against stand-ins uses entries of its
    /// own and never touches the real ones, and a debug build's test identity
    /// names its own too (identity.rs). Todoist's names are the ones every
    /// earlier version used. Google Tasks' is the Google sign-in, which the
    /// calendar shares; Microsoft To Do's the Microsoft sign-in, which Outlook
    /// Calendar shares.
    pub fn credential_target(self, mock: bool) -> &'static str {
        let what = match self {
            SourceKind::Todoist => "Todoist API token",
            SourceKind::Notion => "Notion integration token",
            SourceKind::GoogleTasks => "Google refresh token",
            // Never in Credential Manager: the key of its entry in local-sources.json.
            SourceKind::Markdown => "Markdown notes folder",
            SourceKind::MicrosoftTodo => "Microsoft refresh token",
        };
        crate::identity::credential(mock, what)
    }

    /// The user name the entry is saved with.
    pub fn credential_user(self) -> &'static str {
        match self {
            SourceKind::GoogleTasks => "Google",
            SourceKind::Markdown => "Markdown",
            SourceKind::MicrosoftTodo => "Microsoft",
            other => other.name(),
        }
    }

    /// Its cache file, in the cache folder. Todoist's is the one every earlier version used.
    pub fn cache_file(self) -> &'static str {
        match self {
            SourceKind::Todoist => "cache.json",
            SourceKind::Notion => "cache-notion.json",
            SourceKind::GoogleTasks => "cache-google-tasks.json",
            SourceKind::Markdown => "cache-markdown.json",
            SourceKind::MicrosoftTodo => "cache-microsoft-todo.json",
        }
    }

    /// The file of its changes waiting to be sent (`sync::queue`), in the cache folder.
    pub fn queue_file(self) -> &'static str {
        match self {
            SourceKind::Todoist => "queue-todoist.json",
            SourceKind::Notion => "queue-notion.json",
            SourceKind::GoogleTasks => "queue-google-tasks.json",
            SourceKind::Markdown => "queue-markdown.json",
            SourceKind::MicrosoftTodo => "queue-microsoft-todo.json",
        }
    }

    /// What connecting says when the service turns the token down.
    pub fn rejected_on_connect(self) -> String {
        match self {
            SourceKind::Todoist => "Todoist did not accept that token. Check that you copied all of it.".to_string(),
            SourceKind::Notion => "Notion did not accept the integration token. Check that you copied all of it.".to_string(),
            SourceKind::GoogleTasks => "Google did not accept the sign-in. Sign in with Google again.".to_string(),
            SourceKind::Markdown => "Tickpane cannot read that folder. Choose the folder that holds your notes.".to_string(),
            SourceKind::MicrosoftTodo => "Microsoft did not accept the sign-in. Sign in with Microsoft again.".to_string(),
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
    /// None at all (Markdown notes: a task is one line).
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
    /// The description can be changed from the widget (Google Tasks' notes).
    pub edit_descriptions: bool,
    /// Every task must be in a project, so adding offers a choice of one (Google Tasks' lists).
    pub choose_project_on_add: bool,
    /// A task can be moved to another project from the widget. Not between
    /// Markdown notes, where a move would be two writes to two files.
    pub move_tasks: bool,
}

/// One change to one task, with an id made when the change is made and used
/// for every attempt to send it, so that a retry cannot carry it out twice.
/// Kept in the queue file of changes waiting to be sent, so it reads and
/// writes itself (camelCase).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// A UUID (v4).
    pub id: String,
    pub kind: ChangeKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "type")]
pub enum ChangeKind {
    /// Completes a task the way the service's apps do: a repeating task moves to its next date.
    Close { task_id: String },
    /// Changes the fields that are set. For `due`, `Some(None)` removes the date.
    /// `description` is only set by the pages for a source with `edit_descriptions`.
    Update {
        task_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<u8>,
        /// Absent: left alone; `null`: the date is removed.
        #[serde(default, skip_serializing_if = "Option::is_none", with = "present_or_null")]
        due: Option<Option<DueInput>>,
    },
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
    pub fn update(task_id: &str, content: Option<&str>, description: Option<&str>, priority: Option<u8>, due: Option<Option<&DueInput>>) -> Option<Change> {
        if content.is_none() && description.is_none() && priority.is_none() && due.is_none() {
            return None;
        }
        Some(Change::new(ChangeKind::Update {
            task_id: task_id.to_string(),
            content: content.map(str::to_string),
            description: description.map(str::to_string),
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

/// Reads and writes `Option<Option<T>>` so that a missing field (`None`, left
/// out by `skip_serializing_if`) and `null` (`Some(None)`) stay apart.
mod present_or_null {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer, T: Serialize>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(inner) => inner.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<Option<T>>, D::Error> {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}

/// A task to add. A source that reads the text for dates and projects
/// (`natural_language_add`) leaves `due` and `project_id` aside.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTask {
    pub text: String,
    #[serde(default)]
    pub due: Option<DueInput>,
    #[serde(default)]
    pub project_id: Option<String>,
    /// 1 (normal) to 4 (urgent), as `Task::priority`; given only by the quick-add parser, for a source with `priorities`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// Label names without '@' or '#', for a source with `labels`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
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
    /// Why it may not be made the active source now, as a sentence; `None`
    /// when it may. (Google Tasks: signed in without Tasks allowed.)
    fn refuses_switch(&self) -> Option<String> {
        None
    }
    /// The account is being forgotten (a disconnect): the ticked tasks have
    /// been sent, and its secret (`None` when there is none) is deleted next.
    /// A source that must first end the account at the service does it here
    /// (Google revokes the sign-in). `Ok` may carry a note for the user;
    /// `Err` stops the disconnect, with nothing more changed.
    fn forget_account<'a>(&'a self, _secret: Option<&'a str>) -> Fut<'a, Result<Option<String>, String>> {
        Box::pin(async { Ok(None) })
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
    /// `key` is made once for each task to add and given with every attempt
    /// to add it (`sync::queue`): a source whose service takes such a key
    /// sends it, so that an attempt that did arrive is not carried out twice.
    fn add<'a>(&'a self, secret: &'a str, task: NewTask, key: &'a str) -> Fut<'a, Result<Option<Task>, ApiError>>;
    /// An attempt to add `task` may have reached the service without its
    /// answer coming back: the task that attempt made, if the service shows
    /// one, so that it is not added again. `since_ms` is a little before the
    /// first attempt (Unix milliseconds); `known` holds the ids of the tasks
    /// already known, which are not it. `Ok(None)` when none is found, and
    /// always for a source whose service keeps adds from being carried out
    /// twice by the `key` of `add`.
    fn find_added<'a>(&'a self, _secret: &'a str, _task: &'a NewTask, _since_ms: u64, _known: &'a HashSet<String>) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async { Ok(None) })
    }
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
    google_tasks: Arc<dyn Source>,
    markdown: Arc<dyn Source>,
    microsoft_todo: Arc<dyn Source>,
    /// The same Notion source, for what only it does: its databases, their
    /// schemas and the mapping. `None` when tests put a stand-in in its place.
    notion_source: Option<Arc<NotionSource>>,
    /// The same Markdown source, for its options and what Settings shows of
    /// it. `None` when tests put a stand-in in its place.
    markdown_source: Option<Arc<MarkdownSource>>,
}

impl Sources {
    /// `google` is the Google sign-in, which Google Tasks shares with the
    /// calendar; `microsoft` the Microsoft sign-in, which Microsoft To Do
    /// shares with Outlook Calendar.
    pub fn new(notion_mapping: Option<NotionMapping>, google: Arc<GoogleAuth>, markdown: Arc<MarkdownSource>, microsoft: Arc<MicrosoftAuth>) -> Result<Sources, String> {
        let notion = Arc::new(NotionSource::new(notion_mapping)?);
        Ok(Sources {
            todoist: Arc::new(TodoistSource::new()?),
            notion: notion.clone(),
            google_tasks: Arc::new(GoogleTasksSource::new(google)),
            markdown: markdown.clone(),
            microsoft_todo: Arc::new(MicrosoftTodoSource::new(microsoft)),
            notion_source: Some(notion),
            markdown_source: Some(markdown),
        })
    }

    /// Stand-ins for every source.
    #[cfg(test)]
    pub fn of(todoist: Arc<dyn Source>, notion: Arc<dyn Source>, google_tasks: Arc<dyn Source>) -> Sources {
        let markdown = Arc::new(fake::FakeSource::plain(SourceKind::Markdown, "markdown-test-folder"));
        Sources::of_all(todoist, notion, google_tasks, markdown)
    }

    /// Stand-ins for every source, Markdown's given too (Microsoft To Do's is a plain fake).
    #[cfg(test)]
    pub fn of_all(todoist: Arc<dyn Source>, notion: Arc<dyn Source>, google_tasks: Arc<dyn Source>, markdown: Arc<dyn Source>) -> Sources {
        let microsoft_todo = Arc::new(fake::FakeSource::plain(SourceKind::MicrosoftTodo, fake::MICROSOFT_SECRET));
        Sources::of_five(todoist, notion, google_tasks, markdown, microsoft_todo)
    }

    /// Stand-ins for every source, each given.
    #[cfg(test)]
    pub fn of_five(
        todoist: Arc<dyn Source>,
        notion: Arc<dyn Source>,
        google_tasks: Arc<dyn Source>,
        markdown: Arc<dyn Source>,
        microsoft_todo: Arc<dyn Source>,
    ) -> Sources {
        Sources { todoist, notion, google_tasks, markdown, microsoft_todo, notion_source: None, markdown_source: None }
    }

    /// Stand-ins for the services, and this build's Markdown source.
    #[cfg(test)]
    pub fn with_markdown(todoist: Arc<dyn Source>, notion: Arc<dyn Source>, google_tasks: Arc<dyn Source>, markdown: Arc<MarkdownSource>) -> Sources {
        let microsoft_todo = Arc::new(fake::FakeSource::plain(SourceKind::MicrosoftTodo, fake::MICROSOFT_SECRET));
        Sources { todoist, notion, google_tasks, markdown: markdown.clone(), microsoft_todo, notion_source: None, markdown_source: Some(markdown) }
    }

    /// A stand-in for Todoist and Google Tasks, and this build's Notion source.
    #[cfg(test)]
    pub fn with_notion(todoist: Arc<dyn Source>, notion: Arc<NotionSource>) -> Sources {
        let google_tasks = Arc::new(fake::FakeSource::plain(SourceKind::GoogleTasks, "google-test-secret"));
        let markdown = Arc::new(fake::FakeSource::plain(SourceKind::Markdown, "markdown-test-folder"));
        let microsoft_todo = Arc::new(fake::FakeSource::plain(SourceKind::MicrosoftTodo, fake::MICROSOFT_SECRET));
        Sources { todoist, notion: notion.clone(), google_tasks, markdown, microsoft_todo, notion_source: Some(notion), markdown_source: None }
    }

    pub fn get(&self, kind: SourceKind) -> Arc<dyn Source> {
        match kind {
            SourceKind::Todoist => self.todoist.clone(),
            SourceKind::Notion => self.notion.clone(),
            SourceKind::GoogleTasks => self.google_tasks.clone(),
            SourceKind::Markdown => self.markdown.clone(),
            SourceKind::MicrosoftTodo => self.microsoft_todo.clone(),
        }
    }

    pub fn notion(&self) -> Option<Arc<NotionSource>> {
        self.notion_source.clone()
    }

    pub fn markdown(&self) -> Option<Arc<MarkdownSource>> {
        self.markdown_source.clone()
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
    /// The widget shows its tasks (it is in the shown set).
    pub active: bool,
    /// New tasks go to it unless the user picks another source.
    pub is_default: bool,
    /// What must be done in Settings before it can sync, as a sentence.
    pub setup: Option<String>,
}

/// The addresses of the stand-ins a debug build was pointed at, one per
/// service: Google's stands in for all of Google (Tasks, Calendar, sign-in),
/// Microsoft's for all of Microsoft (To Do, Outlook Calendar, sign-in), and
/// the update server's for GitHub's release downloads (updates.rs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MockAddresses {
    pub todoist: Option<String>,
    pub notion: Option<String>,
    pub google: Option<String>,
    pub microsoft: Option<String>,
    pub update: Option<String>,
}

impl MockAddresses {
    /// What this run was given: for each service, the address built in when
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
            google: pick(option_env!("TICKPANE_BUILT_IN_GOOGLE_API_BASE"), std::env::var("TICKPANE_GOOGLE_API_BASE").ok()),
            microsoft: pick(option_env!("TICKPANE_BUILT_IN_MICROSOFT_API_BASE"), std::env::var("TICKPANE_MICROSOFT_API_BASE").ok()),
            update: pick(option_env!("TICKPANE_BUILT_IN_UPDATE_BASE"), std::env::var("TICKPANE_UPDATE_BASE").ok()),
        }
    }

    /// A test run: any service has a stand-in. The update server's counts
    /// too, so that a debug build given only that one still reaches no real
    /// task service.
    pub fn any(&self) -> bool {
        self.todoist.is_some() || self.notion.is_some() || self.google.is_some() || self.microsoft.is_some() || self.update.is_some()
    }

    /// Where a source's requests go: the real service outside a test run; in
    /// one, its stand-in, or, with none, nowhere at all: the error is the
    /// reason, for `ApiError::Network`.
    pub fn base(&self, kind: SourceKind, real: &str) -> Result<String, String> {
        if !self.any() {
            return Ok(real.to_string());
        }
        let (own, service) = match kind {
            SourceKind::Todoist => (&self.todoist, "Todoist"),
            SourceKind::Notion => (&self.notion, "Notion"),
            SourceKind::GoogleTasks => (&self.google, "Google"),
            SourceKind::MicrosoftTodo => (&self.microsoft, "Microsoft"),
            // Notes are read from a folder, never over the network.
            SourceKind::Markdown => return Err("notes are not read over the network".to_string()),
        };
        own.clone().ok_or_else(|| format!("this test run has no mock address for {service}"))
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

/// The folder a test run's Markdown notes must be inside: what
/// `TICKPANE_MARKDOWN_ROOT` held when the program started (debug builds only;
/// tools\rig.ps1 sets it to the checkout's `.tickpane-test\vaults`).
pub fn markdown_test_root() -> Option<&'static Path> {
    static ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
    ROOT.get_or_init(|| {
        if !cfg!(debug_assertions) {
            return None;
        }
        std::env::var_os("TICKPANE_MARKDOWN_ROOT").map(PathBuf::from).filter(|root| !root.as_os_str().is_empty())
    })
    .as_deref()
}

/// Whether this run may open only folders inside `markdown_test_root`: a
/// test run against stand-ins, or a debug build given a test folder. Without
/// a test folder such a run opens no notes folder at all. Release builds have
/// no such limit.
pub fn markdown_folders_limited() -> bool {
    cfg!(debug_assertions) && (mock_mode() || markdown_test_root().is_some())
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
        // A new source goes last, so that the places of the others never move.
        assert_eq!(SourceKind::ALL, [SourceKind::Todoist, SourceKind::Notion, SourceKind::GoogleTasks, SourceKind::Markdown, SourceKind::MicrosoftTodo]);
    }

    #[test]
    fn microsoft_to_do_keeps_the_microsoft_sign_in_and_files_of_its_own() {
        let microsoft = SourceKind::MicrosoftTodo;
        assert_eq!(microsoft.credential_target(false), "Tickpane: Microsoft refresh token");
        assert_eq!(microsoft.credential_target(true), "Tickpane (mock API): Microsoft refresh token");
        assert_eq!((microsoft.name(), microsoft.token_word(), microsoft.credential_user()), ("Microsoft To Do", "sign-in", "Microsoft"));
        assert_eq!((microsoft.cache_file(), microsoft.queue_file()), ("cache-microsoft-todo.json", "queue-microsoft-todo.json"));
        assert_eq!(microsoft.rejected_on_connect(), "Microsoft did not accept the sign-in. Sign in with Microsoft again.");
        assert_eq!(
            microsoft.move_refusal(),
            Some("Microsoft To Do cannot move a task to another list from another app. Move it in Microsoft To Do.")
        );
        assert!(!microsoft_todo::capabilities().move_tasks && !microsoft.keeps_secret_locally());
        assert_eq!(serde_json::to_value(microsoft).unwrap(), "microsofttodo");
        assert_eq!(serde_json::from_str::<SourceKind>(r#""microsofttodo""#).unwrap(), microsoft);
        // Its stand-in is Microsoft's, and a test run without one reaches nothing.
        let only_microsoft = MockAddresses { microsoft: Some("http://127.0.0.1:8790".into()), ..MockAddresses::default() };
        assert!(only_microsoft.any());
        assert_eq!(only_microsoft.base(microsoft, "https://graph.microsoft.com").unwrap(), "http://127.0.0.1:8790");
        assert_eq!(only_microsoft.base(SourceKind::GoogleTasks, "https://tasks.googleapis.com").unwrap_err(), "this test run has no mock address for Google");
        let without = MockAddresses { todoist: Some("http://127.0.0.1:8787".into()), ..MockAddresses::default() };
        assert_eq!(without.base(microsoft, "https://graph.microsoft.com").unwrap_err(), "this test run has no mock address for Microsoft");
        assert_eq!(crate::microsoft::MicrosoftUrls::of(&without).unwrap_err(), "this test run has no mock address for Microsoft");
    }

    #[test]
    fn google_tasks_keeps_the_google_sign_in_and_a_cache_of_its_own() {
        let google = SourceKind::GoogleTasks;
        assert_eq!(google.credential_target(false), "Tickpane: Google refresh token");
        assert_eq!(google.credential_target(true), "Tickpane (mock API): Google refresh token");
        assert_eq!((google.name(), google.token_word(), google.credential_user()), ("Google Tasks", "sign-in", "Google"));
        assert_eq!(google.cache_file(), "cache-google-tasks.json");
        assert_eq!(google.rejected_on_connect(), "Google did not accept the sign-in. Sign in with Google again.");
        assert_eq!(serde_json::to_value(google).unwrap(), "googletasks");
        assert_eq!(serde_json::from_str::<SourceKind>(r#""googletasks""#).unwrap(), google);
    }

    #[test]
    fn markdown_notes_keep_their_folder_out_of_credential_manager_and_have_files_of_their_own() {
        let markdown = SourceKind::Markdown;
        assert_eq!((markdown.name(), markdown.token_word(), markdown.credential_user()), ("Markdown notes", "notes folder", "Markdown"));
        assert_eq!((markdown.cache_file(), markdown.queue_file()), ("cache-markdown.json", "queue-markdown.json"));
        assert_eq!(markdown.rejected_on_connect(), "Tickpane cannot read that folder. Choose the folder that holds your notes.");
        assert_eq!(serde_json::to_value(markdown).unwrap(), "markdown");
        assert_eq!(serde_json::from_str::<SourceKind>(r#""markdown""#).unwrap(), markdown);
        // Only Markdown keeps its secret (the folder) out of Credential Manager.
        let local: Vec<SourceKind> = SourceKind::ALL.into_iter().filter(|kind| kind.keeps_secret_locally()).collect();
        assert_eq!(local, [SourceKind::Markdown]);
        assert_eq!(markdown.missing_secret(), "Choose your notes folder first.");
        // The engine's refusal of a move agrees with what each source says it can do.
        assert_eq!(markdown.move_refusal(), Some("Move the line to another note in Obsidian."));
        assert!(!markdown::capabilities().move_tasks);
        assert_eq!(SourceKind::ALL.into_iter().filter(|kind| kind.move_refusal().is_some()).collect::<Vec<_>>(), [SourceKind::Markdown, SourceKind::MicrosoftTodo]);
        assert!(todoist::capabilities().move_tasks && google_tasks::capabilities().move_tasks && notion::capabilities_of(None).move_tasks);
        assert_eq!(SourceKind::Todoist.missing_secret(), "Paste your API token first.");
        assert!(markdown.unreachable_on_connect().starts_with("Tickpane cannot reach that folder."));
        assert_eq!(SourceKind::Notion.unreachable_on_connect(), "Could not reach Notion. Check your connection and try again.");
        // Notes are never fetched over the network, not even from a stand-in.
        let all = MockAddresses {
            todoist: Some("http://127.0.0.1:1".into()),
            notion: Some("http://127.0.0.1:2".into()),
            google: Some("http://127.0.0.1:3".into()),
            microsoft: Some("http://127.0.0.1:4".into()),
            update: Some("http://127.0.0.1:5".into()),
        };
        assert!(all.base(markdown, "https://example.com").is_err());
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
            edit_descriptions: false,
            choose_project_on_add: false,
            move_tasks: true,
        };
        assert_eq!(
            serde_json::to_value(&capabilities).unwrap(),
            serde_json::json!({
                "projects": true, "labels": false, "priorities": true, "timesOfDay": true, "repeating": false,
                "subtasks": false, "descriptions": "onDemand", "naturalLanguageAdd": false, "completedToday": true, "filters": false,
                "editDescriptions": false, "chooseProjectOnAdd": false, "moveTasks": true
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
        assert!(Change::update("t1", None, None, None, None).is_none());
        let cleared = Change::update("t1", None, None, None, Some(None)).unwrap();
        assert_eq!(cleared.kind, ChangeKind::Update { task_id: "t1".into(), content: None, description: None, priority: None, due: Some(None) });
        let notes = Change::update("t1", None, Some(""), None, None).unwrap();
        assert_eq!(notes.kind, ChangeKind::Update { task_id: "t1".into(), content: None, description: Some(String::new()), priority: None, due: None });
    }

    #[test]
    fn each_source_keeps_its_waiting_changes_in_a_file_of_its_own() {
        let files: Vec<&str> = SourceKind::ALL.into_iter().map(SourceKind::queue_file).collect();
        assert_eq!(files, ["queue-todoist.json", "queue-notion.json", "queue-google-tasks.json", "queue-markdown.json", "queue-microsoft-todo.json"]);
        assert!(SourceKind::ALL.into_iter().all(|kind| kind.queue_file() != kind.cache_file()));
    }

    #[test]
    fn changes_and_new_tasks_read_back_as_they_were_written_with_a_removed_date_apart_from_an_untouched_one() {
        let day: DueInput = serde_json::from_value(serde_json::json!({ "date": "2026-11-12", "string": "every day", "is_recurring": true })).unwrap();
        let changes = [
            Change::close("t1"),
            Change::update("t1", Some("Call"), Some(""), Some(4), Some(Some(&day))).unwrap(),
            Change::update("t1", None, None, None, Some(None)).unwrap(),
            Change::update("t1", Some("Only the name"), None, None, None).unwrap(),
            Change::move_to_project("t1", "p2"),
            Change::uncomplete("t1"),
            Change::uncomplete_occurrence("t1", &day),
        ];
        for change in &changes {
            let text = serde_json::to_string(change).unwrap();
            assert_eq!(&serde_json::from_str::<Change>(&text).unwrap(), change, "{text}");
        }
        // camelCase, a tag for the kind, `null` for a removed date and nothing for an untouched one.
        let cleared = serde_json::to_value(&changes[2]).unwrap();
        assert_eq!(cleared["kind"], serde_json::json!({ "type": "update", "taskId": "t1", "due": null }));
        let renamed = serde_json::to_value(&changes[3]).unwrap();
        assert_eq!(renamed["kind"], serde_json::json!({ "type": "update", "taskId": "t1", "content": "Only the name" }));
        assert_eq!(serde_json::to_value(&changes[4]).unwrap()["kind"], serde_json::json!({ "type": "move", "taskId": "t1", "projectId": "p2" }));
        assert_eq!(serde_json::to_value(&changes[6]).unwrap()["kind"]["type"], "uncompleteOccurrence");

        let task = NewTask { text: "Buy milk".into(), due: Some(day), project_id: Some("l2".into()), ..NewTask::default() };
        let text = serde_json::to_string(&task).unwrap();
        assert!(text.contains(r#""projectId":"l2""#), "{text}");
        assert_eq!(serde_json::from_str::<NewTask>(&text).unwrap(), task);
        assert_eq!(serde_json::from_str::<NewTask>(r#"{"text":"x"}"#).unwrap(), NewTask { text: "x".into(), ..NewTask::default() });
    }

    #[test]
    fn an_add_reads_and_writes_priority_and_labels_without_changing_the_old_shape() {
        // Old queue files: no priority, no labels.
        let old = serde_json::from_str::<NewTask>(r#"{"text":"x","due":null,"projectId":null}"#).unwrap();
        assert_eq!(old, NewTask { text: "x".into(), ..NewTask::default() });
        assert_eq!(old.priority, None);
        assert!(old.labels.is_empty());
        let full_old = serde_json::from_str::<NewTask>(r#"{"text":"x","due":{"date":"2026-11-14"},"projectId":"l2"}"#).unwrap();
        assert_eq!(full_old.due.as_ref().unwrap().date, "2026-11-14");
        assert_eq!(full_old.project_id.as_deref(), Some("l2"));
        assert_eq!(full_old.priority, None);
        assert!(full_old.labels.is_empty());
        // Without them, the JSON is exactly what it was.
        let plain = NewTask { text: "Buy milk".into(), project_id: Some("l2".into()), ..NewTask::default() };
        assert_eq!(serde_json::to_string(&plain).unwrap(), r#"{"text":"Buy milk","due":null,"projectId":"l2"}"#);
        // With them, they round-trip.
        let rich = NewTask { text: "Buy milk".into(), priority: Some(4), labels: vec!["home".into()], ..NewTask::default() };
        let text = serde_json::to_string(&rich).unwrap();
        assert_eq!(text, r#"{"text":"Buy milk","due":null,"projectId":null,"priority":4,"labels":["home"]}"#);
        assert_eq!(serde_json::from_str::<NewTask>(&text).unwrap(), rich);
    }

    #[test]
    fn a_test_run_with_only_a_notion_stand_in_keeps_todoist_off_the_real_service() {
        let only_notion = MockAddresses { notion: Some("http://127.0.0.1:8788".into()), ..MockAddresses::default() };
        assert!(only_notion.any());
        assert_eq!(only_notion.base(SourceKind::Notion, "https://api.notion.com").unwrap(), "http://127.0.0.1:8788");
        assert_eq!(
            only_notion.base(SourceKind::Todoist, "https://api.todoist.com").unwrap_err(),
            "this test run has no mock address for Todoist"
        );
        let only_todoist = MockAddresses { todoist: Some("http://127.0.0.1:8787".into()), ..MockAddresses::default() };
        assert_eq!(only_todoist.base(SourceKind::Notion, "https://api.notion.com").unwrap_err(), "this test run has no mock address for Notion");
        // Not a test run: the real services.
        let none = MockAddresses::default();
        assert!(!none.any());
        assert_eq!(none.base(SourceKind::Todoist, "https://api.todoist.com").unwrap(), "https://api.todoist.com");
    }

    #[test]
    fn a_test_run_without_a_google_stand_in_keeps_google_off_the_real_service() {
        // A test run that set only the Todoist and Notion stand-ins.
        let without_google =
            MockAddresses { todoist: Some("http://127.0.0.1:8787".into()), notion: Some("http://127.0.0.1:8788".into()), ..MockAddresses::default() };
        assert_eq!(
            without_google.base(SourceKind::GoogleTasks, "https://tasks.googleapis.com").unwrap_err(),
            "this test run has no mock address for Google"
        );
        assert_eq!(crate::google::GoogleUrls::of(&without_google).unwrap_err(), "this test run has no mock address for Google");
        // Only Google's: a test run all the same, and the others reach nothing.
        let only_google = MockAddresses { google: Some("http://127.0.0.1:8789".into()), ..MockAddresses::default() };
        assert!(only_google.any());
        assert_eq!(only_google.base(SourceKind::GoogleTasks, "https://tasks.googleapis.com").unwrap(), "http://127.0.0.1:8789");
        assert_eq!(only_google.base(SourceKind::Todoist, "https://api.todoist.com").unwrap_err(), "this test run has no mock address for Todoist");
        assert_eq!(only_google.base(SourceKind::Notion, "https://api.notion.com").unwrap_err(), "this test run has no mock address for Notion");
    }

    #[test]
    fn a_test_run_with_only_the_update_stand_in_reaches_no_real_task_service() {
        let only_updates = MockAddresses { update: Some("http://127.0.0.1:8795".into()), ..MockAddresses::default() };
        assert!(only_updates.any());
        for (kind, real) in [
            (SourceKind::Todoist, "https://api.todoist.com"),
            (SourceKind::Notion, "https://api.notion.com"),
            (SourceKind::GoogleTasks, "https://tasks.googleapis.com"),
            (SourceKind::MicrosoftTodo, "https://graph.microsoft.com"),
        ] {
            assert!(only_updates.base(kind, real).is_err(), "{kind:?}");
        }
        assert!(crate::google::GoogleUrls::of(&only_updates).is_err());
        assert!(crate::microsoft::MicrosoftUrls::of(&only_updates).is_err());
    }

    #[test]
    fn a_built_in_address_comes_first_and_empty_ones_count_as_none() {
        assert_eq!(pick(Some("http://127.0.0.1:9000/"), Some("http://127.0.0.1:8787".into())).as_deref(), Some("http://127.0.0.1:9000"));
        assert_eq!(pick(Some("  "), Some(" http://127.0.0.1:8787/ ".into())).as_deref(), Some("http://127.0.0.1:8787"));
        assert_eq!(pick(None, Some("   ".into())), None);
        assert_eq!(pick(None, None), None);
    }
}
