//! The notification-area icon and its menu.
//!
//! muda numbers the menu items in the order they are made here, from 1000,
//! which the test tools use to run an item without the mouse. New items are
//! made after the old ones, so the old numbers stay as they were.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::app::{self, DueCounts, UiState};
use crate::desktop_pin::PinMode;
use crate::hotkey::{HotkeyState, HotkeyStatus};
use crate::sync::SyncEngine;

const TRAY_ID: &str = "tickpane";

/// The menu items whose text or check mark follows the app state.
pub struct TrayHandles {
    menu: Menu<Wry>,
    toggle: MenuItem<Wry>,
    lock: CheckMenuItem<Wry>,
    add: MenuItem<Wry>,
    peek: MenuItem<Wry>,
    status: MenuItem<Wry>,
    /// Say why a hotkey does not work. Each is in the menu only while it does not.
    hotkey_problem: ProblemLine,
    peek_problem: ProblemLine,
}

/// A line under the status line that comes and goes.
struct ProblemLine {
    item: MenuItem<Wry>,
    shown: AtomicBool,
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
    // Made after the others, so that theirs keep the numbers they had (see the top of this file).
    let peek = MenuItem::with_id(app, "peek", peek_label(ui), true, None::<&str>)?;
    let peek_problem = MenuItem::with_id(app, "peek-problem", "", false, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &toggle,
            &lock,
            &PredefinedMenuItem::separator(app)?,
            &add,
            &peek,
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
            // These two work whether or not their hotkeys do.
            "add" => app::open_quick_add(app),
            "peek" => app::toggle_peek(app),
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

    let handles = TrayHandles {
        menu,
        toggle,
        lock,
        add,
        peek,
        status,
        hotkey_problem: ProblemLine { item: hotkey_problem, shown: AtomicBool::new(false) },
        peek_problem: ProblemLine { item: peek_problem, shown: AtomicBool::new(false) },
    };
    handles.show_problems(ui);
    Ok(handles)
}

impl TrayHandles {
    pub fn refresh(&self, app: &AppHandle, ui: &UiState) {
        // A failed update only leaves a stale label; nothing to recover.
        let _ = self.toggle.set_text(toggle_label(ui));
        let _ = self.lock.set_checked(ui.locked);
        let _ = self.add.set_text(add_label(ui));
        let _ = self.peek.set_text(peek_label(ui));
        let _ = self.status.set_text(status_label(ui));
        self.show_problems(ui);
        if let Some(tray) = app.tray_by_id(TRAY_ID) {
            let _ = tray.set_tooltip(Some(tooltip(ui)));
        }
    }

    /// The lines about hotkeys that do not work, under the status line in this order.
    fn show_problems(&self, ui: &UiState) {
        self.show_problem(&self.hotkey_problem, problem_label("Quick add hotkey", &ui.hotkey), &self.status);
        let above = if self.hotkey_problem.shown.load(Relaxed) { &self.hotkey_problem.item } else { &self.status };
        self.show_problem(&self.peek_problem, problem_label("Peek hotkey", &ui.peek_hotkey), above);
    }

