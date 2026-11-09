//! The notification-area icon and its menu.

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::app::{self, UiState};
use crate::desktop_pin::PinMode;
use crate::sync::SyncEngine;

const TRAY_ID: &str = "tickpane";

/// The menu items whose text or check mark follows the app state.
pub struct TrayHandles {
    toggle: MenuItem<Wry>,
    lock: CheckMenuItem<Wry>,
    status: MenuItem<Wry>,
}

pub fn build(app: &AppHandle, ui: &UiState) -> tauri::Result<TrayHandles> {
    let toggle = MenuItem::with_id(app, "toggle", toggle_label(ui), true, None::<&str>)?;
    let lock = CheckMenuItem::with_id(app, "lock", "Lock position", true, ui.locked, None::<&str>)?;
    let refresh = MenuItem::with_id(app, "refresh", "Refresh", true, None::<&str>)?;
    // Settings arrives in a later milestone.
    let settings = MenuItem::with_id(app, "settings", "Settings…", false, None::<&str>)?;
    let status = MenuItem::with_id(app, "status", status_label(ui), false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Tickpane", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &toggle,
            &lock,
            &PredefinedMenuItem::separator(app)?,
            &refresh,
            &settings,
            &PredefinedMenuItem::separator(app)?,
            &status,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(tooltip(ui))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "toggle" => app::toggle_visible(app),
            "lock" => app::toggle_locked(app),
            "refresh" => app.state::<SyncEngine>().refresh(),
            "quit" => app::quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                app::toggle_visible(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;

    Ok(TrayHandles { toggle, lock, status })
}

impl TrayHandles {
    pub fn refresh(&self, app: &AppHandle, ui: &UiState) {
        // A failed update only leaves a stale label; nothing to recover.
        let _ = self.toggle.set_text(toggle_label(ui));
        let _ = self.lock.set_checked(ui.locked);
        let _ = self.status.set_text(status_label(ui));
        if let Some(tray) = app.tray_by_id(TRAY_ID) {
            let _ = tray.set_tooltip(Some(tooltip(ui)));
        }
    }
}

fn toggle_label(ui: &UiState) -> &'static str {
    if ui.visible {
        "Hide widget"
    } else {
        "Show widget"
    }
}

fn status_label(ui: &UiState) -> &'static str {
    match ui.pin.mode {
        PinMode::Desktop => "Pinned to desktop",
        PinMode::Fallback => "Fallback: behind windows only",
        PinMode::Disabled => "Pinning off (debug run)",
    }
}

fn tooltip(ui: &UiState) -> &'static str {
    match ui.pin.mode {
        PinMode::Fallback => "Tickpane (fallback mode)",
        _ => "Tickpane",
    }
}
