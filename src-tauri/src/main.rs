// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Tickpane only runs on Windows.");

mod app;
mod autostart;
mod credentials;
mod desktop_pin;
mod effects;
mod geometry;
mod hotkey;
mod links;
mod quick_add;
mod registry;
mod reminders;
mod settings;
mod settings_window;
mod skins;
mod store;
mod sync;
mod toasts;
mod todoist;
mod tray;
mod win;

use std::time::Duration;

use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::reminders::Reminders;
use crate::sync::SyncEngine;

/// How long to wait for the page before showing the widget regardless.
const REVEAL_TIMEOUT: Duration = Duration::from_secs(3);
/// `tickpane.exe --quit` closes the copy that is already running, the same as
/// Quit in the tray menu: tasks ticked a moment ago are sent first. The
/// installer uses it before it replaces or removes the program.
const QUIT_SWITCH: &str = "--quit";
/// `tickpane.exe --remove-token` removes the saved Todoist token from
/// Credential Manager, with the code Disconnect uses, and exits. For the
/// uninstaller, when the user asks for Tickpane's data to be removed too.
const REMOVE_TOKEN_SWITCH: &str = "--remove-token";

#[tauri::command]
fn get_ui_state(app: AppHandle) -> app::UiState {
    app::ui_state(&app)
}

#[tauri::command]
fn set_locked(app: AppHandle, locked: bool) {
    app::set_locked(&app, locked);
}

#[tauri::command]
fn widget_ready(app: AppHandle) {
    app::reveal(&app);
}

#[tauri::command]
fn get_data(app: AppHandle) -> sync::DataBundle {
    app.state::<SyncEngine>().bundle()
}

/// Checks the token with Todoist and saves it in Credential Manager if it is accepted.
#[tauri::command]
async fn connect_todoist(app: AppHandle, token: String) -> Result<(), String> {
    let engine = app.state::<SyncEngine>();
    engine.connect(&app, token).await
}

/// Forgets the Todoist account: the token leaves Credential Manager, the tasks
/// leave memory and the cache, and the widget goes back to its connect screen.
/// The error is a message for the user, and then nothing has changed. `Ok` may
/// carry a note about something that did not go cleanly.
#[tauri::command]
async fn disconnect(app: AppHandle) -> Result<Option<String>, String> {
    let note = app.state::<SyncEngine>().disconnect(&app).await?;
    app.state::<Reminders>().forget();
    // The settings and the widget window belong to the main thread.
    let handle = app.clone();
    app.run_on_main_thread(move || app::after_disconnect(&handle)).map_err(|error| error.to_string())?;
    Ok(note)
}

#[tauri::command]
fn refresh(app: AppHandle) {
    app.state::<SyncEngine>().refresh();
}

/// Hides the task as done; Todoist is told a few seconds later unless `undo_complete` comes first.
#[tauri::command]
fn complete_task(app: AppHandle, id: String) -> Result<(), String> {
    app.state::<SyncEngine>().complete(&app, id)
}

/// Brings back the ticked tasks Todoist has not been told about yet.
#[tauri::command]
fn undo_complete(app: AppHandle) {
    app.state::<SyncEngine>().undo_complete(&app);
}

/// Renames, reschedules, reprioritises or moves a task. The error is a message for the user.
#[tauri::command]
async fn update_task(app: AppHandle, edit: sync::TaskEdit) -> Result<(), String> {
    let engine = app.state::<SyncEngine>();
    engine.update(&app, edit).await
}

/// Changes several tasks in one go. Returns the ones that were not changed,
/// each with the reason; the error is for when nothing could be tried at all.
#[tauri::command]
async fn update_tasks(app: AppHandle, edits: Vec<sync::TaskEdit>) -> Result<Vec<sync::Unchanged>, String> {
    let engine = app.state::<SyncEngine>();
    engine.update_many(&app, edits).await
}

/// Adds a task from one line of text, which Todoist's Quick Add reads for the
/// date, project, priority and labels. Returns the task it made, when it says.
#[tauri::command]
async fn add_task(app: AppHandle, text: String) -> Result<Option<todoist::Task>, String> {
    let engine = app.state::<SyncEngine>();
    engine.add(&app, text).await
}

