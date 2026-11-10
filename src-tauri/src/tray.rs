//! The notification-area icon and its menu.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::app::{self, DueCounts, UiState};
use crate::desktop_pin::PinMode;
use crate::hotkey::HotkeyState;
use crate::quick_add;
use crate::sync::SyncEngine;

const TRAY_ID: &str = "tickpane";

/// The menu items whose text or check mark follows the app state.
pub struct TrayHandles {
    menu: Menu<Wry>,
    toggle: MenuItem<Wry>,
    lock: CheckMenuItem<Wry>,
    add: MenuItem<Wry>,
    status: MenuItem<Wry>,
    /// Says why the hotkey does not work. In the menu only while it does not.
    hotkey_problem: MenuItem<Wry>,
    hotkey_problem_shown: AtomicBool,
}

pub fn build(app: &AppHandle, ui: &UiState) -> tauri::Result<TrayHandles> {
    let toggle = MenuItem::with_id(app, "toggle", toggle_label(ui), true, None::<&str>)?;
    let lock = CheckMenuItem::with_id(app, "lock", "Lock position", true, ui.locked, None::<&str>)?;
    let add = MenuItem::with_id(app, "add", add_label(ui), true, None::<&str>)?;
    let refresh = MenuItem::with_id(app, "refresh", "Refresh", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let status = MenuItem::with_id(app, "status", status_label(ui), false, None::<&str>)?;
    let hotkey_problem = MenuItem::with_id(app, "hotkey-problem", "", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Tickpane", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &toggle,
            &lock,
            &PredefinedMenuItem::separator(app)?,
            &add,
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
            // Works whether or not the hotkey does.
            "add" => quick_add::open(app),
            "refresh" => app.state::<SyncEngine>().refresh(),
            "settings" => app::open_settings(app),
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

    let handles =
        TrayHandles { menu, toggle, lock, add, status, hotkey_problem, hotkey_problem_shown: AtomicBool::new(false) };
    handles.show_hotkey_problem(ui);
    Ok(handles)
}

impl TrayHandles {
    pub fn refresh(&self, app: &AppHandle, ui: &UiState) {
        // A failed update only leaves a stale label; nothing to recover.
        let _ = self.toggle.set_text(toggle_label(ui));
        let _ = self.lock.set_checked(ui.locked);
        let _ = self.add.set_text(add_label(ui));
        let _ = self.status.set_text(status_label(ui));
        self.show_hotkey_problem(ui);
        if let Some(tray) = app.tray_by_id(TRAY_ID) {
            let _ = tray.set_tooltip(Some(tooltip(ui)));
        }
    }

    /// Puts the line about the hotkey under the status line, or takes it away.
    fn show_hotkey_problem(&self, ui: &UiState) {
        let problem = hotkey_problem_label(ui);
        if let Some(text) = &problem {
            let _ = self.hotkey_problem.set_text(text);
        }
        let wanted = problem.is_some();
        if self.hotkey_problem_shown.load(Relaxed) == wanted {
            return;
        }
        let changed = if wanted {
            let below_status = self.menu.items().ok().and_then(|items| items.iter().position(|item| item.id() == self.status.id()));
            below_status.is_some_and(|index| self.menu.insert(&self.hotkey_problem, index + 1).is_ok())
        } else {
            self.menu.remove(&self.hotkey_problem).is_ok()
        };
        if changed {
            self.hotkey_problem_shown.store(wanted, Relaxed);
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

fn add_label(ui: &UiState) -> String {
    match ui.hotkey.state {
        // After a tab the hotkey sits at the right edge, the way menus show shortcuts.
        HotkeyState::Active => format!("Add a task…\t{}", ui.hotkey.combination),
        _ => "Add a task…".to_string(),
    }
}

fn status_label(ui: &UiState) -> &'static str {
    match ui.pin.mode {
        PinMode::Desktop => "Pinned to desktop",
        PinMode::Fallback => "Fallback: behind windows only",
        PinMode::Disabled => "Pinning off (debug run)",
    }
}

/// One line on why the hotkey does not work; `None` while it does or is switched off.
fn hotkey_problem_label(ui: &UiState) -> Option<String> {
    let combination = &ui.hotkey.combination;
    match ui.hotkey.state {
        HotkeyState::Active | HotkeyState::Off => None,
        HotkeyState::Taken => Some(format!("Hotkey {combination} is in use by another program")),
        HotkeyState::Invalid => Some(format!("Hotkey “{combination}” in the settings cannot be used")),
        HotkeyState::Failed => Some(format!("Hotkey {combination} was not accepted by Windows")),
    }
}

/// What shows when the pointer rests on the tray icon: how much is due, such
/// as "Tickpane · 4 today, 1 overdue", and after it whatever is not as it
/// should be.
fn tooltip(ui: &UiState) -> String {
    let mut text = "Tickpane".to_string();
    if let Some(counts) = ui.counts {
        text.push_str(" · ");
        text.push_str(&due_summary(counts));
    }

    let mut notes = Vec::new();
    if ui.pin.mode == PinMode::Fallback {
        notes.push("fallback mode");
    }
    if ui.hotkey.problem.is_some() {
        notes.push("hotkey not working");
    }
    if ui.settings_problem.is_some() {
        notes.push("settings file not read");
    }
    if !notes.is_empty() {
        text.push_str(&format!(" ({})", notes.join(", ")));
    }
    text
}

fn due_summary(counts: DueCounts) -> String {
    match (counts.today, counts.overdue) {
        (0, 0) => "nothing due today".to_string(),
        (today, 0) => format!("{today} today"),
        (0, overdue) => format!("{overdue} overdue"),
        (today, overdue) => format!("{today} today, {overdue} overdue"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_pin::PinStatus;
    use crate::effects::Backdrop;
    use crate::hotkey::HotkeyStatus;
    use crate::settings::View;

    fn ui(state: HotkeyState, combination: &str, problem: Option<&str>) -> UiState {
        UiState {
            locked: true,
            visible: true,
            pin: PinStatus { mode: PinMode::Desktop, show_desktop: false },
            monitor: None,
            backdrop: Backdrop::Acrylic,
            view: View::Today,
            collapsed_groups: Vec::new(),
            first_weekday: 1,
            hotkey: HotkeyStatus { combination: combination.into(), state, problem: problem.map(str::to_string) },
            opacity: 60,
            text_size: 100,
            compact: false,
            width: 360.0,
            counts: None,
            settings_problem: None,
            token_entry: "Tickpane: Todoist API token",
            mock_api: false,
            version: "0.0.0",
        }
    }

    fn with_counts(today: u32, overdue: u32) -> UiState {
        UiState { counts: Some(DueCounts { today, overdue }), ..ui(HotkeyState::Active, "Ctrl+Alt+T", None) }
    }

    #[test]
    fn the_tooltip_says_how_much_is_due() {
        assert_eq!(tooltip(&with_counts(4, 1)), "Tickpane · 4 today, 1 overdue");
        assert_eq!(tooltip(&with_counts(4, 0)), "Tickpane · 4 today");
        assert_eq!(tooltip(&with_counts(0, 2)), "Tickpane · 2 overdue");
        assert_eq!(tooltip(&with_counts(0, 0)), "Tickpane · nothing due today");
        // Not connected, or nothing loaded yet: no claim about what is due.
        assert_eq!(tooltip(&ui(HotkeyState::Active, "Ctrl+Alt+T", None)), "Tickpane");
    }

    #[test]
    fn the_tooltip_keeps_its_notes_next_to_the_counts() {
        let mut state = with_counts(4, 1);
        state.pin = PinStatus { mode: PinMode::Fallback, show_desktop: false };
        state.hotkey = HotkeyStatus {
            combination: "Ctrl+Alt+T".into(),
            state: HotkeyState::Taken,
            problem: Some("Ctrl+Alt+T is in use by another program.".into()),
        };
        assert_eq!(tooltip(&state), "Tickpane · 4 today, 1 overdue (fallback mode, hotkey not working)");

        let unread = UiState { settings_problem: Some("The settings file could not be read.".into()), ..with_counts(0, 0) };
        assert_eq!(tooltip(&unread), "Tickpane · nothing due today (settings file not read)");
        // Windows cuts a tray tooltip off at 127 characters.
        assert!(tooltip(&state).chars().count() < 127);
    }

    #[test]
    fn a_working_hotkey_shows_next_to_the_menu_item_and_nowhere_else() {
        let working = ui(HotkeyState::Active, "Ctrl+Alt+T", None);
        assert_eq!(add_label(&working), "Add a task…\tCtrl+Alt+T");
        assert_eq!(hotkey_problem_label(&working), None);
        assert_eq!(tooltip(&working), "Tickpane");
    }

    #[test]
    fn a_hotkey_that_does_not_work_is_said_in_the_menu_and_the_tooltip() {
        let taken = ui(HotkeyState::Taken, "Ctrl+Alt+T", Some("Ctrl+Alt+T is in use by another program."));
        // The item still opens quick add; it just no longer promises a hotkey.
        assert_eq!(add_label(&taken), "Add a task…");
        assert_eq!(hotkey_problem_label(&taken).unwrap(), "Hotkey Ctrl+Alt+T is in use by another program");
        assert_eq!(tooltip(&taken), "Tickpane (hotkey not working)");

        let invalid = ui(HotkeyState::Invalid, "Ctrl+Nope", Some("The hotkey cannot be used."));
        assert_eq!(hotkey_problem_label(&invalid).unwrap(), "Hotkey “Ctrl+Nope” in the settings cannot be used");
    }

    #[test]
    fn a_hotkey_that_is_switched_off_is_not_a_problem() {
        let off = ui(HotkeyState::Off, "", None);
        assert_eq!(add_label(&off), "Add a task…");
        assert_eq!(hotkey_problem_label(&off), None);
        assert_eq!(tooltip(&off), "Tickpane");
    }
}
