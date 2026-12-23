// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Tickpane only runs on Windows.");

mod app;
mod autostart;
mod backup;
mod calendar;
mod credentials;
mod desktop_pin;
mod diagnostics;
mod effects;
mod focus;
mod geometry;
mod google;
mod history;
mod hotkey;
mod identity;
mod links;
mod local_start;
mod loopback;
mod markdown;
mod microsoft;
mod notion;
mod quick_add;
mod registry;
mod reminders;
mod report;
mod settings;
mod settings_window;
mod skins;
mod source;
mod store;
mod summary;
mod sync;
mod toasts;
mod todoist;
mod tray;
mod updates;
mod win;

use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::calendar::CalendarEngine;
use crate::google::calendar::CalendarInfo;
use crate::google::oauth::{self, GoogleSignIn, Outcome, SignInState};
use crate::google::GoogleAuth;
use crate::microsoft::calendar::OutlookEngine;
use crate::microsoft::oauth::MicrosoftSignIn;
use crate::microsoft::MicrosoftAuth;
use crate::reminders::Reminders;
use crate::source::markdown::MarkdownOptions;
use crate::source::model::{DueInput, Project, Task};
use crate::source::notion::{NotionDatabase, NotionMapping, NotionSchema};
use crate::source::SourceKind;
use crate::sync::SyncEngine;

/// How long to wait for the page before showing the widget regardless.
const REVEAL_TIMEOUT: Duration = Duration::from_secs(3);
/// `tickpane.exe --quit` closes the copy that is already running, the same as
/// Quit in the tray menu: tasks ticked a moment ago are sent first. The
/// installer uses it before it replaces or removes the program.
const QUIT_SWITCH: &str = "--quit";
/// `tickpane.exe --remove-token` removes every source's saved token from
/// Credential Manager, with the code Disconnect uses, and exits. For the
/// uninstaller, when the user asks for Tickpane's data to be removed too.
const REMOVE_TOKEN_SWITCH: &str = "--remove-token";
/// Tells the pages how a Google sign-in ended (`GoogleSignIn`).
const GOOGLE_SIGN_IN_EVENT: &str = "google-sign-in";
/// Tells the pages how a Microsoft sign-in ended (`MicrosoftSignIn`).
const MICROSOFT_SIGN_IN_EVENT: &str = "microsoft-sign-in";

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

/// Every shown source's tasks, status and filter result, in `SourceKind::ALL` order.
#[tauri::command]
fn get_lanes(app: AppHandle) -> Vec<sync::DataBundle> {
    app.state::<SyncEngine>().lanes()
}

/// A source's projects (task lists) alone, for quick add's list chooser: a
/// small answer, where `get_lanes` carries every task. The default source's
/// when none is named.
#[tauri::command]
fn get_projects(app: AppHandle, source: Option<SourceKind>) -> Vec<Project> {
    app.state::<SyncEngine>().projects(source)
}

/// Makes `kind` the only source shown, and the one new tasks go to. Tasks
/// ticked in the last few seconds go to the sources that leave first, and a
/// project or filter view of theirs goes back to Today. Choosing the source
/// already shown alone changes nothing.
#[tauri::command]
async fn set_source(app: AppHandle, kind: SourceKind) -> Result<(), String> {
    let before = shown_now(&app);
    let result = app.state::<SyncEngine>().set_source(&app, kind).await;
    settle_shown(&app, before)?;
    result.map(|_| ())
}

/// Shows `kinds`' tasks together, new tasks going to `default_source`. With
/// two or more, each must be connected. The error is a sentence for the user;
/// whatever was changed before it (a source hidden) is kept all the same.
#[tauri::command]
async fn set_shown_sources(app: AppHandle, kinds: Vec<SourceKind>, default_source: SourceKind) -> Result<(), String> {
    let before = shown_now(&app);
    let result = app.state::<SyncEngine>().set_shown(&app, kinds, default_source).await;
    settle_shown(&app, before)?;
    result.map(|_| ())
}

/// The shown sources and the default one, to tell afterwards whether they changed.
fn shown_now(app: &AppHandle) -> (Vec<SourceKind>, SourceKind) {
    let engine = app.state::<SyncEngine>();
    (engine.shown(), engine.default_kind())
}

/// After the shown sources may have changed: when they did, the settings
/// keep what is shown now, and the pages and the tray are told
/// (`app::after_shown_change`), on the main thread, which they belong to.
fn settle_shown(app: &AppHandle, before: (Vec<SourceKind>, SourceKind)) -> Result<(), String> {
    if shown_now(app) == before {
        return Ok(());
    }
    let handle = app.clone();
    app.run_on_main_thread(move || app::after_shown_change(&handle)).map_err(|error| error.to_string())
}