/// Esc in the quick-add popup, or the end of its "Added" line: hides it and
/// gives the keyboard back to the window that had it.
#[tauri::command]
fn quick_add_close(app: AppHandle) {
    quick_add::close(&app);
}

/// Brings the popup back, without the keyboard, to say that a task was not added.
#[tauri::command]
fn quick_add_reveal(app: AppHandle) {
    quick_add::reveal(&app);
}

/// The popup's page says how tall its content is, in logical pixels.
#[tauri::command]
fn quick_add_resize(height: f64) {
    quick_add::set_height(height);
}

/// Changes the hotkey for quick add or for peeking; an empty text switches it
/// off. The error is a message for the user, and then the hotkey in use stays.
#[tauri::command]
fn set_hotkey(app: AppHandle, action: hotkey::Action, combination: String) -> Result<(), String> {
    app::set_hotkey(&app, action, &combination)
}

/// A warning to show with a combination that works but may get in the way,
/// such as one that types a character on one of the user's keyboards.
#[tauri::command]
fn hotkey_caution(action: hotkey::Action, combination: String) -> Option<String> {
    hotkey::caution(action, &combination)
}

/// Esc in the widget during a peek: it goes back above the desktop, and the
/// keyboard to the window that had it.
#[tauri::command]
fn end_peek() {
    app::end_peek();
}

/// Opens a task in the Todoist desktop app if it is installed, otherwise in
/// the browser. Only a task the widget holds: its id goes into an address.
#[tauri::command]
async fn open_task(app: AppHandle, id: String) -> Result<(), String> {
    if !app.state::<SyncEngine>().has_task(&id) {
        return Err("That task is no longer in Todoist.".to_string());
    }
    links::open_preferring_app(todoist::APP_SCHEME, move |app_installed| todoist::task_link(&id, app_installed)).await
}

/// Opens a web address from a task's description in the default browser.
/// Anything but http and https is refused.
#[tauri::command]
async fn open_link(url: String) -> Result<(), String> {
    let link = links::checked(&url, None)?;
    links::open(link).await
}

#[tauri::command]
fn set_view(app: AppHandle, view: settings::View) {
    app::set_view(&app, view);
}

#[tauri::command]
fn set_group_collapsed(app: AppHandle, group: String, collapsed: bool) {
    app::set_group_collapsed(&app, group, collapsed);
}

/// How dense the widget's glass is, in percent. `keep` is false while the
/// slider is still moving: the change shows at once and is saved where it ends.
#[tauri::command]
fn set_opacity(app: AppHandle, opacity: u8, keep: bool) {
    app::set_opacity(&app, opacity, keep);
}

/// The widget's width in logical pixels; `keep` as for `set_opacity`.
#[tauri::command]
fn set_width(app: AppHandle, width: f64, keep: bool) {
    app::set_width(&app, width, keep);
}

/// The size of what the widget shows, in percent of the normal size.
#[tauri::command]
fn set_text_size(app: AppHandle, percent: u16) {
    app::set_text_size(&app, percent);
}

/// Folds the widget down to its title and a task count, or opens it again.
#[tauri::command]
fn set_compact(app: AppHandle, compact: bool) {
    app::set_compact(&app, compact);
}

/// The widget's page says how many tasks are due, for the tray tooltip;
/// nothing while it has no tasks to count.
#[tauri::command]
fn set_due_counts(app: AppHandle, counts: Option<app::DueCounts>) {
    app::set_due_counts(&app, counts);
}

/// The widget's page hands over the tasks with a time of day, with when each
/// is due as the page reads its date, for the reminders to keep time by;
/// `synced_at` is when the tasks it read them from were synced. No `entries`:
/// the list is the one handed over last.
#[tauri::command]
fn set_reminder_schedule(app: AppHandle, entries: Option<Vec<reminders::Entry>>, synced_at: Option<u64>) {
    app.state::<Reminders>().set_schedule(entries, synced_at);
}

#[tauri::command]
fn set_reminders(app: AppHandle, enabled: bool) {
    app::set_reminders(&app, enabled);
}

