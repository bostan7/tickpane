//! App state and the actions the tray, the pages and Windows can trigger.
//! Everything here runs on the main (UI) thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, LogicalSize, Manager};

use crate::calendar::CalendarEngine;
use crate::desktop_pin::{self, PinEvent, PinStatus};
use crate::diagnostics;
use crate::effects::{self, Backdrop, Tint};
use crate::geometry::{self, Monitor, SavedGeometry};
use crate::google::{GoogleAuth, GoogleStatus};
use crate::hotkey::{self, Action, HotkeyEvent, HotkeyStatus};
use crate::local_start;
use crate::microsoft::calendar::OutlookEngine;
use crate::microsoft::{GrantedScopes, MicrosoftAuth, MicrosoftStatus};
use crate::quick_add;
use crate::reminders::Reminders;
use crate::settings::{self, Loaded, Settings, View};
use crate::settings_window;
use crate::skins::{self, Skin, SkinLook, SkinSummary};
use crate::source::markdown::{MarkdownOptions, MarkdownUi};
use crate::source::notion::NotionMapping;
use crate::source::{self, SourceInfo, SourceKind};
use crate::summary::Summary;
use crate::sync::SyncEngine;
use crate::tray::TrayHandles;
use crate::updates::Updates;
use crate::win::{self, RawHwnd};

pub const WIDGET_LABEL: &str = "widget";
const UI_STATE_EVENT: &str = "ui-state";
/// Tells the widget's page which task to open, when a reminder is clicked.
const REVEAL_TASK_EVENT: &str = "reveal-task";
/// Tells every page the skin has changed, with what to apply (`SkinLook`).
const SKIN_CHANGED_EVENT: &str = "skin-changed";
/// Tells an open settings page to take the section to scroll to (`take_settings_focus`).
const SETTINGS_FOCUS_EVENT: &str = "settings-focus";
/// The tray icon's id, as tray.rs gives it when it builds the icon.
const TRAY_ID: &str = "tickpane";

/// How many tasks are due, as the widget's page counts them for its Today
/// view, how many were completed today, and how many changes wait to be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DueCounts {
    pub today: u32,
    pub overdue: u32,
    #[serde(default)]
    pub done: u32,
    #[serde(default)]
    pub pending: u32,
}

/// The skin in use and its id.
struct ActiveSkin {
    id: String,
    skin: Skin,
}

pub struct AppState {
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    /// Where installed skins are kept, beside the settings file.
    skins_dir: PathBuf,
    skin: Mutex<ActiveSkin>,
    /// Why the chosen skin could not be loaded at startup, until the user has read it.
    skin_notice: Mutex<Option<String>>,
    /// False while a settings file that could not be read is still in place.
    /// It is the user's to repair, so nothing is written over it.
    settings_writable: bool,
    /// What went wrong with the settings file at startup, until the user has read it.
    settings_problem: Mutex<Option<String>>,
    widget: AtomicIsize,
    backdrop: OnceLock<Backdrop>,
    tray: OnceLock<TrayHandles>,
    /// The widget has been shown (or deliberately left hidden) after startup.
    revealed: AtomicBool,
    /// What the widget's page last counted, for the tray tooltip.
    counts: Mutex<Option<DueCounts>>,
    /// The arrangement of monitors (`geometry::layout_key`) the widget was
    /// last laid out on; `None` before the first time.
    layout: Mutex<Option<String>>,
    /// A hash of the backup file last previewed, so that applying refuses a
    /// file that changed after the user saw what it would do.
    backup_hash: Mutex<Option<[u8; 32]>>,
    /// The section the settings page should scroll to when it next asks
    /// (`take_settings_focus`), such as "updates" after a click on the
    /// notice of an update.
    settings_focus: Mutex<Option<String>>,
}

impl AppState {
    pub fn new(loaded: Loaded, settings_path: PathBuf, skins_dir: PathBuf, start: skins::Start) -> Self {
        effects::set_popup_colour(start.skin.tint);
        AppState {
            settings: Mutex::new(loaded.settings),
            settings_path,
            skins_dir,
            skin: Mutex::new(ActiveSkin { id: start.id, skin: start.skin }),
            skin_notice: Mutex::new(start.notice),
            settings_writable: loaded.writable,
            settings_problem: Mutex::new(loaded.problem),
            widget: AtomicIsize::new(0),
            backdrop: OnceLock::new(),
            tray: OnceLock::new(),
            revealed: AtomicBool::new(false),
            counts: Mutex::new(None),
            layout: Mutex::new(None),
            backup_hash: Mutex::new(None),
            settings_focus: Mutex::new(None),
        }
    }

    /// Remembers (or, with `None`, forgets) the hash of the backup file that was previewed.
    pub fn set_backup_hash(&self, hash: Option<[u8; 32]>) {
        *held(&self.backup_hash) = hash;
    }

    pub fn backup_hash(&self) -> Option<[u8; 32]> {
        *held(&self.backup_hash)
    }

    pub fn attach_widget(&self, hwnd: RawHwnd, backdrop: Backdrop) {
        self.widget.store(hwnd, Relaxed);
        let _ = self.backdrop.set(backdrop);
    }

    pub fn attach_tray(&self, tray: TrayHandles) {
        let _ = self.tray.set(tray);
    }

    pub fn settings(&self) -> Settings {
        held(&self.settings).clone()
    }

    fn backdrop(&self) -> Backdrop {
        self.backdrop.get().copied().unwrap_or(Backdrop::None)
    }

    pub fn skins_dir(&self) -> &Path {
        &self.skins_dir
    }

    /// How dense the widget's glass is drawn, in percent: the user's opacity
    /// and the skin's own density together.
    pub fn glass_opacity(&self) -> u8 {
        skins::effective_glass(self.settings().opacity, held(&self.skin).skin.glass)
    }

    /// The widget's tint: the skin's glass colour at the density in use.
    pub fn glass_tint(&self) -> Tint {
        let colour = held(&self.skin).skin.tint;
        effects::tint_with(colour, self.glass_opacity())
    }
}