/// Checks a source's token with the service and saves it in Credential
/// Manager if it is accepted; the source need not be the one in use.
#[tauri::command]
async fn connect_source(app: AppHandle, kind: SourceKind, token: String) -> Result<(), String> {
    connect(app, kind, token).await
}

/// Checks the token with Todoist and saves it in Credential Manager if it is accepted.
#[tauri::command]
async fn connect_todoist(app: AppHandle, token: String) -> Result<(), String> {
    connect(app, SourceKind::Todoist, token).await
}

async fn connect(app: AppHandle, kind: SourceKind, token: String) -> Result<(), String> {
    // Google Tasks' secret is the Google sign-in, which only `google_sign_in` makes.
    if kind == SourceKind::GoogleTasks {
        return Err("Sign in with Google in Settings → Google.".to_string());
    }
    // Microsoft To Do's is the Microsoft sign-in, which only `microsoft_sign_in` makes.
    if kind == SourceKind::MicrosoftTodo {
        return Err("Sign in with Microsoft in Settings → Microsoft.".to_string());
    }
    app.state::<SyncEngine>().connect_source(&app, kind, token).await?;
    // The pages show which sources are connected; a first start has chosen now.
    let handle = app.clone();
    app.run_on_main_thread(move || {
        app::source_connected(&handle);
        app::broadcast(&handle);
    })
    .map_err(|error| error.to_string())
}

/// "On this PC, no account": with no `folder`, makes `Documents\Tickpane`
/// (inside the test folder in a test run) and its starter note, as
/// `local_start::prepare` says; with a `folder` from the folder dialog, takes
/// it as it is. Either way the folder is connected as the Markdown notes,
/// which become the source in use. The error is a sentence for the user.
#[tauri::command]
async fn use_this_pc(app: AppHandle, folder: Option<String>) -> Result<local_start::ThisPc, String> {
    let this_pc = match folder {
        Some(folder) => local_start::ThisPc::chosen(folder),
        None => {
            let inbox = app.state::<app::AppState>().settings().markdown.inbox;
            // Windows checks the Documents folder, and the folder is made: off the main thread.
            let prepared = tauri::async_runtime::spawn_blocking(move || local_start::base().and_then(|base| local_start::prepare(&base, &inbox)))
                .await
                .map_err(|_| "Tickpane could not set up the folder just now. Try again.".to_string())??;
            local_start::ThisPc::from(prepared)
        }
    };
    let engine = app.state::<SyncEngine>();
    // Checks the folder (inside the test folder in a test run) and saves it.
    engine.connect_source(&app, SourceKind::Markdown, this_pc.folder.clone()).await?;
    let before = shown_now(&app);
    let switched = engine.set_source(&app, SourceKind::Markdown).await;
    // The pages are told either way: the folder is connected. Only once it is
    // also in use has a first start chosen; until then the chooser stays,
    // with the sentence below, and a second click finishes the switch.
    let (changed, in_use) = (shown_now(&app) != before, switched.is_ok());
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if changed {
            app::after_shown_change(&handle);
        }
        if in_use {
            app::source_connected(&handle);
        }
        app::broadcast(&handle);
    })
    .map_err(|error| error.to_string())?;
    switched.map_err(|reason| format!("The folder is connected, but Tickpane could not switch to it yet. {reason}"))?;
    Ok(this_pc)
}

/// Opens the connected Markdown notes folder in Explorer: only the folder
/// that is connected, never a path from the page.
#[tauri::command]
async fn open_markdown_folder(app: AppHandle) -> Result<(), String> {
    let folder = app.state::<SyncEngine>().local_secret(SourceKind::Markdown);
    let folder = folder.map(|folder| folder.trim().to_string()).filter(|folder| !folder.is_empty()).ok_or_else(|| "No notes folder is connected.".to_string())?;
    let folder = std::path::PathBuf::from(folder);
    // "Open" runs a file of that name: only a folder that is still a folder is opened.
    let checked = folder.clone();
    let is_folder = tauri::async_runtime::spawn_blocking(move || checked.is_dir()).await.unwrap_or(false);
    if !is_folder {
        return Err("The notes folder is not there any more. Choose it again in Settings.".to_string());
    }
    skins::open_folder(&folder).await.map_err(|message| message.replace("skins folder", "notes folder"))
}

/// Forgets a source's account: its token leaves Credential Manager and its
/// tasks the cache; for a shown source they leave memory too. One shown
/// beside others stops being shown; the only one shown takes the widget back
/// to its connect screen. The other sources are not touched. The error is a
/// message for the user, and then nothing has changed. `Ok` may carry a note
/// about something that did not go cleanly.
#[tauri::command]
async fn disconnect_source(app: AppHandle, kind: SourceKind) -> Result<Option<String>, String> {
    forget_account(app, kind).await
}