/// How long before a task's time its reminder comes, in minutes. Any number
/// is taken, and becomes the nearest lead time on offer.
#[tauri::command]
fn set_reminder_lead(app: AppHandle, minutes: f64) {
    app::set_reminder_lead(&app, minutes.clamp(0.0, f64::from(u16::MAX)).round() as u16);
}

/// Shows a notification for a try, from the settings screen.
#[tauri::command]
fn test_reminder(app: AppHandle) {
    app.state::<Reminders>().test();
}

/// Asks Windows again whether it shows Tickpane's notifications; the answer
/// comes with the next state sent to the pages, if it changed.
#[tauri::command]
fn check_reminders(app: AppHandle) {
    app.state::<Reminders>().check();
}

/// What was completed lately, from Todoist's list and from this widget; the
/// page keeps what falls on its today.
#[tauri::command]
fn get_done_today(app: AppHandle) -> sync::DoneToday {
    app.state::<SyncEngine>().done_today()
}

/// Has Todoist's list of completed tasks read again, as the list is opened.
#[tauri::command]
fn refresh_done_today(app: AppHandle) {
    app.state::<SyncEngine>().refresh_done(&app);
}

/// Takes a completion back in Todoist. The error is a message for the user.
#[tauri::command]
async fn restore_task(app: AppHandle, key: String) -> Result<(), String> {
    let engine = app.state::<SyncEngine>();
    engine.restore(&app, key).await
}

/// Whether Windows starts Tickpane when the user signs in, read from the registry.
#[tauri::command]
fn get_autostart() -> autostart::Autostart {
    autostart::status()
}

/// Returns what is registered afterwards. The error is a message for the user.
#[tauri::command]
fn set_autostart(enabled: bool) -> Result<autostart::Autostart, String> {
    autostart::set(enabled)
}

/// Why the glass is a solid colour for now, when Windows is the reason.
#[tauri::command]
fn glass_note() -> Option<&'static str> {
    effects::transparency_note()
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    app::open_settings(&app);
}

/// The settings page has drawn its first frame.
#[tauri::command]
fn settings_ready(app: AppHandle) {
    settings_window::ready(&app);
}

#[tauri::command]
fn settings_close(app: AppHandle) {
    settings_window::close(&app);
}

/// The user has read that the settings file could not be used.
#[tauri::command]
fn dismiss_settings_problem(app: AppHandle) {
    app::dismiss_settings_problem(&app);
}

/// What the page applies for the skin in use: CSS variables, already checked.
#[tauri::command]
fn skin_look(app: AppHandle) -> skins::SkinLook {
    app::skin_look(&app)
}

/// The built-in skins, then the installed ones by name, broken files included
/// with their problem. Off the main thread: it reads the skins folder.
#[tauri::command]
async fn list_skins(app: AppHandle) -> Vec<skins::SkinSummary> {
    app::list_skins(&app)
}

/// Puts a skin in use. The error is a message for the user, and then the look in use stays.
#[tauri::command]
fn set_skin(app: AppHandle, id: String) -> Result<skins::SkinLook, String> {
    app::set_skin(&app, &id)
}

/// Checks a skin file and copies it into the skins folder. The error is a
/// message for the user, and then nothing has changed.
#[tauri::command]
fn install_skin(app: AppHandle, path: String) -> Result<skins::Installed, String> {
    app::install_skin(&app, &path)
}

/// Asks for a skin file with Windows' open-file dialog, over the settings window.
#[tauri::command]
async fn pick_skin_file(app: AppHandle) -> Result<Option<String>, String> {
    let owner = app
        .get_webview_window(settings_window::LABEL)
        .and_then(|window| window.hwnd().ok())
        .map_or(0, |hwnd| hwnd.0 as isize);
    skins::pick_file(owner).await
}

/// Removes an installed skin; Default is put in use first if it was the one in use.
#[tauri::command]
fn remove_skin(app: AppHandle, id: String) -> Result<(), String> {
    app::remove_skin(&app, &id)
}

/// Opens the skins folder in Explorer, making it first if there is none yet.
#[tauri::command]
async fn open_skins_folder(app: AppHandle) -> Result<(), String> {
    let folder = app.state::<app::AppState>().skins_dir().to_path_buf();
    std::fs::create_dir_all(&folder).map_err(|error| format!("The skins folder could not be made ({error})."))?;
    skins::open_folder(&folder).await
}

