//! The hub: the five lanes, which of them are shown (the shown set, one to
//! five sources, in `SourceKind::ALL` order) and where new tasks go (the
//! default source, always one of them). Everything outside `sync` reaches the
//! lanes through it, as `app.state::<SyncEngine>()`.
//!
//! A request of the pages names its source when it can; one that does not
//! goes to the shown lane that holds the id it is about, else to the default
//! one. With one source shown every request goes to that lane, exactly as it
//! went to the one engine there was before. Ids are never rewritten: each
//! lane keeps the ids its service gives.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use tauri::{AppHandle, Manager, Runtime};

use super::{DataBundle, DoneListener, DoneToday, Lane, Occurrence, PendingItem, TaskEdit, Timings, Unchanged, MIN_GAP};
use crate::credentials::{CredentialManager, LocalStore, SecretStore, LOCAL_FILE};
use crate::google::GoogleAuth;
use crate::microsoft::MicrosoftAuth;
use crate::source::markdown::{Folders, MarkdownOptions, MarkdownSource};
use crate::source::model::{DueInput, Project, Task};
use crate::source::notion::{NotionDatabase, NotionMapping, NotionSchema};
use crate::source::{self, Source, SourceInfo, SourceKind, Sources};

/// Which sources are shown, and where new tasks go.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    /// One to five, in `SourceKind::ALL` order.
    kinds: Vec<SourceKind>,
    /// Always among `kinds`.
    default: SourceKind,
}

/// The sync engine the app holds: the hub over one lane per source.
pub struct SyncEngine {
    /// One per source, in `SourceKind::ALL` order; all five always exist.
    lanes: [Arc<Lane>; 5],
    shown: Mutex<Shown>,
    /// One change of the shown set (or disconnect of a shown source) at a time.
    changing: tokio::sync::Mutex<()>,
    sources: Arc<Sources>,
    /// A test run against stand-ins: their credential entries are used.
    mock: bool,
    /// An update's setup is about to take over (updates.rs): ticks, adds,
    /// edits, moves, restores and discards are refused, since the program
    /// ends without sending them.
    leaving: AtomicBool,
}

/// What a change to the tasks made while an update's setup takes over is told.
const LEAVING: &str = "Tickpane is installing an update. Do it again once Tickpane has started again.";

/// A shown set as it is kept: each source once, in `SourceKind::ALL` order,
/// never empty (`default` alone, when nothing is given), and the default
/// among them (the first, when it is not).
pub fn normalised(kinds: &[SourceKind], default: SourceKind) -> (Vec<SourceKind>, SourceKind) {
    let mut shown: Vec<SourceKind> = SourceKind::ALL.into_iter().filter(|kind| kinds.contains(kind)).collect();
    if shown.is_empty() {
        shown.push(default);
    }
    let default = if shown.contains(&default) { default } else { shown[0] };
    (shown, default)
}

/// "Notion's", "Google Tasks'".
fn possessive(kind: SourceKind) -> String {
    let name = kind.name();
    if name.ends_with('s') {
        format!("{name}'")
    } else {
        format!("{name}'s")
    }
}

/// Why a request for a source that is not shown is not made.
fn not_shown(kind: SourceKind) -> String {
    format!("Show {} tasks in Settings first.", possessive(kind))
}