/// Forgets the account of the default source, as `disconnect_source` does.
#[tauri::command]
async fn disconnect(app: AppHandle) -> Result<Option<String>, String> {
    let kind = app.state::<SyncEngine>().default_kind();
    forget_account(app, kind).await
}

async fn forget_account(app: AppHandle, kind: SourceKind) -> Result<Option<String>, String> {
    // For Google Tasks this is signing out of Google: the ticked tasks are
    // sent, the sign-in is revoked at Google and its entry and the Google
    // Tasks cache are removed (`GoogleTasksSource::forget_account`). For
    // Microsoft To Do it is signing out of Microsoft, the same without a
    // revoke, which Microsoft has none of (`MicrosoftTodoSource::forget_account`).
    let engine = app.state::<SyncEngine>();
    let (note, was_shown) = engine.disconnect_source(&app, kind).await?;
    // One shown beside others has left the shown set; the only one shown
    // stays, and the widget shows its connect screen.
    let left = was_shown && !engine.is_shown(kind);
    let alone = was_shown && !left;
    if alone {
        app.state::<Reminders>().forget();
    }
    // The settings and the widget window belong to the main thread.
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if alone {
            app::after_disconnect(&handle);
        } else if left {
            app::after_shown_change(&handle);
        }
        match kind {
            SourceKind::GoogleTasks => app::after_google_sign_out(&handle),
            SourceKind::MicrosoftTodo => app::after_microsoft_sign_out(&handle),
            _ if !was_shown => app::broadcast(&handle),
            _ => {}
        }
    })
    .map_err(|error| error.to_string())?;
    Ok(note)
}

/// Saves the user's own OAuth client (a "Desktop app" client from Google
/// Cloud) in Credential Manager. Refused while signed in. The error is a
/// message for the user.
#[tauri::command]
fn google_save_client(app: AppHandle, client_id: String, client_secret: String) -> Result<(), String> {
    app.state::<Arc<GoogleAuth>>().save_client(&client_id, &client_secret)
}

/// Forgets the saved OAuth client. Refused while signed in.
#[tauri::command]
fn google_forget_client(app: AppHandle) -> Result<(), String> {
    app.state::<Arc<GoogleAuth>>().forget_client()
}

/// Starts a Google sign-in for Tasks, Calendar or both: the consent page
/// opens in the browser and the address of it is returned, to offer opening
/// it again. How it ends comes as `google-sign-in`. `calendar_write` also
/// asks to add and change events on the user's own calendars, only with
/// Calendar. The error is a message for the user.
#[tauri::command]
async fn google_sign_in(app: AppHandle, tasks: bool, calendar: bool, calendar_write: bool) -> Result<String, String> {
    let google = app.state::<Arc<GoogleAuth>>().inner().clone();
    let pending = oauth::SignIn::start(google, tasks, calendar, calendar_write).await?;
    let url = pending.url().to_string();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move { finish_google_sign_in(handle, pending).await });
    // A test run opens nothing: it says on the console what it would have opened.
    match links::checked(&url, None) {
        Ok(link) => {
            if let Err(error) = links::open(link).await {
                eprintln!("google: the sign-in page could not be opened ({error})");
            }
        }
        Err(error) => eprintln!("google: the sign-in page is not an address to open ({error})"),
    }
    Ok(url)
}

/// Waits for the browser's answer, then hands the sign-in to Google Tasks
/// and the calendar and tells the pages how it ended.
async fn finish_google_sign_in(app: AppHandle, pending: oauth::SignIn) {
    let asked = pending.asked();
    let ended = match pending.finish().await {
        Outcome::Done(done) => {
            // Google Tasks takes the new sign-in whether or not it may read
            // tasks with it; what stands in its way is said when Tasks was ticked.
            let problem = app.state::<SyncEngine>().take_secret(&app, SourceKind::GoogleTasks, done.secret).await;
            let handle = app.clone();
            if let Err(error) = app.run_on_main_thread(move || app::after_google_sign_in(&handle)) {
                eprintln!("google: {error}");
            }
            GoogleSignIn {
                state: SignInState::Done,
                message: problem.filter(|_| asked.tasks),
                tasks_allowed: done.granted.tasks,
                calendar_allowed: done.granted.calendar,
                calendar_write_allowed: done.granted.calendar_write,
            }
        }
        Outcome::Failed(message) => {
            GoogleSignIn { state: SignInState::Failed, message: Some(message), tasks_allowed: false, calendar_allowed: false, calendar_write_allowed: false }
        }
        Outcome::Cancelled => GoogleSignIn { state: SignInState::Cancelled, message: None, tasks_allowed: false, calendar_allowed: false, calendar_write_allowed: false },
        // Another sign-in took its place, and will say how it ends.
        Outcome::Superseded => return,
    };
    if let Err(error) = app.emit(GOOGLE_SIGN_IN_EVENT, ended) {
        eprintln!("could not send {GOOGLE_SIGN_IN_EVENT} to the pages: {error}");
    }
}