/// A panic while holding one of these locks leaves what it guards intact.
fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What the pages and the tray render. Mirrored by `UiState` in src/lib/backend.ts.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    pub locked: bool,
    pub visible: bool,
    pub pin: PinStatus,
    pub monitor: Option<MonitorSummary>,
    pub backdrop: Backdrop,
    pub view: View,
    pub collapsed_groups: Vec<String>,
    /// The day weeks start on in Windows' regional settings, 0 (Sunday) to 6.
    pub first_weekday: u8,
    /// The hotkey that opens quick add, and whether it works.
    pub hotkey: HotkeyStatus,
    /// The hotkey that brings the widget in front of the windows, and whether it works.
    pub peek_hotkey: HotkeyStatus,
    /// The widget is in front of the windows for a look, until Esc or a click elsewhere.
    pub peeking: bool,
    /// How dense the widget's glass is, in percent: the user's slider.
    pub opacity: u8,
    /// How dense the glass is drawn, in percent: the slider and the skin together.
    pub glass_opacity: u8,
    /// Why the chosen skin could not be loaded at startup, until the user has read this.
    pub skin_notice: Option<String>,
    /// The size of what the widget shows, in percent of the normal size.
    pub text_size: u16,
    /// The widget is folded down to its title and a count of its tasks.
    pub compact: bool,
    /// The widget's width in logical pixels, as it is saved.
    pub width: f64,
    /// A Windows notification when a task with a time of day comes due.
    pub reminders: bool,
    /// How long before the task's time it comes, in minutes.
    pub reminder_lead: u16,
    /// Why reminders cannot show, when Windows will not show them.
    pub reminder_note: Option<String>,
    /// A quiet notification once a day saying what the day holds.
    pub morning_summary: bool,
    /// When it comes, in minutes after midnight (480 is 08:00).
    pub morning_summary_minutes: u16,
    /// Tasks due today and overdue; `None` while the widget has none to count.
    pub counts: Option<DueCounts>,
    /// Set when the settings file could not be read at startup, until the user has read this.
    pub settings_problem: Option<String>,
    /// The name of the default source's token entry in Windows Credential Manager.
    pub token_entry: &'static str,
    /// A test run against stand-ins for the task services.
    pub mock_api: bool,
    pub version: &'static str,
    /// The default source: where new tasks go. With one source shown, the
    /// one the tasks come from.
    pub source: SourceInfo,
    /// Every source, Todoist first; `active` for those shown.
    pub sources: Vec<SourceInfo>,
    /// The sources whose tasks the widget shows, in `SourceKind::ALL` order.
    pub shown: Vec<SourceKind>,
    /// The Google sign-in, for Google Tasks and Google Calendar.
    pub google: GoogleStatus,
    /// The Microsoft sign-in, for Microsoft To Do and Outlook Calendar.
    pub microsoft: MicrosoftStatus,
    /// Quick add reads dates and the like out of the text, for a source that
    /// does not read it itself.
    pub parse_add_text: bool,
    /// The Markdown notes: the folder, the options and what cannot be read.
    pub markdown: MarkdownUi,
    /// Where the tasks are kept has not been chosen yet (a first start): the
    /// widget offers its chooser while it shows its connect screen.
    pub choose_source: bool,
}

#[derive(Clone, Serialize)]
pub struct MonitorSummary {
    pub name: String,
    pub scale: f64,
}

pub fn ui_state(app: &AppHandle) -> UiState {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let counts = *held(&state.counts);
    let settings_problem = held(&state.settings_problem).clone();
    let skin_notice = held(&state.skin_notice).clone();
    let engine = app.state::<SyncEngine>();
    let sources = engine.source_infos();
    let source = sources.iter().find(|each| each.is_default).or(sources.first()).cloned().expect("there is always a source");
    let google = GoogleStatus { calendars: settings.google.calendars.clone(), ..app.state::<Arc<GoogleAuth>>().status() };
    let microsoft = MicrosoftStatus { calendars: settings.microsoft.calendars.clone(), ..app.state::<Arc<MicrosoftAuth>>().status() };
    let folder = engine.local_secret(SourceKind::Markdown);
    // Asked of Windows once a run, without checking the folder (local_start).
    let this_pc_folder = local_start::shown_folder();
    let markdown = match engine.markdown() {
        Some(source) => MarkdownUi { this_pc_folder, ..source.ui(folder) },
        None => MarkdownUi { folder, test_root: None, options: settings.markdown.clone(), problems: Vec::new(), this_pc_folder },
    };
    UiState {
        locked: settings.locked,
        visible: settings.visible,
        pin: desktop_pin::status(),
        monitor: geometry::monitor_of(state.widget.load(Relaxed))
            .map(|monitor| MonitorSummary { name: monitor.name, scale: monitor.scale }),
        backdrop: state.backdrop(),
        view: settings.view,
        collapsed_groups: settings.collapsed_groups,
        first_weekday: win::first_weekday(),
        hotkey: hotkey::status(Action::QuickAdd),
        peek_hotkey: hotkey::status(Action::Peek),
        peeking: desktop_pin::is_peeking(),
        opacity: settings.opacity,
        glass_opacity: state.glass_opacity(),
        skin_notice,
        text_size: settings.text_size,
        compact: settings.compact,
        width: settings.geometry.as_ref().map_or(geometry::DEFAULT_WIDTH, |saved| saved.width),
        reminders: settings.reminders,
        reminder_lead: settings.reminder_lead,
        reminder_note: app.try_state::<Reminders>().and_then(|reminders| reminders.note()),
        morning_summary: settings.morning_summary,
        morning_summary_minutes: settings.morning_summary_minutes,
        counts,
        settings_problem,
        token_entry: engine.token_entry(),
        mock_api: source::mock_mode(),
        version: env!("CARGO_PKG_VERSION"),
        source,
        sources,
        shown: engine.shown(),
        google,
        microsoft,
        parse_add_text: settings.parse_add_text,
        markdown,
        choose_source: !settings.source_chosen,
    }
}

/// Pushes the current state to the pages and the tray menu.
pub fn broadcast(app: &AppHandle) {
    let ui = ui_state(app);
    if let Some(tray) = app.state::<AppState>().tray.get() {
        tray.refresh(app, &ui);
    }
    if let Err(error) = app.emit(UI_STATE_EVENT, ui) {
        eprintln!("could not send the state to the pages: {error}");
    }
}

