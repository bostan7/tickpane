use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use super::*;
use crate::settings::Loaded;

/// An empty folder of the test's own, under the temporary folder.
fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("tickpane-backup-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn skin(name: &str) -> Value {
    json!({ "format": 1, "name": name, "author": "Someone", "version": "1.0.0", "scheme": "dark" })
}

fn mapping() -> Value {
    json!({
        "dataSourceId": "ds1", "databaseId": "db1", "databaseName": "Tasks",
        "title": { "id": "title", "name": "Name" }, "date": { "id": "d%3A", "name": "Due" },
        "done": { "kind": "checkbox", "property": { "id": "x", "name": "Done" } },
        "priority": null, "project": null, "tags": null
    })
}

fn place(width: f64) -> Value {
    json!({ "monitor": "\\\\.\\DISPLAY1", "anchorRight": true, "anchorBottom": false, "dx": 24.0, "dy": 24.0,
            "width": width, "height": 520.0, "screen": "2560x1440@0,0" })
}

fn custom() -> Settings {
    let mut settings: Settings = serde_json::from_value(json!({
        "locked": true, "opacity": 35, "textSize": 120, "compact": true, "reminders": false, "reminderLead": 15,
        "hotkey": "Ctrl+Alt+Y", "peekHotkey": "Win+Shift+L", "skin": "installed:aurora",
        "view": { "kind": "upcoming" }, "geometry": place(400.0),
        "placements": [{ "layout": "2560x1440@0,0 100% primary", "geometry": place(400.0) }],
        "google": { "calendars": ["work@example.com", "home@example.com"] },
        "notion": { "mapping": mapping() }
    }))
    .unwrap();
    settings.source = SourceKind::Notion;
    settings
}

fn file(settings: Value, skins: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "format": "tickpane-backup", "version": 1, "app": "0.12.0", "exportedAt": "2026-11-12T09:30:00Z",
        "settings": settings, "skins": skins
    }))
    .unwrap()
}

fn read(settings: Value, skins: Value) -> Checked {
    read_untrusted(&file(settings, skins)).unwrap()
}

/// Every source connected, so that the sources in a file are never held back.
fn preview_of(current: &Settings, checked: &Checked) -> BackupPreview {
    preview_with(current, checked, &SourceKind::ALL)
}

fn preview_with(current: &Settings, checked: &Checked, connected: &[SourceKind]) -> BackupPreview {
    preview(current, checked, Path::new("Z:\\no\\such\\folder"), "b.tickpane-backup.json", connected)
}

fn change<'a>(preview: &'a BackupPreview, setting: &str) -> Option<&'a Change> {
    preview.changes.iter().find(|change| change.setting == setting)
}

#[test]
fn an_export_read_back_and_previewed_against_the_same_settings_changes_nothing() {
    let dir = scratch("roundtrip");
    skins::install_bytes(&dir, &serde_json::to_vec(&skin("Aurora")).unwrap()).unwrap();
    let settings = custom();
    let document = export_document(&settings, installed_skins(&dir), UNIX_EPOCH + Duration::from_secs(1_700_000_000));
    assert_eq!(document["format"], "tickpane-backup");
    assert_eq!(document["version"], 1);
    assert_eq!(document["exportedAt"], "2023-11-14T22:13:20Z");
    assert_eq!(document["skins"][0]["file"], "aurora.tickpane-skin.json");

    let checked = read_untrusted(&serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    let shown = preview(&settings, &checked, &dir, "Tickpane backup 2023-11-14.tickpane-backup.json", &[SourceKind::Notion]);
    assert!(shown.changes.is_empty(), "{:?}", shown.changes);
    assert!(shown.ignored.is_empty(), "{:?}", shown.ignored);
    assert_eq!(shown.notion_mapping, NotionMappingChange::Same);
    assert_eq!(shown.calendars, 2);
    assert_eq!(shown.exported_at, "2023-11-14T22:13:20Z");
    assert_eq!(shown.skins, [SkinPreview { name: "Aurora".into(), file: "aurora.tickpane-skin.json".into(), ok: true, problem: None, replaces: true }]);
    // The same against a folder without it: the skin would be installed, not replace one.
    let empty = scratch("roundtrip-empty");
    assert!(!preview(&settings, &checked, &empty, "b", &SourceKind::ALL).skins[0].replaces);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&empty);
}