/// Stops a Google sign-in that is waiting for the browser.
#[tauri::command]
fn google_cancel_sign_in(app: AppHandle) {
    app.state::<Arc<GoogleAuth>>().cancel_sign_in();
}

/// Signs out of Google, the same as Disconnect on the Google Tasks card:
/// tasks just ticked are sent first, the sign-in is revoked at Google when it
/// can be, and the sign-in and the copies on this PC are removed. The OAuth
/// client stays. Returns a note when something did not go cleanly.
#[tauri::command]
async fn google_sign_out(app: AppHandle) -> Result<Option<String>, String> {
    forget_account(app, SourceKind::GoogleTasks).await
}

/// Chooses the calendars whose events the widget shows, by id; they are read in full now.
#[tauri::command]
fn set_google_calendars(app: AppHandle, ids: Vec<String>) {
    app::set_google_calendars(&app, ids);
}

/// The user's calendars, read from Google now, with which are chosen. The
/// error is a message for the user.
#[tauri::command]
async fn google_calendars(app: AppHandle) -> Result<Vec<CalendarInfo>, String> {
    let calendar = app.state::<CalendarEngine>();
    calendar.calendars(&app).await
}

/// The calendar events the widget shows, and how reading them goes.
#[tauri::command]
fn get_calendar_events(app: AppHandle) -> calendar::CalendarData {
    app.state::<CalendarEngine>().data()
}

/// Saves the user's own app registration (a public client: the Application
/// (client) ID and the directory, empty for `common`) in Credential Manager.
/// Refused while signed in. The error is a message for the user.
#[tauri::command]
fn microsoft_save_client(app: AppHandle, client_id: String, tenant: String) -> Result<(), String> {
    app.state::<Arc<MicrosoftAuth>>().save_client(&client_id, &tenant)
}

/// Forgets the saved app registration. Refused while signed in.
#[tauri::command]
fn microsoft_forget_client(app: AppHandle) -> Result<(), String> {
    app.state::<Arc<MicrosoftAuth>>().forget_client()
}

/// Starts a Microsoft sign-in for To Do, Outlook Calendar or both: the
/// consent page opens in the browser and the address of it is returned, to
/// offer opening it again. How it ends comes as `microsoft-sign-in`. The
/// error is a message for the user.
#[tauri::command]
async fn microsoft_sign_in(app: AppHandle, tasks: bool, calendar: bool) -> Result<String, String> {
    let microsoft = app.state::<Arc<MicrosoftAuth>>().inner().clone();
    let pending = microsoft::oauth::SignIn::start(microsoft, tasks, calendar).await?;
    let url = pending.url().to_string();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move { finish_microsoft_sign_in(handle, pending).await });
    // A test run opens nothing: it says on the console what it would have opened.
    match links::checked(&url, None) {
        Ok(link) => {
            if let Err(error) = links::open(link).await {
                eprintln!("microsoft: the sign-in page could not be opened ({error})");
            }
        }
        Err(error) => eprintln!("microsoft: the sign-in page is not an address to open ({error})"),
    }
    Ok(url)
}

/// Waits for the browser's answer, then hands the sign-in to Microsoft To Do
/// (when To Do was allowed) and tells the pages how it ended.
async fn finish_microsoft_sign_in(app: AppHandle, pending: microsoft::oauth::SignIn) {
    let asked = pending.asked();
    let ended = match pending.finish().await {
        microsoft::oauth::Outcome::Done(done) => {
            // To Do takes the new sign-in whether or not it may read tasks with
            // it (the entry it reads at the next start is this one either way);
            // what stands in its way is said when To Do was ticked.
            let problem = app.state::<SyncEngine>().take_secret(&app, SourceKind::MicrosoftTodo, done.secret).await;
            let (handle, granted) = (app.clone(), done.granted);
            if let Err(error) = app.run_on_main_thread(move || app::after_microsoft_sign_in(&handle, granted)) {
                eprintln!("microsoft: {error}");
            }
            MicrosoftSignIn { state: SignInState::Done, message: problem.filter(|_| asked.tasks), tasks_allowed: done.granted.tasks, calendar_allowed: done.granted.calendar }
        }
        microsoft::oauth::Outcome::Failed(message) => MicrosoftSignIn { state: SignInState::Failed, message: Some(message), tasks_allowed: false, calendar_allowed: false },
        microsoft::oauth::Outcome::Cancelled => MicrosoftSignIn { state: SignInState::Cancelled, message: None, tasks_allowed: false, calendar_allowed: false },
        // Another sign-in took its place, and will say how it ends.
        microsoft::oauth::Outcome::Superseded => return,
    };
    if let Err(error) = app.emit(MICROSOFT_SIGN_IN_EVENT, ended) {
        eprintln!("could not send {MICROSOFT_SIGN_IN_EVENT} to the pages: {error}");
    }
}

