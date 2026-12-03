//! The diagnostics report: plain text the user can copy from Settings and
//! paste into a bug report. Nothing leaves the PC by itself.
//!
//! It says how Tickpane is doing, not what the user keeps in it: counts,
//! kinds, times and the settings that matter, with every name, id, query,
//! path and secret left out. The settings are printed from a whitelist of
//! fields, never dumped, so a field added later stays out until it is added
//! here on purpose.
//!
//! The text is built by pure functions over plain facts (tested with made-up
//! states); `diagnostics_report` only gathers the facts.

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::app::AppState;
use crate::calendar::CalendarEngine;
use crate::settings::{Settings, View};
use crate::skins;
use crate::sync::SyncEngine;
use crate::updates::Updates;
use crate::{diagnostics, geometry, identity, registry, reminders::Reminders};

const WINDOWS_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// The report, for the clipboard.
#[tauri::command]
pub fn diagnostics_report(app: AppHandle) -> String {
    let settings = app.state::<AppState>().settings();
    let calendar = app.state::<CalendarEngine>().data();
    let now = now_ms();
    let facts = Facts {
        version: env!("CARGO_PKG_VERSION").to_string(),
        generated: diagnostics::timestamp(now),
        identity: identity::current().map(|identity| identity.name().to_string()),
        windows: windows_version(),
        // The shown sources, the default one and each shown source's own part.
        engine: app.state::<SyncEngine>().diagnostics(),
        calendar: CalendarFacts {
            state: word_of(&calendar.state),
            events: calendar.events.len(),
            read_minutes_ago: calendar.synced_at.map(|at| now.saturating_sub(at) / 60_000),
            chosen: settings.google.calendars.len(),
        },
        reminders: app.state::<Reminders>().diagnostics(),
        updates: app.state::<Updates>().diagnostics(now),
        monitors: geometry::monitors()
            .iter()
            .map(|monitor| MonitorFact {
                width: monitor.bounds.width(),
                height: monitor.bounds.height(),
                scale_percent: (monitor.scale * 100.0).round() as u32,
                primary: monitor.primary,
            })
            .collect(),
        recent: diagnostics::recent(),
        markdown: app.state::<SyncEngine>().markdown().map_or(Value::Null, |source| source.report()),
        settings,
    };
    render(&facts)
}

/// Opens the folder the log is in, making it first.
#[tauri::command]
pub async fn open_log_folder(app: AppHandle) -> Result<(), String> {
    let _ = &app;
    let folder = diagnostics::folder().ok_or_else(|| "There is no log folder yet.".to_string())?;
    std::fs::create_dir_all(&folder).map_err(|error| format!("The log folder could not be made ({:?}).", error.kind()))?;
    skins::open_folder(&folder).await.map_err(|message| message.replace("skins folder", "log folder"))
}

/// Everything the report says, gathered.
struct Facts {
    version: String,
    generated: String,
    identity: Option<String>,
    windows: Option<String>,
    engine: Value,
    calendar: CalendarFacts,
    reminders: Value,
    /// The update checks (`Updates::diagnostics`).
    updates: Value,
    monitors: Vec<MonitorFact>,
    recent: Vec<String>,
    /// The Markdown source's counts (`MarkdownSource::report`).
    markdown: Value,
    settings: Settings,
}

struct CalendarFacts {
    state: String,
    events: usize,
    read_minutes_ago: Option<u64>,
    chosen: usize,
}

struct MonitorFact {
    width: i32,
    height: i32,
    scale_percent: u32,
    primary: bool,
}

fn render(facts: &Facts) -> String {
    let mut out = String::new();
    heading(&mut out, "Tickpane diagnostics");
    line(&mut out, "Generated (UTC)", &facts.generated);
    line(&mut out, "Version", &facts.version);
    line(&mut out, "Windows", facts.windows.as_deref().unwrap_or("unknown"));
    line(&mut out, "Test identity", facts.identity.as_deref().unwrap_or("none"));

    out.push_str(&sources_text(&facts.engine));

    heading(&mut out, "Markdown notes");
    out.push_str(&markdown_text(&facts.markdown));

    heading(&mut out, "Calendar");
    out.push_str(&calendar_text(&facts.calendar));

    heading(&mut out, "Reminders");
    out.push_str(&reminders_text(&facts.reminders));

    heading(&mut out, "Updates");
    out.push_str(&updates_text(&facts.updates));

    heading(&mut out, "Monitors");
    out.push_str(&monitors_text(&facts.monitors));

    heading(&mut out, "Settings");
    out.push_str(&settings_text(&facts.settings));

    heading(&mut out, "Recent warnings and errors");
    if facts.recent.is_empty() {
        out.push_str("none\n");
    }
    for entry in &facts.recent {
        out.push_str(entry);
        out.push('\n');
    }
    out
}