#[test]
fn a_file_that_is_not_a_usable_backup_is_refused_with_a_sentence() {
    let refused = |bytes: &[u8]| read_untrusted(bytes).unwrap_err();
    assert!(refused(&vec![b' '; MAX_BYTES as usize + 1]).contains("larger than 2 MB"));
    assert!(refused(b"not json").contains("not valid JSON"));
    assert!(refused(&[0xFF, 0xFE, 0x00]).contains("not UTF-8"));
    assert!(refused(b"[1, 2]").contains("not a Tickpane backup"));
    assert!(refused(br#"{"format":"something-else","version":1,"settings":{}}"#).contains("not a Tickpane backup"));
    assert!(refused(br#"{"version":1,"settings":{}}"#).contains("not a Tickpane backup"));
    assert!(refused(br#"{"format":"tickpane-backup","version":2,"settings":{}}"#).contains("newer Tickpane"));
    assert!(refused(br#"{"format":"tickpane-backup","version":0,"settings":{}}"#).contains("cannot read"));
    assert!(refused(br#"{"format":"tickpane-backup","version":"1","settings":{}}"#).contains("cannot read"));
    assert!(refused(br#"{"format":"tickpane-backup","version":1}"#).contains("no settings"));
    assert!(refused(br#"{"format":"tickpane-backup","version":1,"settings":[]}"#).contains("no settings"));
    // A byte-order mark from an editor is fine.
    let mut with_mark = b"\xEF\xBB\xBF".to_vec();
    with_mark.extend(file(json!({}), json!([])));
    assert!(read_untrusted(&with_mark).is_ok());
}

#[test]
fn skins_are_checked_one_by_one_and_the_bad_ones_are_listed_and_skipped() {
    let long_font = "x".repeat(100);
    let skins_in_file = json!([
        { "file": "good.tickpane-skin.json", "content": skin("Good") },
        { "file": "script.tickpane-skin.json", "content": skin("<script>alert(1)</script>") },
        { "file": "font.tickpane-skin.json", "content": { "format": 1, "name": "Font", "author": "A", "version": "1", "font": { "family": long_font } } },
        { "file": "link.tickpane-skin.json", "content": { "format": 1, "name": "Link", "author": "A", "version": "1", "description": "see https://example.com" } },
        { "file": "colour.tickpane-skin.json", "content": { "format": 1, "name": "Colour", "author": "A", "version": "1", "colors": { "background": "red; } body { display: none" } } },
        { "file": "empty.tickpane-skin.json" },
        { "file": "list.tickpane-skin.json", "content": [1, 2] },
        { "file": "good-again.tickpane-skin.json", "content": skin("good") }
    ]);
    let checked = read(json!({}), skins_in_file);
    let shown = preview_of(&Settings::default(), &checked);
    let ok: Vec<(&str, bool)> = shown.skins.iter().map(|skin| (skin.name.as_str(), skin.ok)).collect();
    assert_eq!(ok[0], ("Good", true));
    assert!(ok[1..7].iter().all(|(_, ok)| !ok), "{ok:?}");
    // The same file name once only: the second, "good", is skipped.
    assert_eq!(ok[7], ("good", false));
    assert!(shown.skins[7].problem.as_ref().unwrap().contains("same file name"));
    for bad in &shown.skins[1..7] {
        assert!(!bad.problem.as_deref().unwrap_or_default().is_empty(), "{bad:?}");
    }
    assert_eq!(checked.skin_files().len(), 1);
}

#[test]
fn a_skin_name_that_looks_like_a_path_is_installed_under_a_safe_name() {
    let evil = json!([{ "file": "..\\..\\Windows\\evil.tickpane-skin.json", "content": skin("../../Windows/System32/evil") }]);
    let checked = read(json!({}), evil);
    assert_eq!(checked.skins[0].file, "windows-system32-evil.tickpane-skin.json");
    assert!(checked.skins[0].ok());
    let dir = scratch("evil");
    let installed = skins::install_bytes(&dir, &checked.skin_files()[0]).unwrap();
    assert_eq!(installed.skin.id, "installed:windows-system32-evil");
    let names: Vec<String> = fs::read_dir(&dir).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["windows-system32-evil.tickpane-skin.json"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn more_skins_than_the_folder_holds_refuse_the_file() {
    let many: Vec<Value> = (0..=skins::MAX_FILES).map(|index| json!({ "file": format!("s{index}"), "content": skin(&format!("Skin {index}")) })).collect();
    let refused = read_untrusted(&file(json!({}), Value::Array(many))).unwrap_err();
    assert!(refused.contains("more than 100 skins"), "{refused}");
    let allowed: Vec<Value> = (0..skins::MAX_FILES).map(|index| json!({ "file": format!("s{index}"), "content": skin(&format!("Skin {index}")) })).collect();
    assert_eq!(read(json!({}), Value::Array(allowed)).skins.len(), 100);
    // A skins entry that is not a list is listed, and the settings still count.
    let odd = read(json!({ "opacity": 40 }), json!("skins"));
    assert!(odd.ignored.contains(&"Skins".to_string()));
    assert_eq!(odd.patch.opacity, 40);
}

#[test]
fn settings_that_cannot_be_read_are_listed_and_the_rest_still_apply() {
    let current = custom();
    let checked = read(
        json!({
            "opacity": "dense", "textSize": 900, "hotkey": "Ctrl", "peekHotkey": "ctrl+alt+k", "skin": "builtin:nonesuch",
            "view": { "kind": "calendar" }, "geometry": "top right", "reminders": 7, "compact": false,
            "placements": 42, "google": { "calendars": "x" }, "locked": null,
            "futureSetting": true
        }),
        json!([]),
    );
    assert_eq!(
        checked.ignored,
        [
            "Locked", "Place on screen", "Places for other monitors", "View", "Quick add hotkey", "Glass opacity",
            "Text size", "Reminders", "Skin", "Calendars shown", "Unknown setting “futureSetting”"
        ]
        .map(String::from)
    );
    let next = checked.merged(&current);
    // What could not be read stays as it is, a number out of range too.
    assert_eq!((next.opacity, next.hotkey.as_str(), next.reminders, next.skin.as_str()), (35, "Ctrl+Alt+Y", false, "installed:aurora"));
    assert_eq!(next.text_size, 120);
    assert_eq!(next.view, View::Upcoming);
    assert_eq!(next.geometry, current.geometry);
    assert_eq!(next.google.calendars, current.google.calendars);
    // What could be read is applied: tidied, taken.
    assert_eq!((next.peek_hotkey.as_str(), next.compact), ("Ctrl+Alt+K", false));
    let shown = preview_of(&current, &checked);
    assert!(change(&shown, "Text size").is_none());
    assert_eq!(change(&shown, "Peek hotkey").map(|change| change.to.as_str()), Some("Ctrl+Alt+K"));
    assert!(change(&shown, "Glass opacity").is_none());
    assert!(shown.ignored.contains(&"Glass opacity".to_string()));
    // Many unknown settings are summed up, not listed one by one.
    let mut many = Map::new();
    for index in 0..9 {
        many.insert(format!("extra{index}"), json!(1));
    }
    let unknown = read(Value::Object(many), json!([]));
    assert_eq!(unknown.ignored.len(), 6);
    assert_eq!(unknown.ignored[5], "4 more unknown settings");
}

#[test]
fn a_number_out_of_range_is_listed_and_the_current_value_kept_rather_than_brought_into_range() {
    let current = custom();
    let checked = read(json!({ "textSize": -5, "opacity": 500, "reminderLead": 7 }), json!([]));
    assert_eq!(checked.ignored, ["Glass opacity", "Text size", "Reminder lead time"].map(String::from));
    let next = checked.merged(&current);
    assert_eq!((next.opacity, next.text_size, next.reminder_lead), (35, 120, 15));
    let shown = preview_of(&current, &checked);
    assert!(shown.changes.is_empty(), "{:?}", shown.changes);
    // At the very ends of the range, and a lead time on offer, they are taken;
    // a fraction is rounded as the settings file rounds it.
    let edges = read(json!({ "textSize": 80, "opacity": 99.6, "reminderLead": 60 }), json!([]));
    assert!(edges.ignored.is_empty(), "{:?}", edges.ignored);
    let next = edges.merged(&current);
    assert_eq!((next.opacity, next.text_size, next.reminder_lead), (100, 80, 60));
    let above = read(json!({ "textSize": 150.6, "opacity": 19.4, "reminderLead": -1 }), json!([]));
    assert_eq!(above.ignored, ["Glass opacity", "Text size", "Reminder lead time"].map(String::from));
}

#[test]
fn the_preview_names_each_change_in_words() {
    let current = Settings::default();
    let checked = read(
        json!({
            "opacity": 35, "textSize": 120, "compact": true, "reminders": false, "reminderLead": 15, "hotkey": "",
            "peekHotkey": "Win+Shift+L", "skin": "builtin:midnight", "view": { "kind": "upcoming" }, "locked": true,
            "geometry": place(420.0), "placements": [{ "layout": "docked", "geometry": place(420.0) }],
            "google": { "calendars": ["a@example.com", "b@example.com", "c@example.com"] }
        }),
        json!([]),
    );
    let shown = preview_of(&current, &checked);
    let said: Vec<(&str, &str, &str)> =
        shown.changes.iter().map(|change| (change.setting.as_str(), change.from.as_str(), change.to.as_str())).collect();
    assert_eq!(
        said,
        [
            ("Glass opacity", "60%", "35%"),
            ("Width", "default", "420 px"),
            ("Text size", "100%", "120%"),
            ("Compact", "off", "on"),
            ("Reminders", "on", "off"),
            ("Reminder lead time", "at the time", "15 minutes before"),
            ("Quick add hotkey", "Ctrl+Alt+T", "off"),
            ("Peek hotkey", "Ctrl+Alt+W", "Shift+Win+L"),
            ("Skin", "Default", "Midnight"),
            ("View", "Today", "Upcoming"),
            ("Place on screen", "now", "changes"),
            ("Calendars shown", "0", "3"),
            ("Locked", "off", "on"),
        ]
    );
    // The place is said without coordinates.
    assert!(!serde_json::to_string(&shown).unwrap().contains("2560"));
    assert_eq!(shown.calendars, 3);
    assert_eq!(shown.notion_mapping, NotionMappingChange::None);
    // A width change alone is a Width line and no Place line.
    let mut moved = Settings::default();
    moved.geometry = serde_json::from_value(place(380.0)).ok();
    let wide = read(json!({ "geometry": place(500.0) }), json!([]));
    let shown = preview_of(&moved, &wide);
    assert_eq!(shown.changes, [Change { setting: "Width".into(), from: "380 px".into(), to: "500 px".into() }]);
    // Same count, other calendars.
    let mut two = Settings::default();
    two.google.calendars = vec!["a@example.com".into(), "b@example.com".into()];
    let other = read(json!({ "google": { "calendars": ["a@example.com", "z@example.com"] } }), json!([]));
    assert_eq!(change(&preview_of(&two, &other), "Calendars shown").map(|change| change.to.as_str()), Some("2 (other ones)"));
}

#[test]
fn the_active_source_is_never_changed_and_the_preview_says_so() {
    let mut current = Settings::default();
    current.source = SourceKind::Todoist;
    let checked = read(json!({ "source": "notion", "visible": false, "collapsedGroups": ["x"], "opacity": 50 }), json!([]));
    let next = checked.merged(&current);
    assert_eq!(next.source, SourceKind::Todoist);
    assert!(next.visible);
    assert!(next.collapsed_groups.is_empty());
    let shown = preview_of(&current, &checked);
    assert_eq!(
        shown.source_note.as_deref(),
        Some("Only sources connected on this PC are shown; a backup never connects or signs in.")
    );
    // Those keys are not "unknown", and not listed as changes.
    assert!(shown.ignored.is_empty(), "{:?}", shown.ignored);
    assert_eq!(shown.changes.len(), 1);
    // A project view belongs to a service: restored for the same source only.
    let project = json!({ "view": { "kind": "project", "projectId": "p1" }, "source": "notion" });
    assert_eq!(read(project.clone(), json!([])).merged(&current).view, View::Today);
    current.source = SourceKind::Notion;
    assert_eq!(read(project, json!([])).merged(&current).view, View::Project { project_id: "p1".into() });
}

#[test]
fn the_notion_mapping_is_none_same_new_or_invalid() {
    let mut current = Settings::default();
    assert_eq!(preview_of(&current, &read(json!({}), json!([]))).notion_mapping, NotionMappingChange::None);
    assert_eq!(preview_of(&current, &read(json!({ "notion": { "mapping": null } }), json!([]))).notion_mapping, NotionMappingChange::None);
    let with = read(json!({ "notion": { "mapping": mapping() } }), json!([]));
    assert_eq!(preview_of(&current, &with).notion_mapping, NotionMappingChange::New);
    assert_eq!(with.merged(&current).notion.mapping.unwrap().database_name, "Tasks");
    current.notion.mapping = Some(serde_json::from_value(mapping()).unwrap());
    assert_eq!(preview_of(&current, &with).notion_mapping, NotionMappingChange::Same);
    // Invalid: the wrong shape, no ids, odd text, a mapping that is not an object; the current one stays.
    let mut blank = mapping();
    blank["dataSourceId"] = json!(" ");
    let mut odd = mapping();
    odd["databaseName"] = json!("Tasks\u{7}");
    let mut long = mapping();
    long["title"]["name"] = json!("n".repeat(400));
    for bad in [json!({ "dataSourceId": "ds1" }), blank, odd, long, json!(42)] {
        let checked = read(json!({ "notion": { "mapping": bad } }), json!([]));
        let shown = preview_of(&current, &checked);
        assert_eq!(shown.notion_mapping, NotionMappingChange::Invalid);
        assert!(shown.ignored.contains(&"Notion mapping".to_string()));
        assert_eq!(checked.merged(&current).notion.mapping, current.notion.mapping);
    }
    let not_object = read(json!({ "notion": "mapping" }), json!([]));
    assert_eq!(preview_of(&current, &not_object).notion_mapping, NotionMappingChange::Invalid);
}

#[test]
fn calendar_ids_are_checked_for_shape() {
    let checked = read(json!({ "google": { "calendars": ["a@example.com", " a@example.com ", "", "b\nc", "d@example.com"] } }), json!([]));
    assert_eq!(checked.patch.google.calendars, ["a@example.com", "d@example.com"]);
    assert_eq!(preview_of(&Settings::default(), &checked).calendars, 2);
    // An id that is not text: the whole choice is listed and left as it is.
    let mut current = Settings::default();
    current.google.calendars = vec!["keep@example.com".into()];
    let odd = read(json!({ "google": { "calendars": ["a@example.com", 7] } }), json!([]));
    assert!(odd.ignored.contains(&"Calendars shown".to_string()));
    assert_eq!(odd.merged(&current).google.calendars, ["keep@example.com"]);
}

#[test]
fn the_outlook_calendars_are_restored_beside_google_s_and_checked_the_same_way() {
    let checked = read(
        json!({ "google": { "calendars": ["g@example.com"] }, "microsoft": { "calendars": ["AAMkAGI2=", " AAMkAGI2= ", "", "x\ny", "AQMkADAw="] } }),
        json!([]),
    );
    assert_eq!(checked.patch.microsoft.calendars, ["AAMkAGI2=", "AQMkADAw="]);
    let current = Settings::default();
    let next = checked.merged(&current);
    assert_eq!((next.google.calendars.len(), next.microsoft.calendars.len()), (1, 2));
    let shown = preview_of(&current, &checked);
    assert_eq!(change(&shown, "Outlook calendars shown").map(|change| (change.from.as_str(), change.to.as_str())), Some(("0", "2")));
    assert_eq!(change(&shown, "Calendars shown").map(|change| change.to.as_str()), Some("1"));
    // The count is both of them.
    assert_eq!(shown.calendars, 3);
    // An id that is not text: the Outlook choice is listed and left as it is; Google's is not touched.
    let mut current = Settings::default();
    current.microsoft.calendars = vec!["keep".into()];
    let odd = read(json!({ "microsoft": { "calendars": ["a", 7] }, "google": { "calendars": ["g"] } }), json!([]));
    assert!(odd.ignored.contains(&"Outlook calendars shown".to_string()));
    assert!(!odd.ignored.contains(&"Calendars shown".to_string()));
    assert_eq!(odd.merged(&current).microsoft.calendars, ["keep"]);
    assert_eq!(odd.merged(&current).google.calendars, ["g"]);
    // A backup from before Microsoft leaves the Outlook calendars as they are.
    assert_eq!(read(json!({ "opacity": 50 }), json!([])).merged(&current).microsoft.calendars, ["keep"]);
}

#[test]
fn a_file_that_changed_after_the_preview_is_refused() {
    let bytes = file(json!({ "opacity": 50 }), json!([]));
    let mut changed = bytes.clone();
    changed.push(b' ');
    assert!(unchanged_since_preview(Some(hash(&bytes)), &bytes));
    assert!(!unchanged_since_preview(Some(hash(&bytes)), &changed));
    // Nothing previewed, or a preview since forgotten, is not a go-ahead either.
    assert!(!unchanged_since_preview(None, &bytes));

    let dir = scratch("hash");
    let loaded = Loaded { settings: Settings::default(), problem: None, writable: false };
    let state = AppState::new(loaded, dir.join("settings.json"), dir.join("skins"), skins::start(&dir, skins::DEFAULT_ID));
    assert_eq!(state.backup_hash(), None);
    state.set_backup_hash(Some(hash(&bytes)));
    assert_eq!(state.backup_hash(), Some(hash(&bytes)));
    assert_ne!(state.backup_hash(), Some(hash(&changed)));
    state.set_backup_hash(None);
    assert_eq!(state.backup_hash(), None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_update_check_switch_is_exported_restored_and_previewed_like_the_other_switches() {
    // Off in the settings: the export says so, and reading it back over
    // settings with it on turns it off again, and says so in the preview.
    let off = Settings { check_for_updates: false, ..Settings::default() };
    let document = export_document(&off, Vec::new(), SystemTime::now());
    assert_eq!(document["settings"]["checkForUpdates"], false);
    let checked = read_untrusted(&serde_json::to_vec(&document).unwrap()).unwrap();
    let current = Settings::default();
    assert!(!checked.merged(&current).check_for_updates);
    let shown = preview_of(&current, &checked);
    let line = change(&shown, "Check for updates automatically").expect("a line for the switch");
    assert_eq!((line.from.as_str(), line.to.as_str()), ("on", "off"));
    // The same file over settings that have it off changes nothing about it.
    assert!(change(&preview_of(&off, &checked), "Check for updates automatically").is_none());

    // A backup from before it (no key) leaves it as it is.
    let old = read(json!({ "locked": true }), json!([]));
    assert!(!old.merged(&off).check_for_updates);
    assert!(old.merged(&current).check_for_updates);
    assert!(old.ignored.is_empty());
    // One that is not a switch is listed and left as it is.
    let odd = read(json!({ "checkForUpdates": "off" }), json!([]));
    assert_eq!(odd.ignored, ["Check for updates automatically"]);
    assert!(odd.merged(&current).check_for_updates);
}

#[test]
fn an_export_holds_no_token_client_or_secret() {
    // The only top-level fields a settings file, and so a backup, has. A new
    // field must be added here on purpose, which is the moment to ask
    // whether it can hold a secret.
    let allowed = [
        "locked", "visible", "geometry", "placements", "view", "collapsedGroups", "hotkey", "peekHotkey", "opacity", "textSize",
        "compact", "reminders", "reminderLead", "morningSummary", "morningSummaryMinutes", "skin", "source", "shownSources", "notion",
        "google", "microsoft", "markdown", "parseAddText", "checkForUpdates",
    ];
    let document = export_document(&custom(), Vec::new(), SystemTime::now());
    let fields: BTreeSet<&str> = document["settings"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(fields, allowed.into_iter().collect::<BTreeSet<_>>());
    let top: BTreeSet<&str> = document.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(top, ["app", "exportedAt", "format", "settings", "skins", "version"].into_iter().collect::<BTreeSet<_>>());
    // Nor does any key anywhere in it sound like one.
    let text = serde_json::to_string(&document).unwrap().to_lowercase();
    for word in ["token", "secret", "clientid", "client_id", "refresh", "password", "authorization", "apikey", "bearer"] {
        assert!(!text.contains(word), "{word}");
    }
    // And every settings field is one the reader knows: nothing is written that is not looked at.
    let known: BTreeSet<&str> = FIELDS.iter().map(|(key, _)| *key).chain(QUIET_KEYS).filter(|key| !NOT_EXPORTED.contains(key)).collect();
    assert_eq!(known, allowed.into_iter().collect::<BTreeSet<_>>());
    // What the settings file has besides: the fields an export leaves out, each one the reader passes over.
    let file: BTreeSet<String> = serde_json::to_value(custom()).unwrap().as_object().unwrap().keys().cloned().collect();
    let left_out: Vec<&str> = file.iter().map(String::as_str).filter(|key| !allowed.contains(key)).collect();
    assert_eq!(left_out, NOT_EXPORTED);
    assert!(NOT_EXPORTED.iter().all(|key| QUIET_KEYS.contains(key)));
}

#[test]
fn whether_a_first_start_has_chosen_is_never_exported_or_restored() {
    // Not chosen yet here: the export does not carry that to another install.
    let current = Settings { source_chosen: false, ..custom() };
    let document = export_document(&current, Vec::new(), SystemTime::now());
    assert!(document["settings"].get("sourceChosen").is_none());
    assert!(!serde_json::to_string(&document).unwrap().contains("sourceChosen"));
    // A file that has it anyway (edited by hand): read, never restored, no word.
    for value in [json!(true), json!(false), json!("odd")] {
        let checked = read(json!({ "sourceChosen": value, "opacity": 50 }), json!([]));
        assert!(!checked.merged(&current).source_chosen, "{value}");
        assert!(checked.merged(&Settings::default()).source_chosen, "{value}");
        let shown = preview_of(&current, &checked);
        assert!(shown.ignored.is_empty(), "{value}: {:?}", shown.ignored);
        assert_eq!(shown.changes.len(), 1, "{value}");
    }
}

#[test]
fn the_installed_skins_are_exported_when_they_pass_the_checker() {
    let dir = scratch("export-skins");
    skins::install_bytes(&dir, &serde_json::to_vec(&skin("Aurora")).unwrap()).unwrap();
    fs::write(dir.join("broken.tickpane-skin.json"), "{ not a skin").unwrap();
    fs::write(dir.join("notes.txt"), "hello").unwrap();
    let exported = installed_skins(&dir);
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0].0, "aurora.tickpane-skin.json");
    assert_eq!(exported[0].1["name"], "Aurora");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dates_and_the_suggested_name() {
    assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
    assert_eq!(rfc3339(UNIX_EPOCH + Duration::from_secs(1_700_000_000)), "2023-11-14T22:13:20Z");
    // A leap day.
    assert_eq!(rfc3339(UNIX_EPOCH + Duration::from_secs(1_709_164_800)), "2024-02-29T00:00:00Z");
    assert_eq!(default_file_name(UNIX_EPOCH + Duration::from_secs(1_700_000_000)), "Tickpane backup 2023-11-14.tickpane-backup.json");
}

#[test]
fn a_backup_file_is_read_with_a_size_limit_and_an_absolute_path() {
    let dir = scratch("files");
    let path = dir.join("b.tickpane-backup.json");
    fs::write(&path, file(json!({}), json!([]))).unwrap();
    assert!(read_file(path.to_str().unwrap()).is_ok());
    assert_eq!(read_file("b.tickpane-backup.json").unwrap_err(), "Choose the backup file again.");
    assert_eq!(read_file(dir.join("none.json").to_str().unwrap()).unwrap_err(), "The file is missing.");
    assert!(read_file(dir.to_str().unwrap()).unwrap_err().contains("folder"));
    let big = dir.join("big.json");
    fs::write(&big, vec![b'a'; MAX_BYTES as usize + 1]).unwrap();
    assert!(read_file(big.to_str().unwrap()).unwrap_err().contains("larger than 2 MB"));
    // No message repeats the folder.
    let message = read_file(dir.join("none.json").to_str().unwrap()).unwrap_err();
    assert!(!message.contains(dir.to_str().unwrap()));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_file_written_is_whole_or_not_there() {
    let dir = scratch("write");
    let path = dir.join("Tickpane backup.tickpane-backup.json");
    write_file(&path, "{}").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
    let leftovers: Vec<_> = fs::read_dir(&dir).unwrap().collect();
    assert_eq!(leftovers.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_markdown_options_and_the_add_text_switch_are_restored_field_by_field_and_never_a_folder() {
    let current = Settings::default();
    let options = json!({ "inbox": "Inbox/Tasks.md", "heading": "## Tasks", "ignore": ["Archive/", "Templates/"], "tagFilter": "task" });
    let checked = read(json!({ "markdown": options, "parseAddText": false }), json!([]));
    let next = checked.merged(&current);
    // Kept as Settings keeps them: the heading without its #s, the tag with its #.
    assert_eq!(next.markdown.inbox, "Inbox/Tasks.md");
    assert_eq!(next.markdown.heading, "Tasks");
    assert_eq!(next.markdown.ignore, ["Archive/", "Templates/"]);
    assert_eq!(next.markdown.tag_filter, "#task");
    assert!(!next.parse_add_text);
    let shown = preview_of(&current, &checked);
    let change_of = |setting: &str| change(&shown, setting).map(|each| (each.from.clone(), each.to.clone()));
    assert_eq!(change_of("Reading the add text"), Some(("on".into(), "off".into())));
    assert_eq!(change_of("Markdown notes options"), Some(("inbox Tickpane.md".into(), "inbox Inbox/Tasks.md, under Tasks, 2 ignore patterns, only #task".into())));

    // An inbox outside the folder, a pattern that is not text, a switch that is not one: listed and left as they are.
    for bad in [json!({ "inbox": r"..\outside.md" }), json!({ "inbox": "C:/x.md" }), json!({ "ignore": [1] }), json!({ "tagFilter": "two words" }), json!("Tickpane.md")] {
        let checked = read(json!({ "markdown": bad }), json!([]));
        assert!(checked.ignored.contains(&"Markdown notes options".to_string()), "{bad}");
        assert_eq!(checked.merged(&current).markdown, current.markdown, "{bad}");
    }
    let checked = read(json!({ "parseAddText": "no" }), json!([]));
    assert_eq!(checked.ignored, ["Reading the add text"]);
    assert!(checked.merged(&current).parse_add_text);

    // An export writes the options, and no field that could hold the folder.
    let mut settings = Settings::default();
    settings.markdown.inbox = "Inbox/Tasks.md".into();
    let document = export_document(&settings, Vec::new(), SystemTime::now());
    let keys: BTreeSet<&str> = document["settings"]["markdown"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["heading", "ignore", "inbox", "tagFilter"].into_iter().collect::<BTreeSet<_>>());
    assert_eq!(document["settings"]["parseAddText"], true);
}

#[test]
fn the_morning_summary_and_its_time_are_exported_and_restored_like_the_reminders() {
    let current = Settings::default();
    let mine = Settings { morning_summary: false, morning_summary_minutes: 450, ..custom() };
    let document = export_document(&mine, Vec::new(), SystemTime::now());
    assert_eq!((document["settings"]["morningSummary"].clone(), document["settings"]["morningSummaryMinutes"].clone()), (json!(false), json!(450)));
    // Read back over the defaults: both change, said in words.
    let checked = read_untrusted(&serde_json::to_vec(&document).unwrap()).unwrap();
    let next = checked.merged(&current);
    assert_eq!((next.morning_summary, next.morning_summary_minutes), (false, 450));
    let shown = preview_of(&current, &checked);
    let change_of = |setting: &str| change(&shown, setting).map(|each| (each.from.clone(), each.to.clone()));
    assert_eq!(change_of("Morning summary"), Some(("on".into(), "off".into())));
    assert_eq!(change_of("Morning summary time"), Some(("08:00".into(), "07:30".into())));
    // Midnight and the day's last minute are times; past it, before it, or not
    // a number is listed and the current time kept.
    let edges = read(json!({ "morningSummaryMinutes": 0 }), json!([]));
    assert!(edges.ignored.is_empty(), "{:?}", edges.ignored);
    assert_eq!(edges.merged(&mine).morning_summary_minutes, 0);
    assert_eq!(change(&preview_of(&mine, &edges), "Morning summary time").map(|each| each.to.as_str()), Some("00:00"));
    assert_eq!(read(json!({ "morningSummaryMinutes": 1439 }), json!([])).merged(&mine).morning_summary_minutes, 1439);
    for bad in [json!(1440), json!(-1), json!("08:00"), json!(null), json!(true)] {
        let checked = read(json!({ "morningSummaryMinutes": bad, "morningSummary": "yes" }), json!([]));
        assert_eq!(checked.ignored, ["Morning summary", "Morning summary time"].map(String::from), "{bad}");
        let next = checked.merged(&mine);
        assert_eq!((next.morning_summary, next.morning_summary_minutes), (false, 450), "{bad}");
    }
}

#[test]
fn the_timeline_view_is_exported_and_restored_like_the_other_views() {
    let mine = Settings { view: View::Day, ..Settings::default() };
    let document = export_document(&mine, Vec::new(), SystemTime::now());
    assert_eq!(document["settings"]["view"], json!({ "kind": "day" }));
    let checked = read_untrusted(&serde_json::to_vec(&document).unwrap()).unwrap();
    assert!(checked.ignored.is_empty(), "{:?}", checked.ignored);
    // It belongs to no service: restored whatever the source.
    let current = custom();
    assert_eq!(checked.merged(&current).view, View::Day);
    assert_eq!(change(&preview_of(&current, &checked), "View").map(|each| (each.from.as_str(), each.to.as_str())), Some(("Upcoming", "Timeline")));
}

#[test]
fn an_export_holds_no_done_history() {
    // The history sits in the cache folder; an export reads the settings and
    // the skins folder only, so nothing of it reaches a backup, even from a
    // folder that holds it.
    let dir = scratch("history");
    skins::install_bytes(&dir, &serde_json::to_vec(&skin("Aurora")).unwrap()).unwrap();
    let history = json!({
        "version": 1,
        "entries": [{ "source": "todoist", "key": "t1@1", "id": "t1", "content": "Renew the passport", "projectId": null, "completedAt": 1 }],
        "counts": { "2026-11-01": 3 }
    });
    fs::write(dir.join("done-history.json"), history.to_string()).unwrap();
    let document = export_document(&custom(), installed_skins(&dir), SystemTime::now());
    let text = serde_json::to_string(&document).unwrap();
    for word in ["Renew the passport", "done-history", "history", "completedAt", "2026-11-01", "\"counts\"", "\"entries\""] {
        assert!(!text.contains(word), "{word}");
    }
    assert_eq!(document["skins"].as_array().map(Vec::len), Some(1));
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// The shown sources

use SourceKind::{GoogleTasks, Markdown, MicrosoftTodo, Notion, Todoist};

fn settings_showing(shown: &[SourceKind], default: SourceKind) -> Settings {
    Settings { source: default, shown_sources: shown.to_vec(), ..Settings::default() }
}

fn exported(settings: &Settings) -> Value {
    export_document(settings, Vec::new(), SystemTime::now())["settings"].clone()
}

#[test]
fn an_export_always_names_the_shown_sources_and_the_default() {
    // One shown source, in a settings file that never had the list (an old install).
    let old = Settings { source: Notion, ..Settings::default() };
    assert!(old.shown_sources.is_empty());
    let one = exported(&old);
    assert_eq!(one["source"], "notion");
    assert_eq!(one["shownSources"], json!(["notion"]));
    // A fresh install too.
    assert_eq!(exported(&Settings::default())["shownSources"], json!(["todoist"]));
    // Several, in the order the sources have, with the default among them.
    let several = exported(&settings_showing(&[Markdown, Todoist, Notion], Notion));
    assert_eq!(several["source"], "notion");
    assert_eq!(several["shownSources"], json!(["todoist", "notion", "markdown"]));
    // A default that is not shown (a hand-edited file) is the first shown one.
    assert_eq!(exported(&settings_showing(&[GoogleTasks, MicrosoftTodo], Todoist))["source"], "googletasks");
}

#[test]
fn the_shown_sources_are_not_a_field_the_loop_applies() {
    assert!(!FIELDS.iter().any(|(key, _)| *key == "source" || *key == "shownSources"));
    assert!(QUIET_KEYS.contains(&"source") && QUIET_KEYS.contains(&"shownSources"));
    // merged() never moves them, whatever the file says.
    let current = settings_showing(&[Todoist], Todoist);
    let checked = read(json!({ "source": "notion", "shownSources": ["notion", "markdown"], "opacity": 50 }), json!([]));
    let next = checked.merged(&current);
    assert_eq!(next.source, Todoist);
    assert_eq!(next.shown_sources, current.shown_sources);
}

#[test]
fn a_backup_from_before_several_sources_changes_nothing_about_them() {
    let current = settings_showing(&[Todoist, Notion], Notion);
    let checked = read(json!({ "source": "markdown", "opacity": 50 }), json!([]));
    assert_eq!(checked.sources_in(&SourceKind::ALL), SourcesIn::Unchanged);
    let shown = preview_of(&current, &checked);
    assert!(change(&shown, "Sources shown").is_none() && change(&shown, "New tasks go to").is_none(), "{:?}", shown.changes);
    // Its `source` is read silently: nothing unknown, nothing ignored.
    assert!(shown.ignored.is_empty(), "{:?}", shown.ignored);
    assert_eq!(checked.merged(&current).source, Notion);
}

#[test]
fn a_new_backup_shows_what_is_connected_here_in_order() {
    let file = json!({ "source": "notion", "shownSources": ["markdown", "notion", "todoist"] });
    let checked = read(file, json!([]));
    // All connected: all shown, the default as the file says.
    assert_eq!(checked.sources_in(&SourceKind::ALL), SourcesIn::Show { kinds: vec![Todoist, Notion, Markdown], default: Notion });
    // Some connected: the others are left out, the default stays when it remains.
    assert_eq!(checked.sources_in(&[Markdown, Notion, GoogleTasks]), SourcesIn::Show { kinds: vec![Notion, Markdown], default: Notion });
    // The default is not connected: the first that remains.
    assert_eq!(checked.sources_in(&[Markdown, Todoist]), SourcesIn::Show { kinds: vec![Todoist, Markdown], default: Todoist });
    // None connected: not applied.
    assert_eq!(checked.sources_in(&[GoogleTasks, MicrosoftTodo]), SourcesIn::NoneConnected);
    assert_eq!(checked.sources_in(&[]), SourcesIn::NoneConnected);
    // A file without a default names the first.
    let no_default = read(json!({ "shownSources": ["markdown", "googletasks"] }), json!([]));
    assert_eq!(no_default.sources_in(&SourceKind::ALL), SourcesIn::Show { kinds: vec![GoogleTasks, Markdown], default: GoogleTasks });
}

#[test]
fn the_preview_lists_the_sources_and_the_default_only_when_they_differ() {
    let current = settings_showing(&[Todoist], Todoist);
    let checked = read(json!({ "source": "notion", "shownSources": ["todoist", "notion"] }), json!([]));
    let shown = preview_of(&current, &checked);
    let sources = change(&shown, "Sources shown").unwrap();
    assert_eq!((sources.from.as_str(), sources.to.as_str()), ("Todoist", "Todoist, Notion"));
    let default = change(&shown, "New tasks go to").unwrap();
    assert_eq!((default.from.as_str(), default.to.as_str()), ("Todoist", "Notion"));
    assert!(shown.ignored.is_empty(), "{:?}", shown.ignored);
    assert_eq!(shown.source_note.as_deref(), Some("Only sources connected on this PC are shown; a backup never connects or signs in."));

    // The same as now: neither line.
    let same = settings_showing(&[Todoist, Notion], Notion);
    let none = preview_of(&same, &checked);
    assert!(change(&none, "Sources shown").is_none() && change(&none, "New tasks go to").is_none(), "{:?}", none.changes);
    // Only the default differs.
    let moved = settings_showing(&[Todoist, Notion], Todoist);
    let only = preview_of(&moved, &checked);
    assert!(change(&only, "Sources shown").is_none());
    assert_eq!(change(&only, "New tasks go to").map(|change| change.to.as_str()), Some("Notion"));
    // Held back by what is connected here: the preview shows the result (Todoist alone, as now).
    let held = preview_with(&current, &checked, &[Todoist]);
    assert!(held.changes.iter().all(|change| change.setting != "Sources shown" && change.setting != "New tasks go to"), "{:?}", held.changes);
}

#[test]
fn a_file_whose_sources_are_none_of_the_connected_ones_lists_it_and_changes_nothing() {
    let current = settings_showing(&[Todoist], Todoist);
    let checked = read(json!({ "source": "markdown", "shownSources": ["markdown", "notion"], "opacity": 50 }), json!([]));
    let shown = preview_with(&current, &checked, &[Todoist, GoogleTasks]);
    assert_eq!(shown.ignored, ["Sources shown (none is connected here)"]);
    assert!(change(&shown, "Sources shown").is_none() && change(&shown, "New tasks go to").is_none());
    // The rest of the backup still previews.
    assert!(change(&shown, "Glass opacity").is_some());
}

#[test]
fn a_shown_list_that_cannot_be_read_is_tolerated_like_any_other_field() {
    let current = settings_showing(&[Todoist], Todoist);
    for odd in [json!("notion"), json!(7), json!({ "a": 1 }), json!([]), json!(["nowhere", 3, null])] {
        let checked = read(json!({ "source": "notion", "shownSources": odd, "opacity": 50 }), json!([]));
        assert_eq!(checked.sources_in(&SourceKind::ALL), SourcesIn::Unchanged, "{odd}");
        let shown = preview_of(&current, &checked);
        assert_eq!(shown.ignored, ["Sources shown"], "{odd}");
        assert!(change(&shown, "Sources shown").is_none(), "{odd}");
        // The rest of the file is still read.
        assert_eq!(checked.merged(&current).opacity, 50, "{odd}");
    }
    // null is as good as missing.
    let null = read(json!({ "shownSources": null }), json!([]));
    assert_eq!(null.sources_in(&SourceKind::ALL), SourcesIn::Unchanged);
    assert!(preview_of(&current, &null).ignored.is_empty());
    // Unknown kinds in a list are dropped; the known ones stay, once each.
    let some = read(json!({ "shownSources": ["notion", "somewhere-new", 5, "notion", "markdown"] }), json!([]));
    assert_eq!(some.sources_in(&SourceKind::ALL), SourcesIn::Show { kinds: vec![Notion, Markdown], default: Notion });
    assert!(preview_of(&current, &some).ignored.is_empty());
}

#[test]
fn what_one_export_shows_comes_back_the_same_from_its_own_preview() {
    let settings = settings_showing(&[Todoist, Markdown, MicrosoftTodo], Markdown);
    let document = export_document(&settings, Vec::new(), SystemTime::now());
    let checked = read_untrusted(&serde_json::to_vec(&document).unwrap()).unwrap();
    assert_eq!(checked.sources_in(&SourceKind::ALL), SourcesIn::Show { kinds: vec![Todoist, Markdown, MicrosoftTodo], default: Markdown });
    let shown = preview_of(&settings, &checked);
    assert!(shown.changes.is_empty() && shown.ignored.is_empty(), "{:?} {:?}", shown.changes, shown.ignored);
}
