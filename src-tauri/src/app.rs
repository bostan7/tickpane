//! App state and the actions the tray, the widget and Windows can trigger.
//! Everything here runs on the main (UI) thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::desktop_pin::{self, PinEvent, PinStatus};
use crate::effects::Backdrop;
use crate::geometry;
use crate::hotkey::{self, HotkeyEvent, HotkeyStatus};
use crate::quick_add;
use crate::settings::{self, Settings, View};
use crate::sync::SyncEngine;
use crate::tray::TrayHandles;
use crate::win::{self, RawHwnd};

pub const WIDGET_LABEL: &str = "widget";
const UI_STATE_EVENT: &str = "ui-state";

pub struct AppState {
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    widget: AtomicIsize,
    backdrop: OnceLock<Backdrop>,
    tray: OnceLock<TrayHandles>,
    /// The widget has been shown (or deliberately left hidden) after startup.
    revealed: AtomicBool,
}

impl AppState {
    pub fn new(settings: Settings, settings_path: PathBuf) -> Self {
        AppState {
            settings: Mutex::new(settings),
            settings_path,
            widget: AtomicIsize::new(0),
            backdrop: OnceLock::new(),
            tray: OnceLock::new(),
            revealed: AtomicBool::new(false),
        }
    }

    pub fn attach_widget(&self, hwnd: RawHwnd, backdrop: Backdrop) {
        self.widget.store(hwnd, Relaxed);
        let _ = self.backdrop.set(backdrop);
    }

    pub fn attach_tray(&self, tray: TrayHandles) {
        let _ = self.tray.set(tray);
    }

    pub fn settings(&self) -> Settings {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Settings> {
        // A panic while holding the lock leaves the settings themselves intact.
        self.settings.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// What the widget and the tray render. Mirrored by `UiState` in src/lib/backend.ts.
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
    pub version: &'static str,
}

#[derive(Clone, Serialize)]
pub struct MonitorSummary {
    pub name: String,
    pub scale: f64,
}

pub fn ui_state(app: &AppHandle) -> UiState {
    let state = app.state::<AppState>();
    let settings = state.settings();
    UiState {
        locked: settings.locked,
        visible: settings.visible,
        pin: desktop_pin::status(),
        monitor: geometry::monitor_of(state.widget.load(Relaxed))
            .map(|monitor| MonitorSummary { name: monitor.name, scale: monitor.scale }),
        backdrop: state.backdrop.get().copied().unwrap_or(Backdrop::None),
        view: settings.view,
        collapsed_groups: settings.collapsed_groups,
        first_weekday: win::first_weekday(),
        hotkey: hotkey::status(),
        version: env!("CARGO_PKG_VERSION"),
    }
}

/// Pushes the current state to the widget and the tray menu.
pub fn broadcast(app: &AppHandle) {
    let ui = ui_state(app);
    if let Some(tray) = app.state::<AppState>().tray.get() {
        tray.refresh(app, &ui);
    }
    if let Err(error) = app.emit(UI_STATE_EVENT, ui) {
        eprintln!("could not send the state to the widget: {error}");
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

/// Registers the hotkey kept in the settings. One that cannot be registered
/// leaves the app running, and the widget footer and the tray say why.
pub fn start_hotkey(app: &AppHandle) {
    let listener_app = app.clone();
    if let Err(error) = hotkey::install(move |event| handle_hotkey_event(&listener_app, event)) {
        eprintln!("hotkey: {error}");
    }
    let status = hotkey::apply(&app.state::<AppState>().settings().hotkey);
    if let Some(problem) = status.problem {
        eprintln!("hotkey: {problem}");
    }
}

/// Changes the hotkey, for the settings screen. The new combination is
/// registered first and stored only if Windows accepts it; if it does not, the
/// hotkey in use stays and the error says why, in words for the user. An empty
/// text switches the hotkey off.
pub fn set_hotkey(app: &AppHandle, combination: &str) -> Result<(), String> {
    let status = hotkey::switch_to(combination)?;
    update(app, |settings| settings.hotkey = status.combination.clone());
    broadcast(app);
    Ok(())
}

fn handle_hotkey_event(app: &AppHandle, event: HotkeyEvent) {
    match event {
        HotkeyEvent::Pressed => quick_add::open(app),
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
    let widget = state.widget.load(Relaxed);
    match event {
        PinEvent::StatusChanged => {}
        PinEvent::MovedByUser => {
            if let Some(placement) = geometry::capture(widget) {
                update(app, |settings| settings.geometry = Some(placement));
            }
        }
        PinEvent::DisplayChanged => {
            // Put the widget back where the user left it; a monitor may have
            // appeared, disappeared or changed size.
            geometry::place(widget, state.settings().geometry.as_ref());
        }
    }
    broadcast(app);
}

/// Changes the settings and writes them to disk.
fn update(app: &AppHandle, change: impl FnOnce(&mut Settings)) {
    let state = app.state::<AppState>();
    let snapshot = {
        let mut settings = state.lock();
        change(&mut settings);
        settings.clone()
    };
    if let Err(error) = settings::save(&state.settings_path, &snapshot) {
        eprintln!("settings: could not save {}: {error}", state.settings_path.display());
    }
}