impl SyncEngine {
    /// `shown` and `default` are the settings' (`Settings::shown`, `source`).
    /// `google` is the Google sign-in, which Google Tasks shares with the
    /// calendar; `microsoft` the Microsoft sign-in, which Microsoft To Do
    /// shares with Outlook Calendar. The Markdown notes' folder is kept in
    /// the config folder.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cache_dir: PathBuf,
        config_dir: &Path,
        shown: Vec<SourceKind>,
        default: SourceKind,
        filter_query: Option<String>,
        notion_mapping: Option<NotionMapping>,
        markdown_options: MarkdownOptions,
        google: Arc<GoogleAuth>,
        microsoft: Arc<MicrosoftAuth>,
    ) -> Result<SyncEngine, String> {
        let markdown = Arc::new(MarkdownSource::new(cache_dir.clone(), markdown_options, Folders::of_this_run()));
        let sources = Sources::new(notion_mapping, google, markdown, microsoft)?;
        let local = Arc::new(LocalStore::new(config_dir.join(LOCAL_FILE)));
        Ok(SyncEngine::with_parts(sources, Arc::new(CredentialManager), local, source::mock_mode(), cache_dir, &shown, default, filter_query, Timings::default()))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn with_parts(
        sources: Sources,
        secrets: Arc<dyn SecretStore>,
        local: Arc<dyn SecretStore>,
        mock: bool,
        cache_dir: PathBuf,
        shown: &[SourceKind],
        default: SourceKind,
        filter_query: Option<String>,
        timings: Timings,
    ) -> SyncEngine {
        let (shown, default) = normalised(shown, default);
        let sources = Arc::new(sources);
        // Only one source runs filters (Todoist); the filter view's query is its.
        let filtering = shown.iter().copied().find(|kind| sources.get(*kind).capabilities().filters);
        let lanes = SourceKind::ALL.map(|kind| {
            let query = filter_query.clone().filter(|_| filtering == Some(kind));
            Arc::new(Lane::new(kind, sources.clone(), secrets.clone(), local.clone(), mock, cache_dir.clone(), timings, shown.contains(&kind), query))
        });
        SyncEngine { lanes, shown: Mutex::new(Shown { kinds: shown, default }), changing: tokio::sync::Mutex::new(()), sources, mock, leaving: AtomicBool::new(false) }
    }

    /// From now on, ticks and adds are refused (an update's setup is about to
    /// take over), or, with false, taken again (it did not start).
    pub fn set_leaving(&self, on: bool) {
        self.leaving.store(on, SeqCst);
    }

    /// Refuses a change to the tasks while an update's setup takes over: one
    /// on its way when the program ends would be lost.
    fn not_leaving(&self) -> Result<(), String> {
        if self.leaving.load(SeqCst) {
            return Err(LEAVING.into());
        }
        Ok(())
    }

    fn held(&self) -> MutexGuard<'_, Shown> {
        self.shown.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The lane of a source, shown or not.
    pub fn lane(&self, kind: SourceKind) -> &Arc<Lane> {
        let index = SourceKind::ALL.iter().position(|each| *each == kind).unwrap_or(0);
        &self.lanes[index]
    }

    /// The sources whose tasks the widget shows, in `SourceKind::ALL` order.
    pub fn shown(&self) -> Vec<SourceKind> {
        self.held().kinds.clone()
    }

    pub fn is_shown(&self, kind: SourceKind) -> bool {
        self.held().kinds.contains(&kind)
    }

    /// Where new tasks go unless the user picks another source.
    pub fn default_kind(&self) -> SourceKind {
        self.held().default
    }

    pub(super) fn default_lane(&self) -> &Arc<Lane> {
        self.lane(self.default_kind())
    }

    fn shown_lanes(&self) -> Vec<Arc<Lane>> {
        self.shown().into_iter().map(|kind| self.lane(kind).clone()).collect()
    }

    /// The lane a request is for. With a source named, that source's, which
    /// must be shown. Without one, the shown lane that holds `id` (a task, a
    /// task waiting to be added, a waiting change or a completion), else the
    /// default one. The error is a sentence for the user.
    pub fn route(&self, source: Option<SourceKind>, id: Option<&str>) -> Result<&Arc<Lane>, String> {
        let Shown { kinds, default } = self.held().clone();
        if let Some(kind) = source {
            return if kinds.contains(&kind) { Ok(self.lane(kind)) } else { Err(not_shown(kind)) };
        }
        if kinds.len() > 1 {
            if let Some(kind) = id.and_then(|id| kinds.iter().copied().find(|kind| self.lane(*kind).holds_id(id))) {
                return Ok(self.lane(kind));
            }
        }
        Ok(self.lane(default))
    }

    /// Every shown source's tasks, status and filter result, in `SourceKind::ALL` order.
    pub fn lanes(&self) -> Vec<DataBundle> {
        self.shown_lanes().iter().map(|lane| lane.bundle()).collect()
    }

    /// A source's projects (task lists) alone, in their order; the default
    /// source's when none is named. None for a source that is not shown.
    pub fn projects(&self, source: Option<SourceKind>) -> Vec<Project> {
        self.lane(source.unwrap_or_else(|| self.default_kind())).projects()
    }

    /// The label names a source's tasks know, for quick add's parser; the
    /// default source's when none is named.
    pub fn labels(&self, source: Option<SourceKind>) -> Vec<String> {
        self.lane(source.unwrap_or_else(|| self.default_kind())).labels()
    }

    /// The name of the default source's entry in Credential Manager.
    pub fn token_entry(&self) -> &'static str {
        self.default_kind().credential_target(self.mock)
    }

    /// The Markdown notes source, for its options and what Settings shows of it.
    pub fn markdown(&self) -> Option<Arc<MarkdownSource>> {
        self.sources.markdown()
    }

    /// The saved secret of a source that keeps it outside Credential Manager
    /// because it is none (the Markdown notes' folder), for Settings to show.
    pub fn local_secret(&self, kind: SourceKind) -> Option<String> {
        self.lane(kind).local_secret()
    }

    /// Whether any source has a secret saved: read for every source at start
    /// (a secret that could not be read counts as none) and kept up to date by
    /// connecting and disconnecting. Cheap: nothing is asked of Credential Manager.
    pub fn any_connected(&self) -> bool {
        self.lanes.iter().any(|lane| lane.is_connected())
    }

    /// Every source as the pages see it, Todoist first. Cheap: nothing is asked of Credential Manager.
    pub fn source_infos(&self) -> Vec<SourceInfo> {
        let Shown { kinds, default } = self.held().clone();
        SourceKind::ALL
            .into_iter()
            .map(|kind| {
                let (source, lane) = (self.sources.get(kind), self.lane(kind));
                debug_assert_eq!(source.kind(), kind);
                let shown = kinds.contains(&kind);
                let own = if shown { lane.live_setup() } else { None };
                SourceInfo {
                    kind,
                    name: kind.name(),
                    capabilities: source.capabilities(),
                    token_entry: kind.credential_target(self.mock),
                    connected: lane.is_connected(),
                    active: shown,
                    is_default: kind == default,
                    setup: own.or_else(|| source.setup_needed()),
                }
            })
            .collect()
    }

    /// Whether the widget shows this task of this source (for the focus task).
    pub fn shows_task(&self, source: SourceKind, id: &str) -> bool {
        self.is_shown(source) && self.lane(source).has_task(id)
    }

    /// The service of the lane that holds a task, for opening it in its app.
    /// The error is a sentence for the user.
    pub fn source_of_task(&self, source: Option<SourceKind>, id: &str) -> Result<Arc<dyn Source>, String> {
        let lane = self.route(source, Some(id))?;
        if !lane.has_task(id) {
            return Err(format!("That task is no longer in {}.", lane.kind().name()));
        }
        Ok(self.sources.get(lane.kind()))
    }

    /// Whether a shown source has a project (task list) of this id.
    pub fn knows_project(&self, id: &str) -> bool {
        self.shown_lanes().iter().any(|lane| lane.knows_project(id))
    }

    /// The shown source that runs filter views (Todoist), if one is shown.
    pub fn filter_source(&self) -> Option<SourceKind> {
        self.shown().into_iter().find(|kind| self.sources.get(*kind).capabilities().filters)
    }

    /// What has become of a task's occurrence at `due`, by its source (the
    /// lane that holds the id when the entry names none). Gone when that
    /// source is not shown.
    pub fn occurrence(&self, source: Option<SourceKind>, id: &str, due: &str) -> Occurrence {
        match self.route(source, Some(id)) {
            Ok(lane) => lane.occurrence(id, due),
            Err(_) => Occurrence::Gone,
        }
    }

    /// Asks every shown source for a sync now (subject to `MIN_GAP`).
    pub fn refresh(&self) {
        for lane in self.shown_lanes() {
            lane.refresh();
        }
    }

    /// Asks one source for a sync now, if it is shown.
    pub fn refresh_lane(&self, kind: SourceKind) {
        if self.is_shown(kind) {
            self.lane(kind).refresh();
        }
    }

    /// Tells the engine which filter the page is showing, or `None` for the
    /// other views. It goes to the shown source that runs filters; with none
    /// shown there is nothing to run it with.
    pub fn set_filter_query<R: Runtime>(&self, app: &AppHandle<R>, query: Option<String>) {
        if let Some(kind) = self.filter_source() {
            self.lane(kind).set_filter_query(app, query);
        }
    }

    // ------------------------------------------------------------ the tasks

    /// Hides a task as done; its source is told a few seconds later, unless
    /// `undo_complete` comes first.
    pub fn complete<R: Runtime>(&self, app: &AppHandle<R>, source: Option<SourceKind>, id: String) -> Result<(), String> {
        if self.leaving.load(SeqCst) {
            return Err(LEAVING.into());
        }
        self.route(source, Some(&id))?.complete(app, id)
    }

    /// Brings back every ticked task that its source has not been told about yet.
    pub fn undo_complete<R: Runtime>(&self, app: &AppHandle<R>) {
        for lane in self.shown_lanes() {
            lane.undo_complete(app);
        }
    }

    /// Changes a task, in its own source. A move to a project of another
    /// source is refused before anything is sent: Tickpane never moves a
    /// task between sources.
    pub async fn update<R: Runtime>(&self, app: &AppHandle<R>, edit: TaskEdit) -> Result<(), String> {
        self.not_leaving()?;
        let lane = self.route(edit.source, Some(&edit.id))?.clone();
        if let Some(reason) = self.move_across(&lane, &edit) {
            return Err(format!("Not changed. {reason}"));
        }
        lane.update(app, edit).await
    }

    /// Why an edit is not made at all: it moves the task to a project that
    /// its own source does not have, but another shown source does.
    fn move_across(&self, lane: &Lane, edit: &TaskEdit) -> Option<String> {
        let project_id = edit.project_id.as_deref()?;
        if lane.knows_project(project_id) {
            return None;
        }
        let other = self.shown().into_iter().filter(|kind| *kind != lane.kind()).find(|kind| self.lane(*kind).knows_project(project_id))?;
        Some(format!("Tickpane cannot move a task from {} to {}.", lane.kind().name(), other.name()))
    }

    /// Changes several tasks in one go, each in its own source: the edits of
    /// each source go together, as they always have, and the sources' at the
    /// same time, so that one slow source holds up no other. Returns the ones that
    /// were not changed, each with the reason; the error is for when nothing
    /// could be tried at all.
    pub async fn update_many<R: Runtime>(&self, app: &AppHandle<R>, edits: Vec<TaskEdit>) -> Result<Vec<Unchanged>, String> {
        self.not_leaving()?;
        if edits.is_empty() {
            // Answered by the default source, as one source always answered it.
            let lane = self.default_lane().clone();
            return lane.update_many(app, edits).await;
        }
        let mut unchanged: Vec<Unchanged> = Vec::new();
        let mut groups: Vec<(Arc<Lane>, Vec<TaskEdit>)> = Vec::new();
        for edit in edits {
            let lane = match self.route(edit.source, Some(&edit.id)) {
                Ok(lane) => lane.clone(),
                Err(reason) => {
                    unchanged.push(Unchanged { id: edit.id.clone(), name: String::new(), reason });
                    continue;
                }
            };
            if let Some(reason) = self.move_across(&lane, &edit) {
                unchanged.push(Unchanged { id: edit.id.clone(), name: lane.task_name(&edit.id), reason });
                continue;
            }
            match groups.iter_mut().find(|(each, _)| each.kind() == lane.kind()) {
                Some((_, group)) => group.push(edit),
                None => groups.push((lane, vec![edit])),
            }
        }
        // Each source's edits are sent at the same time as the others', so a
        // slow or silent source holds up only its own; the answers are taken
        // in the order the sources came.
        let sending: Vec<_> = groups
            .into_iter()
            .map(|(lane, group)| {
                let named: Vec<(String, String)> = group.iter().map(|edit| (edit.id.clone(), lane.task_name(&edit.id))).collect();
                let (app, kind) = (app.clone(), lane.kind());
                (named, kind, tauri::async_runtime::spawn(async move { lane.update_many(&app, group).await }))
            })
            .collect();
        let (mut tried, mut stopped) = (false, None);
        for (named, kind, sent) in sending {
            let answer = sent.await.unwrap_or_else(|error| {
                eprintln!("sync: the changes for {} stopped: {error}", kind.name());
                Err(format!("Not changed. Something went wrong in Tickpane while changing it in {}.", kind.name()))
            });
            match answer {
                Ok(more) => {
                    tried = true;
                    unchanged.extend(more);
                }
                Err(reason) => {
                    unchanged.extend(named.into_iter().map(|(id, name)| Unchanged { id, name, reason: reason.clone() }));
                    stopped.get_or_insert(reason);
                }
            }
        }
        match stopped {
            // Nothing could be tried anywhere: as with one source, the reason alone.
            Some(reason) if !tried && unchanged.iter().all(|each| each.reason == reason) => Err(reason),
            _ => Ok(unchanged),
        }
    }

    /// Adds a task to `source`, or to the default source when none is named.
    /// The rest as `Lane::add_with`.
    #[allow(clippy::too_many_arguments)]
    pub async fn add_with<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        source: Option<SourceKind>,
        text: String,
        due: Option<DueInput>,
        project_id: Option<String>,
        priority: Option<u8>,
        labels: Vec<String>,
    ) -> Result<Option<Task>, String> {
        if self.leaving.load(SeqCst) {
            return Err(LEAVING.into());
        }
        let lane = self.route(Some(source.unwrap_or_else(|| self.default_kind())), None)?.clone();
        lane.add_with(app, text, due, project_id, priority, labels).await
    }

    /// A task's description, from its source.
    pub async fn description<R: Runtime>(&self, app: &AppHandle<R>, source: Option<SourceKind>, id: &str) -> Result<Option<String>, String> {
        let lane = self.route(source, Some(id))?.clone();
        lane.description(app, id).await
    }

    /// Takes a completion back, in its source.
    pub async fn restore<R: Runtime>(&self, app: &AppHandle<R>, source: Option<SourceKind>, key: String) -> Result<(), String> {
        self.not_leaving()?;
        let lane = self.route(source, Some(&key))?.clone();
        lane.restore(app, key).await
    }

    /// What was completed lately in each shown source, in `SourceKind::ALL` order.
    pub fn done_today(&self) -> Vec<DoneToday> {
        self.shown_lanes().iter().map(|lane| lane.done_today()).collect()
    }

    /// Calls `listener` with each source's done list right after the pages
    /// were sent it: one list of a source at a time, in the order they were
    /// sent. (A listener of Tauri's own, `listen_any`, hears an event that is
    /// sent while another thread is sending one late, after newer ones: right
    /// after that other event if it has a listener too, else only after a
    /// later event that has one, or never.) Set once, and called with the
    /// lane's turn held (`Lane::publish_done`), so it must not have a done
    /// list sent itself.
    pub fn on_done_today(&self, listener: impl Fn(&DoneToday) + Send + Sync + 'static) {
        let listener: DoneListener = Arc::new(listener);
        for lane in &self.lanes {
            let _ = lane.done_listener.set(listener.clone());
        }
    }

    /// Has every shown source's list of completed tasks read again.
    pub fn refresh_done<R: Runtime>(&self, app: &AppHandle<R>) {
        for lane in self.shown_lanes() {
            lane.refresh_done(app);
        }
    }

    /// The changes waiting to be sent, each with its source: the shown
    /// sources in `SourceKind::ALL` order, each one's oldest first.
    pub fn pending_items(&self) -> Vec<PendingItem> {
        self.shown_lanes().iter().flat_map(|lane| lane.pending_items()).collect()
    }

    /// Drops one waiting change, of its source.
    pub fn discard_pending<R: Runtime>(&self, app: &AppHandle<R>, source: Option<SourceKind>, id: &str) -> Result<(), String> {
        self.not_leaving()?;
        self.route(source, Some(id))?.discard_pending(app, id)
    }

    // ----------------------------------------------------- the shown sources

    /// Shows `kinds`' tasks, with new tasks going to `default`. With two or
    /// more, each that joins them, and a default newly chosen, must be
    /// connected (one already shown stays shown when its secret is gone, so
    /// that it can be turned off); one alone may not be, and then its connect
    /// screen shows. The sources that leave are hidden first (their
    /// ticked tasks and waiting changes sent, their caches saved), then the
    /// new ones are shown from their caches. Returns whether anything
    /// changed: the same set and default change nothing, and only another
    /// default changes no lane.
    ///
    /// The error is a sentence for the user. When a source refuses to be
    /// hidden (what was ticked in it could not be sent), the ones hidden
    /// before it stay hidden, nothing new is shown, and the shown set is the
    /// one actually shown (`shown`), for the settings to keep.
    pub async fn set_shown<R: Runtime>(&self, app: &AppHandle<R>, kinds: Vec<SourceKind>, default: SourceKind) -> Result<bool, String> {
        let _changing = self.changing.lock().await;
        let (kinds, default) = normalised(&kinds, default);
        let current = self.held().clone();
        if kinds == current.kinds && default == current.default {
            return Ok(false);
        }
        if kinds.len() > 1 {
            // A source joining several, or newly chosen for new tasks, must be
            // connected. One already shown keeps its place when its secret is
            // gone (it shows its notice line), so that it can be turned off
            // and the others can change around it.
            let joining = |kind: &SourceKind| !current.kinds.contains(kind) || (*kind == default && default != current.default);
            if let Some(missing) = kinds.iter().filter(|kind| joining(kind)).find(|kind| !self.lane(**kind).is_connected()) {
                return Err(format!("Connect {} first.", missing.name()));
            }
        }
        // What could stop a source from being shown is known before any is hidden.
        let mut entering: Vec<(SourceKind, Option<String>)> = Vec::new();
        for kind in kinds.iter().copied().filter(|kind| !current.kinds.contains(kind)) {
            entering.push((kind, self.lane(kind).ready_to_show()?));
        }
        let mut left: Vec<SourceKind> = Vec::new();
        for kind in current.kinds.iter().copied().filter(|kind| !kinds.contains(kind)) {
            if let Err(reason) = self.lane(kind).hide(app).await {
                let actual: Vec<SourceKind> = current.kinds.iter().copied().filter(|kind| !left.contains(kind)).collect();
                let default = [default, current.default].into_iter().find(|kind| actual.contains(kind)).unwrap_or(actual[0]);
                *self.held() = Shown { kinds: actual, default };
                return Err(reason);
            }
            left.push(kind);
        }
        for (kind, token) in entering {
            self.lane(kind).show(app, token).await;
        }
        *self.held() = Shown { kinds, default };
        Ok(true)
    }

    /// Shows `kind`'s tasks alone, with new tasks going there: one shown
    /// source switching to another is the switch there always was.
    pub async fn set_source<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind) -> Result<bool, String> {
        self.set_shown(app, vec![kind], kind).await
    }

    /// Checks a source's secret and, if the source accepts it, saves it
    /// (`Lane::connect_source`).
    pub async fn connect_source<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind, token: String) -> Result<(), String> {
        self.lane(kind).connect_source(app, token).await
    }

    /// Takes a secret that the source's own sign-in has already saved (`Lane::take_secret`).
    pub async fn take_secret<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind, secret: String) -> Option<String> {
        self.lane(kind).take_secret(app, secret).await
    }

    /// Forgets a source's account (`Lane::disconnect`). A shown source among
    /// several then leaves the shown set (the default moving to the first
    /// that remains, when it was the default); the only one shown stays, and
    /// shows its connect screen. Returns the note, and whether it was shown.
    pub async fn disconnect_source<R: Runtime>(&self, app: &AppHandle<R>, kind: SourceKind) -> Result<(Option<String>, bool), String> {
        let _changing = self.changing.lock().await;
        let lane = self.lane(kind).clone();
        let (note, was_shown) = lane.disconnect(app).await?;
        let removed = {
            let mut held = self.held();
            let removed = was_shown && held.kinds.len() > 1 && held.kinds.contains(&kind);
            if removed {
                held.kinds.retain(|each| *each != kind);
                if held.default == kind {
                    held.default = held.kinds[0];
                }
            }
            removed
        };
        if removed {
            // It holds nothing by now; its loop waits until it is shown again.
            lane.lock().shown = false;
        }
        Ok((note, was_shown))
    }

    // ---------------------------------------------------------------- Notion

    /// The databases shared with the Notion integration, for the settings page.
    pub async fn notion_databases(&self) -> Result<Vec<NotionDatabase>, String> {
        self.lane(SourceKind::Notion).notion_databases().await
    }

    /// A Notion data source's properties and a suggested mapping.
    pub async fn notion_schema(&self, data_source_id: &str) -> Result<NotionSchema, String> {
        self.lane(SourceKind::Notion).notion_schema(data_source_id).await
    }

    /// Puts a Notion mapping in use (`Lane::set_notion_mapping`).
    pub async fn set_notion_mapping<R: Runtime>(&self, app: &AppHandle<R>, mapping: NotionMapping) -> Result<(), String> {
        self.lane(SourceKind::Notion).set_notion_mapping(app, mapping).await
    }

    // ------------------------------------------------------------------ exit

    /// Before the app closes: every shown source's ticked tasks join its
    /// queue, whose file is written first; then each source's queued closes
    /// go out, all sources at once, within one exit timeout. What goes
    /// through leaves the files; the rest is sent after the first sync of the
    /// next start.
    ///
    /// This is also what stands between a task ticked a moment ago and
    /// Windows shutting down: Windows waits for the app's answer to its
    /// end-of-session message for about five seconds, so the sources are
    /// never waited for one after the other.
    pub fn finish_closes(&self) {
        let lanes = self.shown_lanes();
        for lane in &lanes {
            lane.closings_to_queue();
        }
        tauri::async_runtime::block_on(async move {
            let sending: Vec<_> = lanes.into_iter().map(|lane| tauri::async_runtime::spawn(async move { lane.send_queued_closes().await })).collect();
            for each in sending {
                let _ = each.await;
            }
        });
    }

    /// Writes every shown source's cache one last time before the app exits.
    pub fn flush(&self) {
        for lane in self.shown_lanes() {
            lane.flush();
        }
    }
}

/// Starts one background loop per source: sync, wait for the timer or a
/// refresh request, repeat. A lane that is not shown waits until it is.
pub fn start(app: &AppHandle) {
    for kind in SourceKind::ALL {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let lane = app.state::<SyncEngine>().lane(kind).clone();
            let mut last_cycle: Option<Instant> = None;
            loop {
                if let Some(since) = last_cycle.map(|at| at.elapsed()) {
                    if since < MIN_GAP {
                        tokio::time::sleep(MIN_GAP - since).await;
                    }
                }
                let delay = lane.cycle(&app).await;
                last_cycle = Some(Instant::now());
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = lane.wake.notified() => {}
                }
            }
        });
    }
}