fn heading(out: &mut String, title: &str) {
    if !out.is_empty() {
        out.push('\n');
    }
    let _ = writeln!(out, "== {title} ==");
}

fn line(out: &mut String, name: &str, value: &str) {
    let _ = writeln!(out, "{name}: {value}");
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

/// "3 min ago", "just now", "never".
fn ago(minutes: Option<u64>) -> String {
    match minutes {
        None => "never".to_string(),
        Some(0) => "just now".to_string(),
        Some(minutes) if minutes < 120 => format!("{minutes} min ago"),
        Some(minutes) => format!("{} h ago", minutes / 60),
    }
}

/// The hub's JSON (`SyncEngine::diagnostics`): which sources are shown and
/// which is the default, then each shown source's lines. With one source shown
/// they follow the two lines under the one heading, as that source's lines
/// always stood alone; with several, each has a heading of its own, naming it
/// by its kind (never an account).
fn sources_text(hub: &Value) -> String {
    let mut out = String::new();
    heading(&mut out, "Source");
    let shown: Vec<&str> = hub["shown"].as_array().map(|names| names.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    line(&mut out, "Shown sources", &if shown.is_empty() { "unknown".to_string() } else { shown.join(", ") });
    line(&mut out, "Default source", hub["default"].as_str().unwrap_or("unknown"));
    let lanes = hub["lanes"].as_array().map_or(&[][..], Vec::as_slice);
    if let [only] = lanes {
        out.push_str(&engine_text(only, true));
        return out;
    }
    for lane in lanes {
        heading(&mut out, &format!("Source: {}", lane["source"].as_str().unwrap_or("unknown")));
        out.push_str(&engine_text(lane, false));
    }
    out
}

/// One source's JSON (a lane of `SyncEngine::diagnostics`) as lines. With
/// `name_it`, the first line names the source, as the one source's lines always
/// did; under a heading of its own (several shown) the heading names it.
fn engine_text(engine: &Value, name_it: bool) -> String {
    let mut out = String::new();
    let text = |value: &Value| value.as_str().unwrap_or("unknown").to_string();
    if name_it {
        line(&mut out, "Active source", &text(&engine["source"]));
    }
    line(&mut out, "Capabilities", &capabilities_text(&engine["capabilities"]));

    let sync = &engine["sync"];
    line(&mut out, "Sign-in", &text(&sync["auth"]));
    line(&mut out, "Phase", &text(&sync["phase"]));
    line(&mut out, "Last sync", &ago(sync["syncedMinutesAgo"].as_u64()));
    line(&mut out, "Tasks held", &sync["tasks"].as_u64().unwrap_or(0).to_string());
    line(&mut out, "Failures in a row", &sync["failures"].as_u64().unwrap_or(0).to_string());
    line(&mut out, "Setup needed", yes_no(sync["setupNeeded"].as_bool().unwrap_or(false)));
    line(&mut out, "Last error kind", sync["errorKind"].as_str().unwrap_or("none"));

    let queue = &engine["queue"];
    let count = queue["count"].as_u64().unwrap_or(0);
    line(&mut out, "Waiting to send", &count.to_string());
    if count > 0 {
        let kinds = queue["byKind"]
            .as_object()
            .map(|kinds| kinds.iter().map(|(kind, count)| format!("{kind} {count}")).collect::<Vec<_>>().join(", "))
            .unwrap_or_default();
        line(&mut out, "Waiting by kind", &kinds);
        line(&mut out, "Oldest waiting", &queue["oldestMinutes"].as_u64().map_or("unknown".to_string(), |minutes| format!("{minutes} min")));
        line(&mut out, "Most attempts", &queue["highestAttempts"].as_u64().unwrap_or(0).to_string());
        line(&mut out, "Adds that may have arrived", &queue["uncertain"].as_u64().unwrap_or(0).to_string());
        let errors = queue["errorKinds"].as_array().map(|kinds| kinds.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        line(&mut out, "Error kinds", if errors.is_empty() { "none" } else { &errors });
        line(&mut out, "Held until the next sync", yes_no(queue["waitingForSync"].as_bool().unwrap_or(false)));
    }
    out
}

/// The capabilities that are on, as a list of their names.
fn capabilities_text(capabilities: &Value) -> String {
    let Some(map) = capabilities.as_object() else {
        return "unknown".to_string();
    };
    let on: Vec<String> = map
        .iter()
        .filter_map(|(name, value)| match value {
            Value::Bool(true) => Some(name.clone()),
            Value::String(how) => Some(format!("{name}={how}")),
            _ => None,
        })
        .collect();
    if on.is_empty() {
        "none".to_string()
    } else {
        on.join(", ")
    }
}

/// The Markdown source's counts as lines: never a path, a name or a text.
fn markdown_text(markdown: &Value) -> String {
    let mut out = String::new();
    let number = |key: &str| markdown[key].as_u64().unwrap_or(0).to_string();
    if !markdown["inUse"].as_bool().unwrap_or(false) {
        line(&mut out, "In use", "no");
        line(&mut out, "Options changed", yes_no(markdown["optionsChanged"].as_bool().unwrap_or(false)));
        return out;
    }
    line(&mut out, "In use", "yes");
    line(&mut out, "Notes", &number("notes"));
    line(&mut out, "Open tasks", &number("openTasks"));
    line(&mut out, "Kept only online (not read)", &number("onlineOnly"));
    line(&mut out, "Larger than 8 MB (not read)", &number("tooBig"));
    line(&mut out, "Not UTF-8 (not read)", &number("notUtf8"));
    line(&mut out, "In use by another program at the last read", &number("locked"));
    line(&mut out, "Folders that could not be opened", &number("unlistedFolders"));
    let last = markdown["lastReadMs"].as_u64().map_or("never".to_string(), |ms| {
        format!("{ms} ms ({}, {} notes read)", if markdown["lastReadFull"].as_bool().unwrap_or(false) { "full" } else { "incremental" }, number("lastReadNotes"))
    });
    line(&mut out, "Last read", &last);
    line(&mut out, "Watching for changes", yes_no(markdown["watching"].as_bool().unwrap_or(false)));
    line(&mut out, "Options changed", yes_no(markdown["optionsChanged"].as_bool().unwrap_or(false)));
    line(&mut out, "Ignore patterns", &number("ignorePatterns"));
    line(&mut out, "Tag filter", yes_no(markdown["tagFilter"].as_bool().unwrap_or(false)));
    out
}

fn calendar_text(facts: &CalendarFacts) -> String {
    let mut out = String::new();
    line(&mut out, "State", &facts.state);
    line(&mut out, "Calendars chosen", &facts.chosen.to_string());
    line(&mut out, "Events held", &facts.events.to_string());
    line(&mut out, "Last read", &ago(facts.read_minutes_ago));
    out
}

fn reminders_text(reminders: &Value) -> String {
    let mut out = String::new();
    line(&mut out, "On", yes_no(reminders["enabled"].as_bool().unwrap_or(false)));
    line(&mut out, "Lead", &format!("{} min", reminders["leadMinutes"].as_u64().unwrap_or(0)));
    line(&mut out, "Scheduled", &reminders["scheduled"].as_u64().unwrap_or(0).to_string());
    line(&mut out, "Snoozed", &reminders["snoozed"].as_u64().unwrap_or(0).to_string());
    line(&mut out, "Windows note", reminders["note"].as_str().unwrap_or("none"));
    out
}

/// The update checks: on or off, whether this copy can check and why not,
/// when a check last got an answer, the last error and the version found.
/// The sentences are Tickpane's own, with no address or key in them.
fn updates_text(updates: &Value) -> String {
    let mut out = String::new();
    line(&mut out, "Check automatically", yes_no(updates["automatic"].as_bool().unwrap_or(false)));
    let can = if updates["canCheck"].as_bool().unwrap_or(false) {
        "yes".to_string()
    } else {
        format!("no ({})", updates["cannotCheckReason"].as_str().unwrap_or("unknown"))
    };
    line(&mut out, "Can check", &can);
    line(&mut out, "Against the mock update server", yes_no(updates["mock"].as_bool().unwrap_or(false)));
    line(&mut out, "Phase", updates["phase"].as_str().unwrap_or("unknown"));
    line(&mut out, "Last checked", &ago(updates["checkedMinutesAgo"].as_u64()));
    line(&mut out, "Last error", updates["lastError"].as_str().unwrap_or("none"));
    line(&mut out, "Version found", updates["found"].as_str().unwrap_or("none"));
    out
}

fn monitors_text(monitors: &[MonitorFact]) -> String {
    let mut out = String::new();
    line(&mut out, "Count", &monitors.len().to_string());
    for (index, monitor) in monitors.iter().enumerate() {
        let primary = if monitor.primary { ", primary" } else { "" };
        line(&mut out, &format!("Monitor {}", index + 1), &format!("{}x{} at {}%{primary}", monitor.width, monitor.height, monitor.scale_percent));
    }
    out
}

/// The settings that matter for finding a problem, and nothing else: no
/// project names or ids, filter queries, Notion database or property names
/// or ids, calendar ids, folded groups, places on the screen or paths.
fn settings_text(settings: &Settings) -> String {
    let mut out = String::new();
    line(&mut out, "Source", &word_of(&settings.source));
    line(&mut out, "Locked", yes_no(settings.locked));
    line(&mut out, "Shown", yes_no(settings.visible));
    line(&mut out, "View", view_word(&settings.view));
    line(&mut out, "Opacity", &format!("{}%", settings.opacity));
    line(&mut out, "Text size", &format!("{}%", settings.text_size));
    line(&mut out, "Compact", yes_no(settings.compact));
    line(&mut out, "Width", &settings.geometry.as_ref().map_or("default".to_string(), |geometry| format!("{} px", geometry.width.round())));
    line(&mut out, "Reminders", &format!("{}, lead {} min", if settings.reminders { "on" } else { "off" }, settings.reminder_lead));
    line(&mut out, "Quick add key", hotkey_word(&settings.hotkey));
    line(&mut out, "Peek key", hotkey_word(&settings.peek_hotkey));
    line(&mut out, "Skin", &skin_word(&settings.skin));
    line(&mut out, "Notion", &notion_word(settings));
    line(&mut out, "Google calendars", &settings.google.calendars.len().to_string());
    line(&mut out, "Outlook calendars", &settings.microsoft.calendars.len().to_string());
    line(&mut out, "Read the add text", yes_no(settings.parse_add_text));
    out
}

fn view_word(view: &View) -> &'static str {
    match view {
        View::Today => "today",
        View::Day => "timeline",
        View::Upcoming => "upcoming",
        View::Projects => "projects",
        View::Project { .. } => "project view",
        View::Filter { .. } => "filter view",
    }
}

/// The key combination is the user's choice of keys, not personal; none is "none".
fn hotkey_word(hotkey: &str) -> &str {
    if hotkey.trim().is_empty() {
        "none"
    } else {
        hotkey
    }
}

/// A built-in skin by its name, any other as "installed skin": the file's
/// name is the user's.
fn skin_word(skin: &str) -> String {
    match skin.strip_prefix("builtin:") {
        Some(name) if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !name.is_empty() => name.to_string(),
        _ => "installed skin".to_string(),
    }
}

/// Which roles the Notion mapping covers, by role alone: "mapped: title,
/// date, done, priority", or "not mapped". Read from the mapping's JSON, so
/// that no property's name or id can be reached from here.
fn notion_word(settings: &Settings) -> String {
    let Some(mapping) = &settings.notion.mapping else {
        return "not mapped".to_string();
    };
    let value = serde_json::to_value(mapping).unwrap_or(Value::Null);
    let roles: Vec<&str> = ["title", "date", "done", "priority", "project", "tags"].into_iter().filter(|role| value.get(role).is_some_and(|each| !each.is_null())).collect();
    format!("mapped: {}", roles.join(", "))
}

/// `Serialize`'s lower-case word for a plain enum.
fn word_of<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value).ok().and_then(|value| value.as_str().map(str::to_string)).unwrap_or_else(|| "unknown".to_string())
}