pub fn set_locked(app: &AppHandle, locked: bool) {
    update(app, |settings| settings.locked = locked);
    if let Some(window) = app.get_webview_window(WIDGET_LABEL) {
        if let Err(error) = window.set_resizable(!locked) {
            eprintln!("could not change whether the widget is resizable: {error}");
        }
    }
    broadcast(app);
}

pub fn toggle_locked(app: &AppHandle) {
    let locked = app.state::<AppState>().settings().locked;
    set_locked(app, !locked);
}

pub fn set_visible(app: &AppHandle, visible: bool) {
    app.state::<AppState>().revealed.store(true, Relaxed);
    update(app, |settings| settings.visible = visible);
    desktop_pin::set_visible(visible);
    broadcast(app);
}

pub fn toggle_visible(app: &AppHandle) {
    let visible = app.state::<AppState>().settings().visible;
    set_visible(app, !visible);
}

/// Remembers the view and, for a filter view, has the sync engine run the filter.
pub fn set_view(app: &AppHandle, view: View) {
    let filter_query = view.filter_query();
    update(app, |settings| settings.view = view);
    app.state::<SyncEngine>().set_filter_query(app, filter_query);
    broadcast(app);
}

pub fn set_group_collapsed(app: &AppHandle, group: String, collapsed: bool) {
    update(app, |settings| {
        settings.collapsed_groups.retain(|existing| *existing != group);
        if collapsed {
            settings.collapsed_groups.push(group);
        }
    });
    broadcast(app);
}

/// Sets how dense the widget's glass is, in percent. With `keep` false the
/// change shows but is not written to disk, for a slider that is still moving.
pub fn set_opacity(app: &AppHandle, opacity: u8, keep: bool) {
    let opacity = settings::clamp_opacity(opacity);
    change(app, keep, |settings| settings.opacity = opacity);
    let state = app.state::<AppState>();
    effects::set_tint(state.widget.load(Relaxed), state.backdrop(), state.glass_tint());
    broadcast(app);
}

/// What the pages apply for the skin in use.
pub fn skin_look(app: &AppHandle) -> SkinLook {
    let state = app.state::<AppState>();
    let active = held(&state.skin);
    active.skin.look(&active.id)
}

/// Every skin on offer, the installed ones read from the skins folder.
pub fn list_skins(app: &AppHandle) -> Vec<SkinSummary> {
    skins::list(app.state::<AppState>().skins_dir())
}

/// Switches to a skin: it is loaded and checked first, and if it cannot be
/// used, the error says why and the look in use stays.
pub fn set_skin(app: &AppHandle, id: &str) -> Result<SkinLook, String> {
    let skin = skins::load(app.state::<AppState>().skins_dir(), id)?;
    Ok(use_skin(app, id.to_string(), skin))
}

/// Puts a checked skin in use: saved in the settings, the glass re-tinted,
/// and every page told.
fn use_skin(app: &AppHandle, id: String, skin: Skin) -> SkinLook {
    let state = app.state::<AppState>();
    let look = skin.look(&id);
    effects::set_popup_colour(skin.tint);
    *held(&state.skin) = ActiveSkin { id: id.clone(), skin };
    update(app, |settings| settings.skin = id);
    effects::set_tint(state.widget.load(Relaxed), state.backdrop(), state.glass_tint());
    retint_popups(app);
    if let Err(error) = app.emit(SKIN_CHANGED_EVENT, look.clone()) {
        eprintln!("could not send the skin to the pages: {error}");
    }
    broadcast(app);
    look
}

/// The quick-add popup and the settings window take the skin's glass colour too.
fn retint_popups(app: &AppHandle) {
    for label in [quick_add::LABEL, settings_window::LABEL] {
        if let Some(hwnd) = app.get_webview_window(label).and_then(|window| window.hwnd().ok()) {
            effects::set_tint(hwnd.0 as isize, Backdrop::from_env(), effects::popup_tint());
        }
    }
}

/// Installs a skin file into the skins folder. When it replaces the skin in
/// use, the new version is put in use at once.
pub fn install_skin(app: &AppHandle, path: &str) -> Result<skins::Installed, String> {
    let state = app.state::<AppState>();
    let installed = skins::install(state.skins_dir(), Path::new(path))?;
    let active = held(&state.skin).id.clone();
    if active == installed.skin.id {
        if let Ok(skin) = skins::load(state.skins_dir(), &active) {
            use_skin(app, active, skin);
        }
    }
    Ok(installed)
}

/// What a restored backup asks of the running app.
pub struct Restore {
    /// The settings as they should be afterwards; `source` and `visible` are never applied.
    pub settings: Settings,
    /// Skin files, already checked once, to install first.
    pub skins: Vec<Vec<u8>>,
    /// Keep the Notion mapping of `settings` as it is (Notion is not connected,
    /// so nothing can check it; the engine puts it in use otherwise).
    pub keep_notion_mapping: bool,
}