/// Stops a Microsoft sign-in that is waiting for the browser.
#[tauri::command]
fn microsoft_cancel_sign_in(app: AppHandle) {
    app.state::<Arc<MicrosoftAuth>>().cancel_sign_in();
}

/// Signs out of Microsoft, the same as Disconnect on the Microsoft To Do
/// card: tasks just ticked are sent first, then the sign-in and the copies on
/// this PC are removed (Outlook's too). The app registration stays. Returns
/// the note that Microsoft keeps the permission until the user removes it.
#[tauri::command]
async fn microsoft_sign_out(app: AppHandle) -> Result<Option<String>, String> {
    forget_account(app, SourceKind::MicrosoftTodo).await
}

/// Chooses the Outlook calendars whose events the widget shows, by id.
#[tauri::command]
fn set_microsoft_calendars(app: AppHandle, ids: Vec<String>) {
    app::set_microsoft_calendars(&app, ids);
}

/// Opens an event in Google Calendar in the browser: only an event the
/// widget holds, and only at a Google Calendar address. An Outlook event
/// (its key starts with `outlook|`) opens in Outlook on the web, only at an
/// Outlook address. The error is a message for the user.
#[tauri::command]
async fn open_event(app: AppHandle, key: String) -> Result<(), String> {
    let link = if key.starts_with(microsoft::calendar::KEY_PREFIX) {
        app.state::<OutlookEngine>().event_link(&key)?
    } else {
        app.state::<CalendarEngine>().event_link(&key)?
    };
    links::open(links::checked(&link, None)?).await
}

/// The calendars an event can be added to, from memory: chosen, owned by the
/// user, with the write permission granted; the primary one first.
#[tauri::command]
fn get_event_calendars(app: AppHandle) -> Vec<CalendarInfo> {
    app.state::<CalendarEngine>().event_calendars()
}

/// Adds an event to one of the user's own calendars, sending no invitation;
/// returns it as the widget shows it. The error is a message for the user.
#[tauri::command]
async fn add_event(app: AppHandle, event: calendar::NewEvent) -> Result<google::calendar::CalendarEvent, String> {
    app.state::<CalendarEngine>().add_event(&app, event).await
}

/// Changes one of the user's own events without guests (one occurrence of a
/// repeating one), sending no update; returns it as it is now. The error is
/// a message for the user.
#[tauri::command]
async fn change_event(app: AppHandle, key: String, edit: calendar::EventEdit) -> Result<google::calendar::CalendarEvent, String> {
    app.state::<CalendarEngine>().change_event(&app, &key, edit).await
}

/// Deletes one of the user's own events without guests (cancels one
/// occurrence of a repeating one), sending no cancellation. The error is a
/// message for the user.
#[tauri::command]
async fn delete_event(app: AppHandle, key: String) -> Result<(), String> {
    app.state::<CalendarEngine>().delete_event(&app, &key).await
}

/// The widget's Refresh: every shown source's tasks, and the calendars (at most every 30 seconds).
#[tauri::command]
fn refresh(app: AppHandle) {
    app.state::<SyncEngine>().refresh();
    app.state::<CalendarEngine>().refresh();
    app.state::<OutlookEngine>().refresh();
}

/// Hides the task as done; its source is told a few seconds later unless
/// `undo_complete` comes first. Without `source`, the shown source that holds
/// the task.
#[tauri::command]
fn complete_task(app: AppHandle, id: String, source: Option<SourceKind>) -> Result<(), String> {
    app.state::<SyncEngine>().complete(&app, source, id)
}

/// Brings back the ticked tasks their sources have not been told about yet.
#[tauri::command]
fn undo_complete(app: AppHandle) {
    app.state::<SyncEngine>().undo_complete(&app);
}

/// Renames, reschedules, reprioritises or moves a task, in its source
/// (`TaskEdit::source`). The error is a message for the user.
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

/// Adds a task to `source`, or to the default source without one. Todoist's
/// Quick Add reads the text for the date, project, priority and labels, and
/// `due` and `project_id` are left aside; a source that does not read the
/// text takes them as given. Returns the task it made, when it says.
#[tauri::command]
async fn add_task(
    app: AppHandle,
    text: String,
    due: Option<DueInput>,
    project_id: Option<String>,
    priority: Option<u8>,
    labels: Option<Vec<String>>,
    source: Option<SourceKind>,
) -> Result<Option<Task>, String> {
    let engine = app.state::<SyncEngine>();
    // From the quick-add parser: a priority within 1 to 4, and up to 20 names that are not empty.
    let priority = priority.map(|priority| priority.clamp(1, 4));
    let labels: Vec<String> = labels.unwrap_or_default().into_iter().map(|label| label.trim().to_string()).filter(|label| !label.is_empty()).take(20).collect();
    engine.add_with(&app, source, text, due, project_id, priority, labels).await
}