    /// Puts a problem line under `above`, or takes it away.
    fn show_problem(&self, line: &ProblemLine, problem: Option<String>, above: &MenuItem<Wry>) {
        if let Some(text) = &problem {
            let _ = line.item.set_text(text);
        }
        let wanted = problem.is_some();
        if line.shown.load(Relaxed) == wanted {
            return;
        }
        let changed = if wanted {
            let below = self.menu.items().ok().and_then(|items| items.iter().position(|item| item.id() == above.id()));
            below.is_some_and(|index| self.menu.insert(&line.item, index + 1).is_ok())
        } else {
            self.menu.remove(&line.item).is_ok()
        };
        if changed {
            line.shown.store(wanted, Relaxed);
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
    with_shortcut("Add a task…", &ui.hotkey)
}

/// The item that brings the widget in front of the windows, or sends it back.
fn peek_label(ui: &UiState) -> String {
    with_shortcut("Show in front", &ui.peek_hotkey)
}

fn with_shortcut(label: &str, hotkey: &HotkeyStatus) -> String {
    match hotkey.state {
        // After a tab the hotkey sits at the right edge, the way menus show shortcuts.
        HotkeyState::Active => format!("{label}\t{}", hotkey.combination),
        _ => label.to_string(),
    }
}

fn status_label(ui: &UiState) -> &'static str {
    match ui.pin.mode {
        PinMode::Desktop => "Pinned to desktop",
        PinMode::Fallback => "Fallback: behind windows only",
        PinMode::Disabled => "Pinning off (debug run)",
    }
}

/// One line on why a hotkey does not work, beginning with what it is called;
/// `None` while it works or is switched off.
fn problem_label(name: &str, hotkey: &HotkeyStatus) -> Option<String> {
    let combination = &hotkey.combination;
    match hotkey.state {
        HotkeyState::Active | HotkeyState::Off => None,
        HotkeyState::Taken => Some(format!("{name} {combination} is in use by another program")),
        HotkeyState::Invalid => Some(format!("{name} “{combination}” in the settings cannot be used")),
        HotkeyState::Failed => Some(format!("{name} {combination} was not accepted by Windows")),
    }
}

/// What shows when the pointer rests on the tray icon: how much is due and
/// how much is done, such as "Tickpane · 4 today, 1 overdue · 3 done", and
/// after it whatever is not as it should be.
fn tooltip(ui: &UiState) -> String {
    // "Tickpane test main" for a test copy, beside which the user's may run.
    let mut text = crate::identity::display().to_string();
    if let Some(counts) = ui.counts {
        text.push_str(" · ");
        text.push_str(&due_summary(counts));
    }

    let mut notes = Vec::new();
    if ui.pin.mode == PinMode::Fallback {
        notes.push("fallback mode");
    }
    match (ui.hotkey.problem.is_some(), ui.peek_hotkey.problem.is_some()) {
        (true, true) => notes.push("hotkeys not working"),
        (true, false) | (false, true) => notes.push("hotkey not working"),
        (false, false) => {}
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
    let due = match (counts.today, counts.overdue) {
        (0, 0) => "nothing due today".to_string(),
        (today, 0) => format!("{today} today"),
        (0, overdue) => format!("{overdue} overdue"),
        (today, overdue) => format!("{today} today, {overdue} overdue"),
    };
    let done = match counts.done {
        0 => due,
        done => format!("{due} · {done} done"),
    };
    match counts.pending {
        0 => done,
        pending => format!("{done} · {pending} waiting to send"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_pin::PinStatus;
    use crate::effects::Backdrop;
    use crate::hotkey::HotkeyStatus;
    use crate::settings::View;
    use crate::source::{SourceInfo, SourceKind};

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
            peek_hotkey: HotkeyStatus { combination: "Ctrl+Alt+W".into(), state: HotkeyState::Active, problem: None },
            peeking: false,
            opacity: 60,
            glass_opacity: 60,
            skin_notice: None,
            text_size: 100,
            compact: false,
            width: 360.0,
            reminders: true,
            reminder_lead: 0,
            reminder_note: None,
            morning_summary: true,
            morning_summary_minutes: 480,
            counts: None,
            settings_problem: None,
            token_entry: "Tickpane: Todoist API token",
            mock_api: false,
            version: "0.0.0",
            source: todoist(),
            sources: vec![todoist()],
            shown: vec![SourceKind::Todoist],
            google: crate::google::GoogleStatus {
                client_saved: false,
                client_id_hint: None,
                signed_in: false,
                tasks_allowed: false,
                calendar_allowed: false,
                calendar_write_allowed: false,
                calendar_write_granted: false,
                signing_in: false,
                problem: None,
                client_entry: "Tickpane: Google OAuth client",
                token_entry: "Tickpane: Google refresh token",
                calendars: Vec::new(),
            },
            microsoft: crate::microsoft::MicrosoftStatus {
                client_saved: false,
                client_id_hint: None,
                tenant: "common".into(),
                signed_in: false,
                tasks_allowed: false,
                calendar_allowed: false,
                account: None,
                signing_in: false,
                problem: None,
                client_entry: "Tickpane: Microsoft app registration",
                token_entry: "Tickpane: Microsoft refresh token",
                calendars: Vec::new(),
            },
            parse_add_text: true,
            markdown: crate::source::markdown::MarkdownUi {
                folder: None,
                test_root: None,
                options: crate::source::markdown::MarkdownOptions::default(),
                problems: Vec::new(),
                this_pc_folder: None,
            },
            choose_source: false,
        }
    }

    fn todoist() -> SourceInfo {
        SourceInfo {
            kind: SourceKind::Todoist,
            name: "Todoist",
            capabilities: crate::source::todoist::capabilities(),
            token_entry: "Tickpane: Todoist API token",
            connected: true,
            active: true,
            is_default: true,
            setup: None,
        }
    }

    fn with_counts(today: u32, overdue: u32) -> UiState {
        UiState { counts: Some(DueCounts { today, overdue, done: 0, pending: 0 }), ..ui(HotkeyState::Active, "Ctrl+Alt+T", None) }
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
    fn the_tooltip_says_how_much_is_done_once_something_is() {
        let done = |today, overdue, done| UiState { counts: Some(DueCounts { today, overdue, done, pending: 0 }), ..with_counts(0, 0) };
        assert_eq!(tooltip(&done(4, 1, 3)), "Tickpane · 4 today, 1 overdue · 3 done");
        assert_eq!(tooltip(&done(0, 0, 5)), "Tickpane · nothing due today · 5 done");
        assert_eq!(tooltip(&done(2, 0, 0)), "Tickpane · 2 today");
        // The page that sends no done count, as before, still works.
        let counts: DueCounts = serde_json::from_str(r#"{"today":1,"overdue":0}"#).unwrap();
        assert_eq!(counts.done, 0);
    }

    #[test]
    fn the_tooltip_says_how_many_changes_wait_to_be_sent_after_the_done_count() {
        let counts = |done, pending| UiState { counts: Some(DueCounts { today: 4, overdue: 1, done, pending }), ..with_counts(0, 0) };
        assert_eq!(tooltip(&counts(3, 2)), "Tickpane · 4 today, 1 overdue · 3 done · 2 waiting to send");
        assert_eq!(tooltip(&counts(0, 1)), "Tickpane · 4 today, 1 overdue · 1 waiting to send");
        assert_eq!(tooltip(&counts(3, 0)), "Tickpane · 4 today, 1 overdue · 3 done");
        // A page from before the queue sends no pending count.
        let older: DueCounts = serde_json::from_str(r#"{"today":1,"overdue":0,"done":2}"#).unwrap();
        assert_eq!(older.pending, 0);
        // With every note too, it stays inside what Windows shows of a tooltip.
        let mut busy = counts(12, 30);
        busy.pin = PinStatus { mode: PinMode::Fallback, show_desktop: false };
        busy.settings_problem = Some("The settings file could not be read.".into());
        assert!(tooltip(&busy).chars().count() < 127, "{}", tooltip(&busy));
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
        assert_eq!(peek_label(&working), "Show in front\tCtrl+Alt+W");
        assert_eq!(problem_label("Quick add hotkey", &working.hotkey), None);
        assert_eq!(problem_label("Peek hotkey", &working.peek_hotkey), None);
        assert_eq!(tooltip(&working), "Tickpane");
    }

    #[test]
    fn a_hotkey_that_does_not_work_is_said_in_the_menu_and_the_tooltip() {
        let taken = ui(HotkeyState::Taken, "Ctrl+Alt+T", Some("Ctrl+Alt+T is in use by another program."));
        // The item still opens quick add; it just no longer promises a hotkey.
        assert_eq!(add_label(&taken), "Add a task…");
        assert_eq!(
            problem_label("Quick add hotkey", &taken.hotkey).unwrap(),
            "Quick add hotkey Ctrl+Alt+T is in use by another program"
        );
        assert_eq!(tooltip(&taken), "Tickpane (hotkey not working)");

        let invalid = ui(HotkeyState::Invalid, "Ctrl+Nope", Some("The hotkey cannot be used."));
        assert_eq!(
            problem_label("Quick add hotkey", &invalid.hotkey).unwrap(),
            "Quick add hotkey “Ctrl+Nope” in the settings cannot be used"
        );
    }

    #[test]
    fn the_peek_hotkey_is_named_apart_from_the_quick_add_one() {
        let mut both = ui(HotkeyState::Taken, "Ctrl+Alt+T", Some("Ctrl+Alt+T is in use by another program."));
        both.peek_hotkey = HotkeyStatus {
            combination: "Ctrl+Alt+W".into(),
            state: HotkeyState::Taken,
            problem: Some("Ctrl+Alt+W is in use by another program.".into()),
        };
        // The item still brings the widget to the front; it no longer promises a hotkey.
        assert_eq!(peek_label(&both), "Show in front");
        assert_eq!(
            problem_label("Peek hotkey", &both.peek_hotkey).unwrap(),
            "Peek hotkey Ctrl+Alt+W is in use by another program"
        );
        assert_eq!(tooltip(&both), "Tickpane (hotkeys not working)");

        let only_peek = UiState { hotkey: ui(HotkeyState::Active, "Ctrl+Alt+T", None).hotkey, ..both };
        assert_eq!(tooltip(&only_peek), "Tickpane (hotkey not working)");
    }

    #[test]
    fn the_state_says_which_sources_are_shown_and_which_one_is_the_default() {
        let state = serde_json::to_value(ui(HotkeyState::Active, "Ctrl+Alt+T", None)).unwrap();
        assert_eq!(state["shown"], serde_json::json!(["todoist"]));
        assert_eq!((state["source"]["isDefault"].clone(), state["sources"][0]["isDefault"].clone()), (serde_json::json!(true), serde_json::json!(true)));
        assert_eq!(state["sources"][0]["active"], true);
        assert_eq!(state["tokenEntry"], "Tickpane: Todoist API token");
    }

    #[test]
    fn a_hotkey_that_is_switched_off_is_not_a_problem() {
        let mut off = ui(HotkeyState::Off, "", None);
        off.peek_hotkey = HotkeyStatus { combination: String::new(), state: HotkeyState::Off, problem: None };
        assert_eq!(add_label(&off), "Add a task…");
        assert_eq!(peek_label(&off), "Show in front");
        assert_eq!(problem_label("Quick add hotkey", &off.hotkey), None);
        assert_eq!(problem_label("Peek hotkey", &off.peek_hotkey), None);
        assert_eq!(tooltip(&off), "Tickpane");
    }
}