/// The user has read that the chosen skin could not be loaded.
#[tauri::command]
fn dismiss_skin_notice(app: AppHandle) {
    app::dismiss_skin_notice(&app);
}

fn main() {
    // Before anything else starts, and without passing it to a copy that is
    // running: the uninstaller has closed that copy by now.
    if std::env::args().any(|arg| arg == REMOVE_TOKEN_SWITCH) {
        std::process::exit(remove_token());
    }

    tauri::Builder::default()
        // Launching a second copy brings the existing widget back instead, or
        // closes it when asked to.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let handle = app.clone();
            let quit = args.iter().any(|arg| arg == QUIT_SWITCH);
            let _ = app.run_on_main_thread(move || if quit { app::quit(&handle) } else { app::set_visible(&handle, true) });
        }))
        .invoke_handler(tauri::generate_handler![
            get_ui_state,
            set_locked,
            widget_ready,
            get_data,
            connect_todoist,
            disconnect,
            refresh,
            complete_task,
            undo_complete,
            update_task,
            update_tasks,
            add_task,
            quick_add_close,
            quick_add_reveal,
            quick_add_resize,
            set_hotkey,
            hotkey_caution,
            end_peek,
            open_task,
            open_link,
            set_view,
            set_group_collapsed,
            set_opacity,
            set_width,
            set_text_size,
            set_compact,
            set_due_counts,
            set_reminder_schedule,
            set_reminders,
            set_reminder_lead,
            test_reminder,
            check_reminders,
            get_done_today,
            refresh_done_today,
            restore_task,
            get_autostart,
            set_autostart,
            glass_note,
            open_settings,
            settings_ready,
            settings_close,
            dismiss_settings_problem,
            skin_look,
            list_skins,
            set_skin,
            install_skin,
            pick_skin_file,
            remove_skin,
            open_skins_folder,
            dismiss_skin_notice
        ])
        .setup(|app| setup(app.handle()))
        .on_window_event(|window, event| {
            // Alt+F4 must not close the widget or the popup; quitting is done
            // from the tray. The popup it hides, the way a click elsewhere
            // does. The settings window is an ordinary one and simply closes.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == app::WIDGET_LABEL {
                    api.prevent_close();
                } else if window.label() == quick_add::LABEL {
                    api.prevent_close();
                    quick_add::close(window.app_handle());
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("failed to start Tickpane")
        .run(|app, event| match event {
            // Stay alive in the tray when no window is open. `code` is only set
            // for an explicit exit, which is allowed through.
            RunEvent::ExitRequested { api, code, .. } => {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
            // Reached on Quit and `--quit`, and also when Windows shuts down
            // or the user signs out: the window layer turns the end-of-session
            // message (WM_ENDSESSION) into this event, and Windows waits for
            // it to return before it ends the program.
            RunEvent::Exit => {
                if let Some(engine) = app.try_state::<SyncEngine>() {
                    // Tasks ticked in the last few seconds are still waiting out their Undo window.
                    engine.finish_closes();
                    engine.flush();
                }
                // Until when reminders could be shown: what comes due after this was missed.
                if let Some(reminders) = app.try_state::<Reminders>() {
                    reminders.flush();
                }
                // At the end of a Windows session this event comes from inside
                // the message that announces it, and the event loop is left
                // unable to go on: its next event would stop the program with
                // a panic, which Windows would record as a crash at every
                // shutdown. So the program leaves here, which on an ordinary
                // quit is what would happen next anyway.
                app.cleanup_before_exit();
                std::process::exit(0);
            }
            _ => {}
        });
}

/// For `--remove-token`. The exit code tells the uninstaller how it went: 0
/// when no token is saved any more, 1 when Credential Manager refused.
fn remove_token() -> i32 {
    match credentials::delete() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    // Getting this far means no other copy is running, so there is nothing to close.
    if std::env::args().any(|arg| arg == QUIT_SWITCH) {
        std::process::exit(0);
    }

    // The task cache is machine-local data, so it goes under %LOCALAPPDATA%.
    let (mut config_dir, mut cache_dir) = (app.path().app_config_dir()?, app.path().app_local_data_dir()?);
    if todoist::uses_mock_api() {
        // A test run against a mock API keeps to a folder of its own, like its
        // token: it must not move the real widget or put mock tasks in its cache.
        config_dir.push("mock");
        cache_dir.push("mock");
    }

    let settings_path = config_dir.join("settings.json");
    let mut loaded = settings::load(&settings_path);
    if let Some(problem) = &loaded.problem {
        eprintln!("settings: {problem}");
    }
    // Installed skins sit beside the settings, so a mock run has its own.
    let skins_dir = config_dir.join("skins");
    let skin = skins::start(&skins_dir, &loaded.settings.skin);
    if let Some(notice) = &skin.notice {
        eprintln!("skins: {notice}");
    }
    if skin.reset {
        // Default from now on, until the user chooses again. A file that only
        // could not be read this time keeps the choice for the next start.
        loaded.settings.skin = skin.id.clone();
        if loaded.writable {
            if let Err(error) = settings::save(&settings_path, &loaded.settings) {
                eprintln!("settings: could not save {}: {error}", settings_path.display());
            }
        }
    }
    let glass_tint = effects::tint_with(skin.skin.tint, skins::effective_glass(loaded.settings.opacity, skin.skin.glass));
    let locked = loaded.settings.locked;
    let (reminders_on, reminder_lead) = (loaded.settings.reminders, loaded.settings.reminder_lead);

    let cache_path = cache_dir.join("cache.json");
    app.manage(SyncEngine::new(cache_path, loaded.settings.view.filter_query())?);
    app.manage(app::AppState::new(loaded, settings_path, skins_dir, skin));
    // Windows shows notifications under the app ID of the Start menu shortcut
    // that setup makes, which is the identifier (Tauri's template sets it).
    let app_id = app.config().identifier.clone();
    app.manage(Reminders::start(app, cache_dir.join("reminders.json"), app_id, reminders_on, reminder_lead));

    // Created hidden; `desktop_pin` shows it once it is styled, placed and painted.
    let window = WebviewWindowBuilder::new(app, app::WIDGET_LABEL, WebviewUrl::App("index.html".into()))
        .title("Tickpane")
        .inner_size(geometry::DEFAULT_WIDTH, geometry::DEFAULT_HEIGHT)
        .min_inner_size(geometry::MIN_WIDTH, geometry::MIN_HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(!locked)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        .build()?;
    let hwnd = window.hwnd()?.0 as isize;

    let backdrop = effects::apply(hwnd, effects::Backdrop::from_env(), glass_tint);
    app.state::<app::AppState>().attach_widget(hwnd, backdrop);
    app::apply_text_size(app);
    app::lay_out(app);

    // TICKPANE_PIN=off leaves the widget a normal window, for troubleshooting.
    let pin_enabled = std::env::var("TICKPANE_PIN").map(|value| value != "off").unwrap_or(true);
    let listener_app = app.clone();
    desktop_pin::install(hwnd, pin_enabled, move |event| app::handle_pin_event(&listener_app, event))?;

    // The popup exists, hidden, before the hotkey that opens it is registered,
    // and the hotkey's fate is known before the tray menu describes it.
    quick_add::create(app)?;
    app::start_hotkey(app);

    let tray = tray::build(app, &app::ui_state(app))?;
    app.state::<app::AppState>().attach_tray(tray);

    // A startup entry left pointing at a copy of the program that is gone.
    autostart::repair();

    sync::start(app);
    app::reveal_after(app, REVEAL_TIMEOUT);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installer_asks_for_what_this_program_does() {
        // The installer's hooks run this program by name with these switches.
        let hooks = include_str!("../installer/hooks.nsh");
        assert!(hooks.contains(&format!(r#"!define /ifndef TICKPANE_EXE "{}.exe""#, env!("CARGO_PKG_NAME"))));
        assert!(hooks.contains(&format!(r#"" {QUIT_SWITCH}'"#)));
        assert!(hooks.contains(&format!(r#"" {REMOVE_TOKEN_SWITCH}'"#)));
    }
}