/// A task's description, for a source that gives descriptions when a task is
/// opened. The error is a message for the user.
#[tauri::command]
async fn task_description(app: AppHandle, id: String, source: Option<SourceKind>) -> Result<Option<String>, String> {
    let engine = app.state::<SyncEngine>();
    engine.description(&app, source, &id).await
}

/// The databases shared with the Notion integration. Notion must be connected.
#[tauri::command]
async fn notion_databases(app: AppHandle) -> Result<Vec<NotionDatabase>, String> {
    app.state::<SyncEngine>().notion_databases().await
}

/// A Notion database's properties and a suggested mapping.
#[tauri::command]
async fn notion_schema(app: AppHandle, data_source_id: String) -> Result<NotionSchema, String> {
    app.state::<SyncEngine>().notion_schema(&data_source_id).await
}

#[tauri::command]
fn get_notion_mapping(app: AppHandle) -> Option<NotionMapping> {
    app::notion_mapping(&app)
}

/// Puts a Notion mapping in use and keeps it in the settings. The error is a
/// message for the user, and then nothing has changed.
#[tauri::command]
async fn set_notion_mapping(app: AppHandle, mapping: NotionMapping) -> Result<(), String> {
    app.state::<SyncEngine>().set_notion_mapping(&app, mapping.clone()).await?;
    let handle = app.clone();
    app.run_on_main_thread(move || app::set_notion_mapping(&handle, mapping)).map_err(|error| error.to_string())
}

/// Asks for the Markdown notes' folder with Windows' folder dialog, over the
/// settings window when it is open, else over the widget; in a test run it
/// opens at the test folder. The folder chosen, or `None`. Connecting is
/// `connect_source("markdown", folder)`.
#[tauri::command]
async fn pick_markdown_folder(app: AppHandle) -> Result<Option<String>, String> {
    let owner = [settings_window::LABEL, app::WIDGET_LABEL]
        .into_iter()
        .find_map(|label| app.get_webview_window(label).filter(|window| window.is_visible().unwrap_or(false)).and_then(|window| window.hwnd().ok()))
        .map_or(0, |hwnd| hwnd.0 as isize);
    let start = app.state::<SyncEngine>().markdown().and_then(|source| source.test_root());
    skins::pick_folder(owner, start).await
}

/// Puts the Markdown options in use, checked first, and keeps them in the
/// settings. The error is a sentence for the user, and then nothing changed.
#[tauri::command]
async fn set_markdown_options(app: AppHandle, options: MarkdownOptions) -> Result<(), String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = sender.send(app::set_markdown_options(&handle, options));
    })
    .map_err(|error| error.to_string())?;
    receiver.await.map_err(|_| "The options could not be saved.".to_string())?
}

/// Switches quick add's reading of the add text (dates, priorities and the
/// like) on or off, for the sources that do not read it themselves.
#[tauri::command]
fn set_parse_add_text(app: AppHandle, on: bool) {
    app::set_parse_add_text(&app, on);
}