/// "Windows 11 Home 25H2 (build 26200.1234)" from the registry, or `None` when it cannot be read.
fn windows_version() -> Option<String> {
    let text = |name: &str| registry::read_machine_string(WINDOWS_KEY, name).ok().flatten();
    let number = |name: &str| registry::read_machine_number(WINDOWS_KEY, name).ok().flatten();
    windows_text(text("ProductName"), text("DisplayVersion"), text("CurrentBuild"), number("UBR"))
}

fn windows_text(product: Option<String>, display: Option<String>, build: Option<String>, revision: Option<u32>) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    // Windows 11 kept "Windows 10" in ProductName; build 22000 and later is 11.
    let eleven = build.as_deref().and_then(|build| build.parse::<u32>().ok()).is_some_and(|build| build >= 22_000);
    let product = product.map(|product| if eleven { product.replacen("Windows 10", "Windows 11", 1) } else { product });
    parts.extend(product.filter(|each| !each.is_empty()));
    parts.extend(display.filter(|each| !each.is_empty()));
    let build = match (build.filter(|each| !each.is_empty()), revision) {
        (Some(build), Some(revision)) => Some(format!("{build}.{revision}")),
        (Some(build), None) => Some(build),
        (None, _) => None,
    };
    parts.extend(build.map(|build| format!("(build {build})")));
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::CalendarState;
    use serde_json::json;

    fn made_up_settings() -> Settings {
        serde_json::from_value(json!({
            "locked": true,
            "view": { "kind": "filter", "query": "today & @Secret Query", "name": "Secret Filter Name" },
            "collapsedGroups": ["SecretProjectId"],
            "geometry": { "monitor": "\\\\.\\DISPLAY7", "anchorRight": true, "anchorBottom": false, "dx": 123.0, "dy": 456.0, "width": 400.0, "height": 600.0 },
            "skin": "installed:my-secret-skin.tickpane-skin.json",
            "source": "notion",
            "notion": { "mapping": {
                "dataSourceId": "SecretDataSourceId", "databaseId": "SecretDatabaseId", "databaseName": "Secret Database",
                "title": { "id": "title", "name": "Secret Title Property" },
                "date": { "id": "d1", "name": "Secret Date Property" },
                "done": { "kind": "checkbox", "property": { "id": "c1", "name": "Secret Done Property" } },
                "priority": null, "project": null, "tags": null
            } },
            "google": { "calendars": ["secret.calendar@group.calendar.google.com", "second@example.com"] },
            "microsoft": { "calendars": ["SecretOutlookCalendarId=", "AAMkSecond=", "AAMkThird="] }
        }))
        .unwrap()
    }

    fn made_up_engine() -> Value {
        json!({
            "source": "Notion",
            "capabilities": { "projects": true, "labels": false, "priorities": true, "descriptions": "onDemand" },
            "sync": { "auth": "ok", "phase": "offline", "syncedMinutesAgo": 7, "failures": 2, "setupNeeded": false, "hasSnapshot": true, "tasks": 31, "errorKind": "network" },
            "queue": { "count": 3, "byKind": { "close": 2, "add": 1 }, "oldestMinutes": 50, "highestAttempts": 4, "uncertain": 1, "errorKinds": ["network", "server"], "waitingForSync": true }
        })
    }

    /// What the hub says with one source shown: that source's lane alone.
    fn made_up_hub() -> Value {
        json!({ "shown": ["Notion"], "default": "Notion", "lanes": [made_up_engine()] })
    }

    fn made_up_facts() -> Facts {
        Facts {
            version: "0.12.0".into(),
            generated: "2026-11-12T18:40:01.123Z".into(),
            identity: Some("main".into()),
            windows: windows_text(Some("Windows 11 Home".into()), Some("25H2".into()), Some("26200".into()), Some(1234)),
            engine: made_up_hub(),
            calendar: CalendarFacts { state: "ok".into(), events: 12, read_minutes_ago: Some(3), chosen: 2 },
            reminders: json!({ "enabled": true, "leadMinutes": 5, "scheduled": 4, "snoozed": 1, "note": null }),
            updates: json!({
                "automatic": true, "canCheck": true, "cannotCheckReason": null, "mock": false, "phase": "idle",
                "checkedMinutesAgo": 90, "lastError": "Could not reach GitHub to check for updates.", "found": "1.0.1"
            }),
            monitors: vec![
                MonitorFact { width: 2560, height: 1440, scale_percent: 150, primary: true },
                MonitorFact { width: 1920, height: 1080, scale_percent: 100, primary: false },
            ],
            recent: vec!["2026-11-12T18:39:00.000Z WARN sync: Notion cycle failed after 30 ms: network error".into()],
            markdown: json!({
                "inUse": true, "notes": 5000, "openTasks": 24000, "onlineOnly": 3, "tooBig": 1, "notUtf8": 2, "locked": 0,
                "unlistedFolders": 0, "lastReadMs": 140, "lastReadFull": false, "lastReadNotes": 1, "watching": true,
                "optionsChanged": true, "ignorePatterns": 2, "tagFilter": true
            }),
            settings: made_up_settings(),
        }
    }

    #[test]
    fn the_report_says_what_it_should() {
        let text = render(&made_up_facts());
        for wanted in [
            "== Tickpane diagnostics ==",
            "Version: 0.12.0",
            "Windows: Windows 11 Home 25H2 (build 26200.1234)",
            "Test identity: main",
            "Active source: Notion",
            "Capabilities: descriptions=onDemand, priorities, projects",
            "Phase: offline",
            "Last sync: 7 min ago",
            "Waiting to send: 3",
            "Waiting by kind: add 1, close 2",
            "Oldest waiting: 50 min",
            "Most attempts: 4",
            "Error kinds: network, server",
            "State: ok",
            "Events held: 12",
            "Calendars chosen: 2",
            "Lead: 5 min",
            "Count: 2",
            "Monitor 1: 2560x1440 at 150%, primary",
            "Monitor 2: 1920x1080 at 100%",
            "View: filter view",
            "Skin: installed skin",
            "Notion: mapped: title, date, done",
            "Google calendars: 2",
            "Outlook calendars: 3",
            "Width: 400 px",
            "WARN sync: Notion cycle failed",
            "== Markdown notes ==",
            "Notes: 5000",
            "Open tasks: 24000",
            "Kept only online (not read): 3",
            "Last read: 140 ms (incremental, 1 notes read)",
            "Tag filter: yes",
            "Read the add text: yes",
        ] {
            assert!(text.contains(wanted), "missing {wanted:?} in:\n{text}");
        }
    }

    #[test]
    fn one_shown_source_reads_as_before_with_the_shown_and_default_lines_added() {
        let with_one = render(&made_up_facts());
        assert!(with_one.contains("== Source ==\nShown sources: Notion\nDefault source: Notion\nActive source: Notion\n"), "{with_one}");
        // No heading of its own for the one source.
        assert!(!with_one.contains("== Source: "), "{with_one}");
        // Taking the two new lines out leaves what the 0.18.0 report said.
        let old = with_one.replace("Shown sources: Notion\nDefault source: Notion\n", "");
        assert!(old.contains("== Source ==\nActive source: Notion\nCapabilities: "), "{old}");
    }

    #[test]
    fn several_shown_sources_each_have_their_lines_under_their_name() {
        let mut facts = made_up_facts();
        let mut todoist = made_up_engine();
        todoist["source"] = json!("Todoist");
        todoist["sync"]["phase"] = json!("idle");
        todoist["queue"]["count"] = json!(0);
        facts.engine = json!({ "shown": ["Todoist", "Notion"], "default": "Todoist", "lanes": [todoist, made_up_engine()] });
        let text = render(&facts);
        assert!(text.contains("Shown sources: Todoist, Notion\nDefault source: Todoist\n"), "{text}");
        let todoist_at = text.find("== Source: Todoist ==").expect("Todoist heading");
        let notion_at = text.find("== Source: Notion ==").expect("Notion heading");
        assert!(todoist_at < notion_at);
        let todoist_part = &text[todoist_at..notion_at];
        assert!(todoist_part.contains("Phase: idle") && todoist_part.contains("Waiting to send: 0"), "{todoist_part}");
        // The heading names each source, so its lines do not say it again.
        assert!(!text.contains("Active source:"), "{text}");
        let notion_part = &text[notion_at..text.find("== Markdown notes ==").unwrap()];
        assert!(notion_part.contains("Phase: offline") && notion_part.contains("Waiting to send: 3") && notion_part.contains("Waiting by kind: add 1, close 2"), "{notion_part}");
        for private in ["Secret", "secret", "AAMk"] {
            assert!(!text.contains(private), "{private:?} in:\n{text}");
        }
    }

    #[test]
    fn nothing_personal_or_secret_gets_into_the_report() {
        let mut facts = made_up_facts();
        // Shaped like a Todoist token (40 hex digits), made here so that no such string is in the source.
        let made_up = "0123456789abcdef".repeat(3);
        let token = &made_up[..40];
        facts.settings.hotkey = "Ctrl+Alt+T".into();
        let text = render(&facts);
        for private in [
            "Secret",
            "secret",
            "today & @",
            "calendar.google.com",
            "example.com",
            "DISPLAY7",
            "456",
            "my-secret-skin",
            "AAMk",
            token,
        ] {
            assert!(!text.contains(private), "{private:?} in:\n{text}");
        }
    }

    #[test]
    fn a_quiet_state_reads_plainly() {
        let mut facts = made_up_facts();
        facts.recent.clear();
        let lane = &mut facts.engine["lanes"][0];
        lane["queue"] = json!({ "count": 0, "byKind": {}, "oldestMinutes": null, "highestAttempts": 0, "uncertain": 0, "errorKinds": [], "waitingForSync": false });
        lane["sync"]["syncedMinutesAgo"] = Value::Null;
        lane["sync"]["errorKind"] = Value::Null;
        facts.settings = Settings::default();
        facts.windows = None;
        facts.identity = None;
        let text = render(&facts);
        assert!(text.contains("Waiting to send: 0\n"), "{text}");
        assert!(!text.contains("Oldest waiting"), "{text}");
        assert!(text.contains("Last sync: never"), "{text}");
        assert!(text.contains("Last error kind: none"), "{text}");
        assert!(text.contains("Windows: unknown"), "{text}");
        assert!(text.contains("Test identity: none"), "{text}");
        assert!(text.contains("Notion: not mapped"), "{text}");
        assert!(text.contains("Skin: default"), "{text}");
        assert!(text.contains("Width: default"), "{text}");
        assert!(text.ends_with("none\n"), "{text}");
    }

    #[test]
    fn the_update_checks_are_reported_plainly() {
        let text = render(&made_up_facts());
        assert!(
            text.contains(concat!(
                "== Updates ==\nCheck automatically: yes\nCan check: yes\nAgainst the mock update server: no\nPhase: idle\n",
                "Last checked: 90 min ago\nLast error: Could not reach GitHub to check for updates.\nVersion found: 1.0.1\n"
            )),
            "{text}"
        );
        let mut facts = made_up_facts();
        facts.updates = json!({
            "automatic": false, "canCheck": false,
            "cannotCheckReason": "This copy was built without Tickpane's update key, so it does not check for updates.",
            "mock": false, "phase": "idle", "checkedMinutesAgo": null, "lastError": null, "found": null
        });
        let text = render(&facts);
        assert!(text.contains("Check automatically: no\nCan check: no (This copy was built without Tickpane's update key, so it does not check for updates.)\n"), "{text}");
        assert!(text.contains("Last checked: never\nLast error: none\nVersion found: none\n"), "{text}");
        assert!(!text.contains("://"), "{text}");
    }

    #[test]
    fn the_windows_version_is_put_together_from_what_the_registry_has() {
        assert_eq!(windows_text(Some("Windows 11 Home".into()), Some("25H2".into()), Some("26200".into()), Some(1)).as_deref(), Some("Windows 11 Home 25H2 (build 26200.1)"));
        assert_eq!(windows_text(Some("Windows 10 Pro".into()), None, Some("19045".into()), None).as_deref(), Some("Windows 10 Pro (build 19045)"));
        assert_eq!(windows_text(None, None, None, Some(5)), None);
    }

    #[test]
    fn times_read_naturally() {
        assert_eq!(ago(None), "never");
        assert_eq!(ago(Some(0)), "just now");
        assert_eq!(ago(Some(119)), "119 min ago");
        assert_eq!(ago(Some(300)), "5 h ago");
    }

    #[test]
    fn this_machine_s_version_can_be_read() {
        assert!(windows_version().is_some());
        // CalendarState is serialized as its word.
        assert_eq!(word_of(&CalendarState::SignedOut), "signedOut");
    }
}