/// Applies a backup: installs its skins, writes its settings and puts each
/// one to work live through the same setters the settings screen uses. What
/// could not be applied (a hotkey Windows refuses, a skin that is not there)
/// is listed in the result, and the rest goes on. Runs on the main thread.
pub fn restore_backup(app: &AppHandle, restore: Restore) -> Vec<String> {
    let mut notes = Vec::new();
    let state = app.state::<AppState>();
    let new = &restore.settings;
    for bytes in &restore.skins {
        match skins::install_bytes(state.skins_dir(), bytes) {
            Ok(installed) => {
                // A skin in use that was replaced shows its new version at once.
                let active = held(&state.skin).id.clone();
                if active == installed.skin.id {
                    if let Ok(skin) = skins::load(state.skins_dir(), &active) {
                        use_skin(app, active, skin);
                    }
                }
            }
            Err(error) => notes.push(format!("A skin could not be installed: {error}")),
        }
    }
    let old = state.settings();
    let moved = old.geometry != new.geometry || old.placements != new.placements;
    if moved {
        update(app, |settings| {
            settings.geometry = new.geometry.clone();
            settings.placements = new.placements.clone();
        });
    }
    if old.opacity != new.opacity {
        set_opacity(app, new.opacity, true);
    }
    if old.text_size != new.text_size {
        set_text_size(app, new.text_size);
    }
    if old.compact != new.compact {
        set_compact(app, new.compact);
    }
    if old.locked != new.locked {
        set_locked(app, new.locked);
    }
    if old.reminders != new.reminders {
        set_reminders(app, new.reminders);
    }
    if old.reminder_lead != new.reminder_lead {
        set_reminder_lead(app, new.reminder_lead);
    }
    if old.morning_summary != new.morning_summary || old.morning_summary_minutes != new.morning_summary_minutes {
        set_morning_summary(app, new.morning_summary, new.morning_summary_minutes);
    }
    if old.skin != new.skin {
        if let Err(error) = set_skin(app, &new.skin) {
            notes.push(format!("The skin was not switched: {error}"));
        }
    }
    if old.view != new.view {
        set_view(app, new.view.clone());
    }
    for (action, was, wanted, name) in [
        (Action::QuickAdd, &old.hotkey, &new.hotkey, "The quick add hotkey"),
        (Action::Peek, &old.peek_hotkey, &new.peek_hotkey, "The peek hotkey"),
    ] {
        if was != wanted {
            if let Err(error) = set_hotkey(app, action, wanted) {
                notes.push(format!("{name} was not changed: {error}"));
            }
        }
    }
    if old.google.calendars != new.google.calendars {
        set_google_calendars(app, new.google.calendars.clone());
    }
    if old.microsoft.calendars != new.microsoft.calendars {
        set_microsoft_calendars(app, new.microsoft.calendars.clone());
    }
    if restore.keep_notion_mapping && old.notion.mapping != new.notion.mapping {
        update(app, |settings| settings.notion.mapping = new.notion.mapping.clone());
    }
    if old.markdown != new.markdown {
        if let Err(error) = set_markdown_options(app, new.markdown.clone()) {
            notes.push(format!("The Markdown notes options were not changed: {error}"));
        }
    }
    if old.parse_add_text != new.parse_add_text {
        update(app, |settings| settings.parse_add_text = new.parse_add_text);
    }
    if old.check_for_updates != new.check_for_updates {
        set_check_for_updates(app, new.check_for_updates);
    }
    if moved {
        // Lay the widget out again as for new monitors, so that the place
        // kept in the backup for the monitors there are now wins.
        *held(&state.layout) = None;
        lay_out(app);
    }
    broadcast(app);
    notes
}

/// Removes an installed skin. If it is the one in use, Default is put in use first.
pub fn remove_skin(app: &AppHandle, id: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    if id.starts_with("builtin:") {
        return Err("Built-in skins cannot be removed.".into());
    }
    if held(&state.skin).id == id {
        use_skin(app, skins::DEFAULT_ID.to_string(), skins::default_skin());
    }
    skins::remove(state.skins_dir(), id)
}

/// The user has read that the chosen skin could not be loaded.
pub fn dismiss_skin_notice(app: &AppHandle) {
    *held(&app.state::<AppState>().skin_notice) = None;
    broadcast(app);
}

/// Sets the widget's width in logical pixels, keeping the edge it is anchored
/// to where it is. `keep` as for `set_opacity`.
pub fn set_width(app: &AppHandle, width: f64, keep: bool) {
    if !width.is_finite() {
        return;
    }
    let Some(mut placement) = placement(app) else {
        return;
    };
    placement.width = width.clamp(geometry::MIN_WIDTH, geometry::MAX_WIDTH);
    // For these monitors too, or the next display change would put the old width back.
    keep_place(app, keep, placement);
    lay_out(app);
    broadcast(app);
}

/// Sets the size of everything the widget shows, in percent of the normal size.
pub fn set_text_size(app: &AppHandle, percent: u16) {
    let percent = settings::clamp_text_size(percent);
    update(app, |settings| settings.text_size = percent);
    apply_text_size(app);
    // The folded widget is as tall as its title, which has just changed size.
    lay_out(app);
    broadcast(app);
}

/// Scales what the widget's page draws by the text size in the settings. It
/// is the web view's own zoom, the same as Ctrl and plus in a browser, so
/// spacing and icons grow with the text.
pub fn apply_text_size(app: &AppHandle) {
    let percent = app.state::<AppState>().settings().text_size;
    if let Some(window) = app.get_webview_window(WIDGET_LABEL) {
        if let Err(error) = window.set_zoom(f64::from(percent) / 100.0) {
            eprintln!("could not change the widget's text size: {error}");
        }
    }
}

/// Folds the widget down to its title and a task count, or opens it again.
pub fn set_compact(app: &AppHandle, compact: bool) {
    update(app, |settings| settings.compact = compact);
    lay_out(app);
    broadcast(app);
}

/// Puts the widget where the settings say, at the size they say: its saved
/// placement, or only as tall as its title in compact mode. A peek opens a
/// folded widget out for as long as it lasts, since it is for looking at the list.
///
/// On monitors other than the ones it was last laid out on (at start, and
/// after a display or scale change), the placement kept for them comes first
/// (`follow_layout`). Sizes are logical, so a monitor with another scale gets
/// the same size to the eye, and the size limits, given in logical pixels
/// too, follow the window's scale by themselves.
pub fn lay_out(app: &AppHandle) {
    follow_layout(app);
    let state = app.state::<AppState>();
    let settings = state.settings();
    let widget = state.widget.load(Relaxed);
    let window = app.get_webview_window(WIDGET_LABEL);
    let limit = |result: tauri::Result<()>| {
        if let Err(error) = result {
            eprintln!("could not change the widget's size limits: {error}");
        }
    };

    // Whole logical pixels, so that this and the window layer round alike.
    let folded = folded(&settings)
        .then(|| (geometry::COMPACT_HEIGHT * f64::from(settings.text_size) / 100.0).round());
    // The window layer holds the window between its smallest and largest size
    // whoever resizes it, so a limit that is in the way moves before the
    // window does, and the other one after.
    match folded {
        Some(height) => {
            if let Some(window) = &window {
                limit(window.set_min_size(Some(LogicalSize::new(geometry::MIN_WIDTH, height))));
            }
            geometry::place(widget, settings.geometry.as_ref(), folded);
            // Folded, only the width can be dragged.
            if let Some(window) = &window {
                limit(window.set_max_size(Some(LogicalSize::new(geometry::UNLIMITED, height))));
            }
        }
        None => {
            if let Some(window) = &window {
                limit(window.set_max_size(None::<LogicalSize<f64>>));
            }
            geometry::place(widget, settings.geometry.as_ref(), None);
            if let Some(window) = &window {
                limit(window.set_min_size(Some(LogicalSize::new(geometry::MIN_WIDTH, geometry::MIN_HEIGHT))));
            }
        }
    }
}

