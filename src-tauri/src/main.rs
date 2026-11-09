// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Tickpane only runs on Windows.");

mod app;
mod credentials;
mod desktop_pin;
mod effects;
mod geometry;
mod settings;
mod store;
mod sync;
mod todoist;
mod tray;
mod win;

use std::time::Duration;

use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::sync::SyncEngine;

/// How long to wait for the page before showing the widget regardless.
const REVEAL_TIMEOUT: Duration = Duration::from_secs(3);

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

#[tauri::command]
fn refresh(app: AppHandle) {
    app.state::<SyncEngine>().refresh();
}

#[tauri::command]
fn set_view(app: AppHandle, view: settings::View) {
    app::set_view(&app, view);
}

#[tauri::command]
fn set_group_collapsed(app: AppHandle, group: String, collapsed: bool) {
    app::set_group_collapsed(&app, group, collapsed);
}

fn main() {
    tauri::Builder::default()
        // Launching a second copy brings the existing widget back instead.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || app::set_visible(&handle, true));
        }))
        .invoke_handler(tauri::generate_handler![
            get_ui_state,
            set_locked,
            widget_ready,
            get_data,
            connect_todoist,
            refresh,
            set_view,
            set_group_collapsed
        ])
        .setup(|app| setup(app.handle()))
        .on_window_event(|window, event| {
            // Alt+F4 on the widget must not close it; quitting is done from the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == app::WIDGET_LABEL {
                    api.prevent_close();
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
            RunEvent::Exit => {
                if let Some(engine) = app.try_state::<SyncEngine>() {
                    engine.flush();
                }
            }
            _ => {}
        });
}

fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let settings_path = app.path().app_config_dir()?.join("settings.json");
    let settings = settings::load(&settings_path);
    let locked = settings.locked;
    let saved_geometry = settings.geometry.clone();

    // The task cache is machine-local data, so it goes under %LOCALAPPDATA%.
    let cache_path = app.path().app_local_data_dir()?.join("cache.json");
    app.manage(SyncEngine::new(cache_path, settings.view.filter_query())?);
    app.manage(app::AppState::new(settings, settings_path));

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

    let backdrop = effects::apply(hwnd, effects::Backdrop::from_env(), effects::DEFAULT_TINT);
    geometry::place(hwnd, saved_geometry.as_ref());
    app.state::<app::AppState>().attach_widget(hwnd, backdrop);

    // TICKPANE_PIN=off leaves the widget a normal window, for troubleshooting.
    let pin_enabled = std::env::var("TICKPANE_PIN").map(|value| value != "off").unwrap_or(true);
    let listener_app = app.clone();
    desktop_pin::install(hwnd, pin_enabled, move |event| app::handle_pin_event(&listener_app, event))?;

    let tray = tray::build(app, &app::ui_state(app))?;
    app.state::<app::AppState>().attach_tray(tray);

    sync::start(app);
    app::reveal_after(app, REVEAL_TIMEOUT);
    Ok(())
}