/// The label names a source knows, for quick add's parser; the default
/// source's when none is named.
#[tauri::command]
fn get_labels(app: AppHandle, source: Option<SourceKind>) -> Vec<String> {
    app.state::<SyncEngine>().labels(source)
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

/// Opens a task in its source's desktop app if it is installed, otherwise in
/// the browser. Only a task the widget holds: its id goes into an address.
#[tauri::command]
async fn open_task(app: AppHandle, id: String, source: Option<SourceKind>) -> Result<(), String> {
    let source = app.state::<SyncEngine>().source_of_task(source, &id)?;
    match source.app_scheme() {
        Some(scheme) => links::open_preferring_app(scheme, move |app_installed| source.task_link(&id, app_installed)).await,
        None => links::open(links::checked(&source.task_link(&id, false)?, None)?).await,
    }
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

/// What was completed lately in each shown source, from its own list and
/// from this widget; the page keeps what falls on its today.
#[tauri::command]
fn get_done_today(app: AppHandle) -> Vec<sync::DoneToday> {
    app.state::<SyncEngine>().done_today()
}

/// Has every shown source's list of completed tasks read again, as the list is opened.
#[tauri::command]
fn refresh_done_today(app: AppHandle) {
    app.state::<SyncEngine>().refresh_done(&app);
}

/// Takes a completion back in its source. The error is a message for the user.
#[tauri::command]
async fn restore_task(app: AppHandle, key: String, source: Option<SourceKind>) -> Result<(), String> {
    let engine = app.state::<SyncEngine>();
    engine.restore(&app, source, key).await
}

/// The changes waiting to be sent, each with its source: the shown sources
/// in order, each one's oldest first.
#[tauri::command]
fn get_pending(app: AppHandle) -> Vec<sync::PendingItem> {
    app.state::<SyncEngine>().pending_items()
}

/// Drops one waiting change; the tasks are sent to the page again without
/// it. The error is a message for the user. (Off the main thread, from which
/// the engine must not send the status that comes with it.)
#[tauri::command(async)]
fn discard_pending(app: AppHandle, id: String, source: Option<SourceKind>) -> Result<(), String> {
    app.state::<SyncEngine>().discard_pending(&app, source, &id)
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

/// The section the settings page should scroll into view, once: "updates"
/// after a click on the notice of an update, else none. The page asks when it
/// mounts and when it gets `settings-focus`.
#[tauri::command]
fn take_settings_focus(app: AppHandle) -> Option<String> {
    app::take_settings_focus(&app)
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
    // Which copy this is, before anything uses a name, a folder or the
    // single-instance key: a debug build's test identity has its own
    // identifier and names (identity.rs).
    let mut context = tauri::generate_context!();
    identity::settle(context.config_mut());
    // For tools/rig.ps1: prints them and exits, before anything starts and
    // without reaching a copy that is running.
    if std::env::args().any(|arg| arg == identity::SWITCH) {
        identity::print(context.config(), &credentials::removal_targets(true));
        std::process::exit(0);
    }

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
        // Updates (updates.rs), driven from Rust alone: the pages call
        // Tickpane's own commands, and no `updater:` permission is granted.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            get_ui_state,
            set_locked,
            widget_ready,
            get_lanes,
            get_projects,
            set_source,
            set_shown_sources,
            connect_source,
            connect_todoist,
            disconnect_source,
            disconnect,
            task_description,
            notion_databases,
            notion_schema,
            get_notion_mapping,
            set_notion_mapping,
            pick_markdown_folder,
            use_this_pc,
            open_markdown_folder,
            set_markdown_options,
            set_parse_add_text,
            get_labels,
            google_save_client,
            google_forget_client,
            google_sign_in,
            google_cancel_sign_in,
            google_sign_out,
            set_google_calendars,
            google_calendars,
            get_calendar_events,
            microsoft_save_client,
            microsoft_forget_client,
            microsoft_sign_in,
            microsoft_cancel_sign_in,
            microsoft_sign_out,
            set_microsoft_calendars,
            microsoft::calendar::microsoft_calendars,
            microsoft::calendar::get_outlook_calendar_events,
            get_event_calendars,
            add_event,
            change_event,
            delete_event,
            open_event,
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
            summary::set_day_summary,
            summary::set_morning_summary,
            summary::test_morning_summary,
            history::get_done_history,
            history::clear_done_history,
            get_done_today,
            refresh_done_today,
            restore_task,
            get_pending,
            discard_pending,
            get_autostart,
            set_autostart,
            glass_note,
            open_settings,
            settings_ready,
            settings_close,
            take_settings_focus,
            dismiss_settings_problem,
            skin_look,
            list_skins,
            set_skin,
            install_skin,
            pick_skin_file,
            remove_skin,
            open_skins_folder,
            dismiss_skin_notice,
            report::diagnostics_report,
            report::open_log_folder,
            backup::export_backup,
            backup::pick_backup,
            backup::preview_backup,
            backup::apply_backup,
            focus::get_focus,
            focus::set_focus,
            focus::focus_timer,
            updates::get_update_state,
            updates::set_check_for_updates,
            updates::check_for_update,
            updates::install_update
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
        .build(context)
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
                diagnostics::info("app", "exit");
                // Ticked tasks sent, caches written, the reminders' note kept:
                // the same work an update does before its setup takes over.
                app::finish_work(app);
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

/// For `--remove-token`: every source's token of this build's mode, the
/// Google sign-in and the Google OAuth client among them. The exit code tells
/// the uninstaller how it went: 0 when no token is saved any more, 1 when
/// Credential Manager refused to remove one of them.
fn remove_token() -> i32 {
    let targets = credentials::removal_targets(source::mock_mode());
    match credentials::remove_all(&credentials::CredentialManager, &targets) {
        Ok(()) => 0,
        Err(errors) => {
            for error in errors {
                eprintln!("{error}");
            }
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
    if source::mock_mode() {
        // A test run against a mock API keeps to a folder of its own, like its
        // token: it must not move the real widget or put mock tasks in its cache.
        config_dir.push("mock");
        cache_dir.push("mock");
    }

    // The local log (diagnostics.rs), beside the caches: machine-local, never sent anywhere.
    diagnostics::init(&cache_dir.join("logs"));
    diagnostics::info("app", &format!("started {} ({})", env!("CARGO_PKG_VERSION"), if source::mock_mode() { "test run against stand-ins" } else { "release data" }));

    let settings_path = config_dir.join("settings.json");
    let first_run = !settings_path.exists();
    let mut loaded = settings::load(&settings_path);
    if first_run && identity::current().is_some() {
        // A test copy starts without hotkeys, so that it never holds the
        // user's: theirs may run beside it, or start after it (identity.rs).
        loaded.settings.hotkey.clear();
        loaded.settings.peek_hotkey.clear();
    }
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
    let (summary_on, summary_minutes) = (loaded.settings.morning_summary, loaded.settings.morning_summary_minutes);
    let check_for_updates = loaded.settings.check_for_updates;

    // The Google sign-in, for Google Tasks and the calendar, kept in the same
    // Credential Manager the engine uses. Whatever it changes, the pages are told.
    let google = Arc::new(GoogleAuth::new(Arc::new(credentials::CredentialManager), source::mock_mode())?);
    let listener_app = app.clone();
    google.on_change(move || {
        let handle = listener_app.clone();
        let _ = listener_app.run_on_main_thread(move || {
            if handle.try_state::<app::AppState>().is_some() && handle.try_state::<SyncEngine>().is_some() {
                app::broadcast(&handle);
            }
        });
    });
    app.manage(google.clone());
    // Google Calendar's events, read-only, beside whatever source is in use;
    // its cache (`calendar::CACHE_FILE`) is in the cache folder too.
    app.manage(CalendarEngine::new(google.clone(), &cache_dir, loaded.settings.google.calendars.clone()));

    // The Microsoft sign-in, for Microsoft To Do and Outlook Calendar, kept
    // in the same Credential Manager. Whatever it changes, the pages are told,
    // Outlook's events too: when Microsoft signs Tickpane out while To Do is
    // reading, Outlook says so at once rather than at its next read.
    let microsoft = Arc::new(MicrosoftAuth::new(Arc::new(credentials::CredentialManager), source::mock_mode())?);
    let listener_app = app.clone();
    microsoft.on_change(move || {
        let handle = listener_app.clone();
        let _ = listener_app.run_on_main_thread(move || {
            if let Some(outlook) = handle.try_state::<OutlookEngine>() {
                outlook.auth_changed(&handle);
            }
            if handle.try_state::<app::AppState>().is_some() && handle.try_state::<SyncEngine>().is_some() {
                app::broadcast(&handle);
            }
        });
    });
    app.manage(microsoft.clone());
    // Outlook Calendar's events, read-only, beside whatever source is in use;
    // its cache (`microsoft::calendar::CACHE_FILE`) is in the cache folder too.
    app.manage(OutlookEngine::new(microsoft.clone(), &cache_dir, loaded.settings.microsoft.calendars.clone()));

    // Each source's cache file is in the cache folder (`SourceKind::cache_file`),
    // and the Markdown notes' index too; their folder is kept in the config folder.
    let engine = SyncEngine::new(
        cache_dir.clone(),
        &config_dir,
        loaded.settings.shown(),
        loaded.settings.source,
        loaded.settings.view.filter_query(),
        loaded.settings.notion.mapping.clone(),
        loaded.settings.markdown.clone(),
        google,
        microsoft,
    )?;
    // A first start offers the chooser until a source is connected; a saved
    // secret of any source, or a file from before the choice, means chosen.
    loaded.settings.source_chosen = settings::chosen_at_start(first_run, loaded.settings.source_chosen, engine.any_connected());
    // A change in the notes folder reads it again, while the notes are shown.
    if let Some(markdown) = engine.markdown() {
        let listener_app = app.clone();
        markdown.set_waker(Arc::new(move || {
            if let Some(engine) = listener_app.try_state::<SyncEngine>() {
                engine.refresh_lane(SourceKind::Markdown);
            }
        }));
    }
    app.manage(engine);
    app.manage(app::AppState::new(loaded, settings_path, skins_dir, skin));
    // Windows shows notifications under the app ID of the Start menu shortcut
    // that setup makes, which is the identifier (Tauri's template sets it).
    let app_id = app.config().identifier.clone();
    // The focus task and its timer, kept beside the reminders: a mock run has its own.
    app.manage(focus::Focus::start(app, cache_dir.join("focus.json"), app_id.clone()));
    // The morning summary and the done history, beside the reminders: a mock run has its own.
    app.manage(summary::Summary::start(app, cache_dir.join("summary.json"), app_id.clone(), summary_on, summary_minutes));
    app.manage(history::History::start(app, cache_dir.join("done-history.json")));
    // The update checks, the first a minute from now; `updates.json` is in the
    // cache folder, so a mock run has its own.
    app.manage(updates::Updates::start(app, &cache_dir, app_id.clone(), check_for_updates));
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
    calendar::start(app);
    microsoft::calendar::start(app);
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