/// The widget is only as tall as its title: compact mode, and no peek opening it out.
fn folded(settings: &Settings) -> bool {
    settings.compact && !desktop_pin::is_peeking()
}

/// When the monitors are not the ones the widget was last laid out on, the
/// placement kept for these becomes the current one. With none kept for them,
/// the current one stays, and `geometry::place` moves it onto a monitor that
/// is there when its own is gone. Each change is logged, with the number of
/// monitors and their scales only.
fn follow_layout(app: &AppHandle) {
    let monitors = geometry::monitors();
    if monitors.is_empty() {
        // Between two arrangements, or no display at all: nothing to go by.
        return;
    }
    let layout = geometry::layout_key(&monitors);
    let state = app.state::<AppState>();
    let previous = held(&state.layout).replace(layout.clone());
    if previous.as_deref() == Some(layout.as_str()) {
        return;
    }
    let when = if previous.is_some() { "changed" } else { "at start" };
    diagnostics::info("monitors", &format!("{when}: {}", monitors_note(&monitors)));
    if let Some(kept) = placement_to_follow(&state.settings(), &layout) {
        update(app, |settings| settings.geometry = Some(kept));
    }
}

/// The placement kept for `layout`, when it is not the current one already.
fn placement_to_follow(settings: &Settings, layout: &str) -> Option<SavedGeometry> {
    geometry::placement_for(&settings.placements, layout).filter(|kept| settings.geometry.as_ref() != Some(*kept)).cloned()
}

/// "2 monitors at 150%, 100%": how many monitors there are and their scales,
/// in the order of the layout key, for the log. No sizes, places or names.
fn monitors_note(monitors: &[Monitor]) -> String {
    let mut sorted: Vec<&Monitor> = monitors.iter().collect();
    sorted.sort_by_key(|monitor| (monitor.bounds.left, monitor.bounds.top));
    let scales: Vec<String> = sorted.iter().map(|monitor| format!("{}%", geometry::percent(monitor.scale))).collect();
    let noun = if monitors.len() == 1 { "monitor" } else { "monitors" };
    format!("{} {noun} at {}", monitors.len(), scales.join(", "))
}

/// Keeps a place the user gave the widget: as the current one, and as the one
/// for the monitors there are now. `keep` as for `set_opacity`.
fn keep_place(app: &AppHandle, keep: bool, place: SavedGeometry) {
    let monitors = geometry::monitors();
    let layout = (!monitors.is_empty()).then(|| geometry::layout_key(&monitors));
    change(app, keep, |settings| settings_with_place(settings, layout.as_deref(), place));
}

fn settings_with_place(settings: &mut Settings, layout: Option<&str>, place: SavedGeometry) {
    if let Some(layout) = layout {
        geometry::remember(&mut settings.placements, layout, place.clone());
    }
    settings.geometry = Some(place);
}

/// Where the widget is, in the form that is saved: the saved placement, or the
/// window's own if the user has never moved it.
fn placement(app: &AppHandle) -> Option<SavedGeometry> {
    let state = app.state::<AppState>();
    let settings = state.settings();
    if settings.geometry.is_some() {
        return settings.geometry;
    }
    let mut captured = geometry::capture(state.widget.load(Relaxed))?;
    if folded(&settings) {
        // Folded, the window is only as tall as its title, which is not the height to open to.
        captured.height = geometry::DEFAULT_HEIGHT;
    }
    Some(captured)
}

/// The widget's page says how many tasks are due; the tray tooltip repeats it.
pub fn set_due_counts(app: &AppHandle, counts: Option<DueCounts>) {
    let state = app.state::<AppState>();
    let changed = std::mem::replace(&mut *held(&state.counts), counts) != counts;
    if changed {
        if let Some(tray) = state.tray.get() {
            tray.refresh(app, &ui_state(app));
        }
    }
}

/// Switches reminders on or off.
pub fn set_reminders(app: &AppHandle, enabled: bool) {
    update(app, |settings| settings.reminders = enabled);
    configure_reminders(app);
    broadcast(app);
}

/// How long before a task's time its reminder comes, in minutes; a value not
/// on offer becomes the nearest one that is.
pub fn set_reminder_lead(app: &AppHandle, minutes: u16) {
    let minutes = settings::nearest_lead(minutes);
    update(app, |settings| settings.reminder_lead = minutes);
    configure_reminders(app);
    broadcast(app);
}

fn configure_reminders(app: &AppHandle) {
    let settings = app.state::<AppState>().settings();
    if let Some(reminders) = app.try_state::<Reminders>() {
        reminders.configure(settings.reminders, settings.reminder_lead);
    }
}

/// A reminder was clicked: the widget comes in front of the windows as the
/// peek hotkey brings it, and its page opens the task, when there is one.
pub fn show_task(app: &AppHandle, task_id: Option<String>) {
    if let Some(id) = task_id {
        if let Err(error) = app.emit_to(WIDGET_LABEL, REVEAL_TASK_EVENT, id) {
            eprintln!("could not tell the widget which task to open: {error}");
        }
    }
    if !desktop_pin::is_peeking() {
        start_peek(app);
    }
}

/// Switches the morning summary on or off and sets its time, in minutes
/// after midnight (one past the day's last minute is 08:00): kept, handed to
/// the summary's thread, and the pages told.
pub fn set_morning_summary(app: &AppHandle, enabled: bool, minutes: u16) {
    let minutes = settings::summary_minutes(minutes);
    update(app, |settings| {
        settings.morning_summary = enabled;
        settings.morning_summary_minutes = minutes;
    });
    if let Some(summary) = app.try_state::<Summary>() {
        summary.configure(enabled, minutes);
    }
    broadcast(app);
}

/// The morning summary was clicked: the widget shows the day as a timeline,
/// in front of the windows as the peek hotkey brings it.
pub fn show_day(app: &AppHandle) {
    if app.state::<AppState>().settings().view != View::Day {
        set_view(app, View::Day);
    }
    show_task(app, None);
}

/// The user has read that the settings file could not be used.
pub fn dismiss_settings_problem(app: &AppHandle) {
    *held(&app.state::<AppState>().settings_problem) = None;
    broadcast(app);
}

pub fn open_settings(app: &AppHandle) {
    // An ordinary window, which a peeking widget would lie over. The peek ends
    // first, and the settings window takes the keyboard from the window the
    // user was in; closing it gives the keyboard back there.
    desktop_pin::end_peek(true);
    settings_window::open(app, app.state::<AppState>().widget.load(Relaxed));
}

/// Opens quick add, over the window the user is working in. During a peek
/// that is the window they were in before it: the peek ends first, so that
/// the popup gives the keyboard back there when it closes, and not to the
/// widget, which is back behind the windows by then.
pub fn open_quick_add(app: &AppHandle) {
    desktop_pin::end_peek(true);
    quick_add::open(app);
}

/// The peek hotkey and the tray item: brings the widget in front of the
/// windows for a look, or sends it back if it is there already.
pub fn toggle_peek(app: &AppHandle) {
    if desktop_pin::is_peeking() {
        end_peek();
    } else {
        start_peek(app);
    }
}

fn start_peek(app: &AppHandle) {
    // An open popup gives the keyboard back to the window it came over, from
    // which the widget then takes it, so that it goes back there after the peek.
    quick_add::close(app);
    if desktop_pin::peek() {
        // The list is being looked at: worth asking every shown source and the calendars for what changed.
        app.state::<SyncEngine>().refresh();
        app.state::<CalendarEngine>().refresh();
        app.state::<OutlookEngine>().refresh();
    }
}

/// Esc in the widget, the peek hotkey again: the widget goes back above the
/// desktop and the keyboard to the window that had it.
pub fn end_peek() {
    desktop_pin::end_peek(true);
}

/// The account has been disconnected. The widget shows its connect screen, so
/// it must not stay folded away, and what it remembered about the account's
/// projects and filters goes.
pub fn after_disconnect(app: &AppHandle) {
    update(app, |settings| {
        settings.compact = false;
        if matches!(settings.view, View::Project { .. } | View::Filter { .. }) {
            settings.view = View::default();
        }
        settings.collapsed_groups.clear();
    });
    app.state::<SyncEngine>().set_filter_query(app, None);
    *held(&app.state::<AppState>().counts) = None;
    lay_out(app);
    broadcast(app);
}

/// Other sources are shown now, or new tasks go to another one. The settings
/// keep both (`shownSources` per `settings::shown_to_keep`); a project view
/// whose project no shown source has, or a filter view with no shown source
/// that runs filters, belongs to a source that left, so the widget goes back
/// to Today; the counts in the tray wait for the page to count the tasks.
/// One shown source switching to another is the switch there always was.
pub fn after_shown_change(app: &AppHandle) {
    let engine = app.state::<SyncEngine>();
    let (shown, default) = (engine.shown(), engine.default_kind());
    let filters = engine.filter_source().is_some();
    update(app, |settings| {
        settings.source = default;
        settings.shown_sources = settings::shown_to_keep(&settings.shown_sources, &shown);
        let gone = match &settings.view {
            View::Project { project_id } => !engine.knows_project(project_id),
            View::Filter { .. } => !filters,
            _ => false,
        };
        if gone {
            settings.view = View::default();
        }
    });
    let filter_query = app.state::<AppState>().settings().view.filter_query();
    engine.set_filter_query(app, filter_query);
    *held(&app.state::<AppState>().counts) = None;
    broadcast(app);
}

/// Puts Markdown options in use (checked first; the error is a sentence for
/// the user, and then nothing changed), keeps them in the settings and tells
/// the pages. With the notes shown, they are read again at once.
pub fn set_markdown_options(app: &AppHandle, options: MarkdownOptions) -> Result<(), String> {
    let engine = app.state::<SyncEngine>();
    let source = engine.markdown().ok_or("The Markdown notes cannot be set up in this build.")?;
    let options = source.set_options(options)?;
    update(app, |settings| settings.markdown = options);
    engine.refresh_lane(SourceKind::Markdown);
    broadcast(app);
    Ok(())
}

/// Switches quick add's reading of the add text on or off.
pub fn set_parse_add_text(app: &AppHandle, on: bool) {
    update(app, |settings| settings.parse_add_text = on);
    broadcast(app);
}

/// Switches the automatic update checks on or off: kept, and handed to the
/// updates' thread, which tells the pages (`update-state`).
pub fn set_check_for_updates(app: &AppHandle, on: bool) {
    update(app, |settings| settings.check_for_updates = on);
    if let Some(updates) = app.try_state::<Updates>() {
        updates.set_automatic(app, on);
    }
}

/// Opens the settings window scrolled to `section` ("updates"): the page
/// takes it when it mounts (`take_settings_focus`), and a page that is open
/// already is told with `settings-focus` to take it now.
pub fn open_settings_at(app: &AppHandle, section: &str) {
    *held(&app.state::<AppState>().settings_focus) = Some(section.to_string());
    if app.get_webview_window(settings_window::LABEL).is_some() {
        if let Err(error) = app.emit_to(settings_window::LABEL, SETTINGS_FOCUS_EVENT, section) {
            eprintln!("could not tell the settings page where to scroll: {error}");
        }
    }
    open_settings(app);
}

/// The section the settings page was asked to show, once: a second call says none.
pub fn take_settings_focus(app: &AppHandle) -> Option<String> {
    held(&app.state::<AppState>().settings_focus).take()
}

/// What has to be done before the program ends, on Quit, at the end of a
/// Windows session and before an update's setup takes over: tasks ticked in
/// the last few seconds, still waiting out their Undo window, join the queue
/// files first and then go out, every shown source at once; each shown
/// source's cache is written; and the reminders note until when they could
/// be shown, so that what comes due after this counts as missed. It blocks
/// until the ticked tasks are sent (or fail), so it must not run inside the
/// async runtime.
pub fn finish_work(app: &AppHandle) {
    if let Some(engine) = app.try_state::<SyncEngine>() {
        engine.finish_closes();
        engine.flush();
    }
    if let Some(reminders) = app.try_state::<Reminders>() {
        reminders.flush();
    }
}

/// Takes the tray icon out of the notification area, or puts it back. An
/// update's setup is started just before the program ends without running
/// its usual clean-up, which would leave a dead icon there until the pointer
/// passes over it; a setup that could not be started puts the icon back.
pub fn set_tray_icon_shown(app: &AppHandle, shown: bool) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Err(error) = tray.set_visible(shown) {
            eprintln!("could not {} the tray icon: {error}", if shown { "show" } else { "hide" });
        }
    }
}

/// The Notion mapping kept in the settings.
pub fn notion_mapping(app: &AppHandle) -> Option<NotionMapping> {
    app.state::<AppState>().settings().notion.mapping
}

/// Keeps a Notion mapping the engine has put in use, and tells the pages,
/// whose capabilities follow it.
pub fn set_notion_mapping(app: &AppHandle, mapping: NotionMapping) {
    update(app, |settings| settings.notion.mapping = Some(mapping));
    broadcast(app);
}

/// A Google sign-in went through, for Tasks, Calendar or both. Google Tasks
/// has the new sign-in by now (`SyncEngine::take_secret`); the pages are told.
pub fn after_google_sign_in(app: &AppHandle) {
    // The calendar reads its list and the chosen calendars in full, if Calendar was allowed.
    app.state::<CalendarEngine>().signed_in(app);
    source_connected(app);
    broadcast(app);
}

/// A source has just been given a secret (connected, signed in, or the
/// "On this PC" folder): where the tasks are kept counts as chosen from now
/// on, and the first start's chooser is not offered again. Saved only when
/// it changes. The caller tells the pages.
pub fn source_connected(app: &AppHandle) {
    if app.state::<AppState>().settings().source_chosen {
        return;
    }
    update(app, |settings| settings.source_chosen = true);
}

/// Google was signed out of (Settings → Google, or Disconnect on the Google
/// Tasks card, which mean the same): the sign-in is revoked and gone, and so
/// is the Google Tasks cache (`SyncEngine::disconnect_source`).
pub fn after_google_sign_out(app: &AppHandle) {
    // The calendar's events leave memory and its cache file goes; the pages
    // are told it is off. The chosen calendars stay in the settings.
    app.state::<CalendarEngine>().signed_out(app);
    broadcast(app);
}

/// Keeps the calendars chosen for the widget, has the calendar read them in
/// full, and tells the pages.
pub fn set_google_calendars(app: &AppHandle, ids: Vec<String>) {
    let ids = settings::calendar_ids(ids);
    update(app, |settings| settings.google.calendars = ids.clone());
    app.state::<CalendarEngine>().choose(app, ids);
    broadcast(app);
}

/// A Microsoft sign-in went through, for To Do, Outlook Calendar or both
/// (`granted`). Microsoft To Do has the new sign-in by now
/// (`SyncEngine::take_secret`); where the tasks are kept counts as chosen
/// when To Do was allowed, and the pages are told.
pub fn after_microsoft_sign_in(app: &AppHandle, granted: GrantedScopes) {
    // Outlook reads its calendar list and the chosen calendars in full, if Outlook Calendar was allowed.
    app.state::<OutlookEngine>().signed_in(app);
    if chooses_to_do(granted) {
        source_connected(app);
    }
    broadcast(app);
}

/// Whether a Microsoft sign-in counts as choosing where the tasks are kept:
/// only one that lets Microsoft To Do read them. One for Outlook Calendar
/// alone leaves the first start's chooser as it was.
fn chooses_to_do(granted: GrantedScopes) -> bool {
    granted.tasks
}

/// Microsoft was signed out of (Settings → Microsoft, or Disconnect on the
/// Microsoft To Do card, which mean the same): the sign-in entry is gone, and
/// so is the To Do cache (`SyncEngine::disconnect_source`). The app
/// registration stays, and so do the chosen Outlook calendars in the settings.
pub fn after_microsoft_sign_out(app: &AppHandle) {
    // Outlook's events leave memory and its cache file (calendar-outlook.json)
    // goes; the pages are told it is off. The chosen calendars stay in the settings.
    app.state::<OutlookEngine>().signed_out(app);
    broadcast(app);
}

/// Keeps the Outlook calendars chosen for the widget, has Outlook read them
/// in full, and tells the pages.
pub fn set_microsoft_calendars(app: &AppHandle, ids: Vec<String>) {
    let ids = settings::calendar_ids(ids);
    update(app, |settings| settings.microsoft.calendars = ids.clone());
    app.state::<OutlookEngine>().choose(app, ids);
    broadcast(app);
}

/// Registers the hotkeys kept in the settings. One that cannot be registered
/// leaves the app running, and the widget footer and the tray say why.
pub fn start_hotkey(app: &AppHandle) {
    let listener_app = app.clone();
    if let Err(error) = hotkey::install(move |event| handle_hotkey_event(&listener_app, event)) {
        eprintln!("hotkey: {error}");
    }
    let settings = app.state::<AppState>().settings();
    // Quick add first: a settings file changed by hand to give both the same
    // combination keeps the hotkey that came first.
    for (action, setting) in [(Action::QuickAdd, &settings.hotkey), (Action::Peek, &settings.peek_hotkey)] {
        if let Some(problem) = hotkey::apply(action, setting).problem {
            eprintln!("hotkey: {problem}");
        }
    }
}

/// Changes a hotkey, for the settings screen. The new combination is
/// registered first and stored only if Windows accepts it; if it does not, the
/// hotkey in use stays and the error says why, in words for the user. An empty
/// text switches the hotkey off.
pub fn set_hotkey(app: &AppHandle, action: Action, combination: &str) -> Result<(), String> {
    let status = hotkey::switch_to(action, combination)?;
    update(app, |settings| match action {
        Action::QuickAdd => settings.hotkey = status.combination.clone(),
        Action::Peek => settings.peek_hotkey = status.combination.clone(),
    });
    broadcast(app);
    Ok(())
}

fn handle_hotkey_event(app: &AppHandle, event: HotkeyEvent) {
    match event {
        HotkeyEvent::Pressed(Action::QuickAdd) => open_quick_add(app),
        HotkeyEvent::Pressed(Action::Peek) => toggle_peek(app),
        // A combination another program was holding has come free.
        HotkeyEvent::StatusChanged => broadcast(app),
    }
}

/// Shows the widget for the first time, once the page has something to paint.
pub fn reveal(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.revealed.swap(true, Relaxed) {
        return;
    }
    // Again now that the page is loaded, in case the web view dropped a zoom set before it was.
    apply_text_size(app);
    if state.settings().visible {
        desktop_pin::set_visible(true);
    }
    broadcast(app);
}

/// Safety net for `reveal`: if the page never reports ready, show the widget anyway.
pub fn reveal_after(app: &AppHandle, delay: Duration) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || reveal(&handle));
    });
}

pub fn quit(app: &AppHandle) {
    // Closing can take a moment while the last ticked tasks are sent to
    // Todoist; the widget should not sit on screen meanwhile.
    desktop_pin::set_visible(false);
    app.exit(0);
}

pub fn handle_pin_event(app: &AppHandle, event: PinEvent) {
    // Pinning can report before setup has registered the state.
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    match event {
        PinEvent::StatusChanged => {}
        PinEvent::PeekChanged => {
            // A folded widget opens out for the peek, and folds again after it.
            if state.settings().compact {
                lay_out(app);
            }
        }
        PinEvent::MovedByUser => {
            if let Some(mut placement) = geometry::capture(state.widget.load(Relaxed)) {
                let settings = state.settings();
                if folded(&settings) {
                    // Folded, the window is only as tall as its title. The
                    // height to open to again is the one from before.
                    placement.height = settings.geometry.map_or(geometry::DEFAULT_HEIGHT, |saved| saved.height);
                }
                keep_place(app, true, placement);
            }
        }
        PinEvent::DisplayChanged => {
            // Put the widget back where the user left it on these monitors: a
            // monitor may have appeared, disappeared, changed size or changed
            // scale (desktop_pin sends this for a new scale too).
            lay_out(app);
        }
    }
    broadcast(app);
}

/// Changes the settings and writes them to disk.
fn update(app: &AppHandle, alter: impl FnOnce(&mut Settings)) {
    change(app, true, alter);
}

/// Changes the settings and, with `keep`, writes them to disk. A slider on its
/// way somewhere changes them many times a second; only where it stops is kept.
fn change(app: &AppHandle, keep: bool, alter: impl FnOnce(&mut Settings)) {
    let state = app.state::<AppState>();
    let snapshot = {
        let mut settings = held(&state.settings);
        alter(&mut settings);
        settings.clone()
    };
    // Not over a file that could not be read and is still where it was.
    if !keep || !state.settings_writable {
        return;
    }
    if let Err(error) = settings::save(&state.settings_path, &snapshot) {
        eprintln!("settings: could not save {}: {error}", state.settings_path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::Rect;

    fn place(monitor: &str, width: f64) -> SavedGeometry {
        SavedGeometry {
            monitor: monitor.into(),
            anchor_right: true,
            anchor_bottom: false,
            dx: 24.0,
            dy: 24.0,
            width,
            height: 520.0,
            screen: None,
        }
    }

    fn monitor(left: i32, scale: f64, primary: bool) -> Monitor {
        let bounds = Rect { left, top: 0, right: left + 1920, bottom: 1080 };
        Monitor { name: format!(r"\\.\DISPLAY{left}"), bounds, work: bounds, scale, primary }
    }

    #[test]
    fn a_move_keeps_the_place_for_these_monitors_and_another_layout_brings_its_own_back() {
        let mut settings = Settings::default();
        // Moved on the desk, with two monitors.
        settings_with_place(&mut settings, Some("desk"), place(r"\\.\DISPLAY2", 360.0));
        assert_eq!(settings.geometry, Some(place(r"\\.\DISPLAY2", 360.0)));
        // Undocked: nothing kept for the laptop alone, so the current place stays
        // (and `geometry::place` moves it onto the laptop's screen).
        assert_eq!(placement_to_follow(&settings, "laptop"), None);
        // Moved there: kept for the laptop as well.
        settings_with_place(&mut settings, Some("laptop"), place(r"\\.\DISPLAY1", 300.0));
        assert_eq!(settings.placements.len(), 2);
        // Docked again: the desk's place comes back.
        assert_eq!(placement_to_follow(&settings, "desk"), Some(place(r"\\.\DISPLAY2", 360.0)));
        settings.geometry = placement_to_follow(&settings, "desk");
        // Nothing to follow when it is the current place already.
        assert_eq!(placement_to_follow(&settings, "desk"), None);
        assert_eq!(placement_to_follow(&settings, "laptop"), Some(place(r"\\.\DISPLAY1", 300.0)));
    }

    #[test]
    fn a_new_width_is_kept_for_the_monitors_it_was_set_on() {
        let mut settings = Settings::default();
        settings_with_place(&mut settings, Some("desk"), place("A", 360.0));
        settings_with_place(&mut settings, Some("desk"), place("A", 500.0));
        assert_eq!(settings.placements.len(), 1);
        // A display change on the same monitors keeps the new width.
        assert_eq!(placement_to_follow(&settings, "desk"), None);
        assert_eq!(settings.geometry.as_ref().map(|geometry| geometry.width), Some(500.0));
        // With no monitors to name, only the current place is kept.
        settings_with_place(&mut settings, None, place("A", 400.0));
        assert_eq!(settings.placements.len(), 1);
        assert_eq!(settings.geometry.as_ref().map(|geometry| geometry.width), Some(400.0));
    }

    #[test]
    fn only_a_microsoft_sign_in_that_allows_to_do_counts_as_choosing_where_the_tasks_are_kept() {
        assert!(chooses_to_do(GrantedScopes { tasks: true, calendar: false }));
        assert!(chooses_to_do(GrantedScopes { tasks: true, calendar: true }));
        // Outlook Calendar alone: the first start's chooser is still offered.
        assert!(!chooses_to_do(GrantedScopes { tasks: false, calendar: true }));
    }

    #[test]
    fn the_log_says_how_many_monitors_and_their_scales_and_nothing_else() {
        let one = monitors_note(&[monitor(0, 1.5, true)]);
        assert_eq!(one, "1 monitor at 150%");
        let two = monitors_note(&[monitor(1920, 1.0, false), monitor(0, 1.5, true), monitor(-1920, 1.25, false)]);
        assert_eq!(two, "3 monitors at 125%, 150%, 100%");
        assert!(!two.contains("DISPLAY") && !two.contains("1920"), "{two}");
    }
}