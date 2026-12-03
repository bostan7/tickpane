//! Back up and restore: the settings and the installed skins in one file.
//!
//! A backup never holds a token, an OAuth client or a secret: those live only
//! in Credential Manager, and the settings file has no field for them (a test
//! fails if one is ever added to what an export writes). Restoring never
//! touches a sign-in. It does not connect a source either: a backup that says
//! which sources are shown (`shownSources`, with `source` as the one new tasks
//! go to) shows those of them that are connected on this PC (`SourcesIn`), and
//! one from before there were several (no `shownSources`) leaves the sources
//! alone, as it always did.
//!
//! A backup file is untrusted data, exactly like a skin someone sends: it is
//! size-limited, its format and version are checked, the settings are read
//! one field at a time (a field that cannot be used is left as it is and
//! listed), every skin goes through the skin checker, and the Notion mapping
//! and the calendar ids are checked for shape. `preview` says what would
//! change; `apply` reads the file again and refuses it if a single byte
//! differs from what was previewed.
//!
//! Nothing here logs a path or a name: the log gets counts only.
//!
//! The done history (`history.rs`) and the morning summary's note of the day
//! it was shown (`summary.rs`) are never in a backup: they are kept in the
//! cache folder, and an export reads only the settings and the skins folder.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

use crate::app::{self, AppState, Restore};
use crate::diagnostics;
use crate::geometry::{Placement, SavedGeometry};
use crate::hotkey;
use crate::settings::{self, GoogleSettings, MicrosoftSettings, Settings, View};
use crate::settings_window;
use crate::skins;
use crate::source::markdown::{self, MarkdownOptions};
use crate::source::notion::NotionMapping;
use crate::source::SourceKind;
use crate::sync::SyncEngine;

/// No backup needs more; a bigger file is refused before it is read in full.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024;
pub const FORMAT: &str = "tickpane-backup";
pub const VERSION: u64 = 1;
/// What a backup file's name ends with.
pub const EXTENSION: &str = ".tickpane-backup.json";
/// How much of a text from the file is repeated in a message.
const ECHO: usize = 40;
/// Unknown settings named in the preview, at most.
const MAX_UNKNOWN: usize = 5;
/// Longest text in a Notion mapping (ids and names), and longest geometry text.
const MAX_TEXT: usize = 300;
/// The geometry's numbers must be sane: logical pixels.
const MAX_PIXELS: f64 = 20_000.0;

// ---------------------------------------------------------------------------
// What the pages get. Mirrored by `BackupPreview` in src/lib/backend.ts.

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub setting: String,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SkinPreview {
    pub name: String,
    pub file: String,
    pub ok: bool,
    pub problem: Option<String>,
    pub replaces: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NotionMappingChange {
    None,
    Same,
    New,
    Invalid,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPreview {
    pub file: String,
    pub app: String,
    pub exported_at: String,
    pub changes: Vec<Change>,
    pub skins: Vec<SkinPreview>,
    pub notion_mapping: NotionMappingChange,
    pub calendars: u32,
    pub ignored: Vec<String>,
    pub source_note: Option<String>,
}

// ---------------------------------------------------------------------------
// Reading a backup

/// What the file says about the Notion mapping.
#[derive(Clone, Debug, PartialEq)]
enum NotionIn {
    /// The file has none.
    Missing,
    /// It has one that cannot be used.
    Invalid,
    Valid(NotionMapping),
}

#[derive(Clone, Debug)]
pub struct CheckedSkin {
    pub name: String,
    /// The file name it is installed under, made the way installing makes it.
    pub file: String,
    pub problem: Option<String>,
    /// The checked skin file's contents, for the ones that passed.
    bytes: Option<Vec<u8>>,
}

impl CheckedSkin {
    pub fn ok(&self) -> bool {
        self.bytes.is_some()
    }
}

/// A backup file that passed every check, with what could be read of it.
#[derive(Clone, Debug)]
pub struct Checked {
    app: String,
    exported_at: String,
    /// The settings fields that were in the file and could be used.
    present: BTreeSet<&'static str>,
    /// Those fields' values; the others are defaults and are never looked at.
    patch: Settings,
    ignored: Vec<String>,
    pub skins: Vec<CheckedSkin>,
    notion: NotionIn,
    file_source: Option<SourceKind>,
    file_shown: ShownIn,
}

/// What the file says about the shown sources.
#[derive(Clone, Debug, PartialEq)]
enum ShownIn {
    /// The file has no `shownSources` (0.18.0 or older): the sources stay.
    Missing,
    /// It has one that cannot be used (not a list, or no source this version knows).
    Invalid,
    /// The sources it lists, each once, in `SourceKind::ALL` order.
    Listed(Vec<SourceKind>),
}

/// What a restore does about the shown sources, given the sources connected
/// on this PC.
#[derive(Clone, Debug, PartialEq)]
pub enum SourcesIn {
    /// Nothing: the file does not say, or what it says cannot be used.
    Unchanged,
    /// The file lists sources but none of them is connected here.
    NoneConnected,
    /// Show these (connected ones only, in `SourceKind::ALL` order), new tasks going to `default`.
    Show { kinds: Vec<SourceKind>, default: SourceKind },
}

/// The settings a backup restores, with the key each has in the file and the
/// label the preview calls it. `source`, `shownSources`, `visible` and
/// `collapsedGroups` are not here: the sources are restored by their own rule
/// (`Checked::sources_in`), whether the widget is shown is the tray's
/// business, and folded groups are ids of the service's projects. The
/// Markdown notes' folder is not in the settings at all (it is the source's
/// secret); their options are.
const FIELDS: [(&str, &str); 20] = [
    ("locked", "Locked"),
    ("geometry", "Place on screen"),
    ("placements", "Places for other monitors"),
    ("view", "View"),
    ("hotkey", "Quick add hotkey"),
    ("peekHotkey", "Peek hotkey"),
    ("opacity", "Glass opacity"),
    ("textSize", "Text size"),
    ("compact", "Compact"),
    ("reminders", "Reminders"),
    ("reminderLead", "Reminder lead time"),
    ("morningSummary", "Morning summary"),
    ("morningSummaryMinutes", "Morning summary time"),
    ("skin", "Skin"),
    ("notion", "Notion mapping"),
    ("google", "Calendars shown"),
    ("microsoft", "Outlook calendars shown"),
    ("markdown", "Markdown notes options"),
    ("parseAddText", "Reading the add text"),
    ("checkForUpdates", "Check for updates automatically"),
];
/// Keys the file may hold that are read but never restored, without a word.
/// `sourceChosen` (whether a first start has chosen where the tasks are kept)
/// belongs to this install alone: an export leaves it out (`NOT_EXPORTED`),
/// and one in a file is passed over. `source` and `shownSources` are written
/// by every export and read by their own rule, never by the field loop.
const QUIET_KEYS: [&str; 5] = ["source", "shownSources", "visible", "collapsedGroups", "sourceChosen"];
/// What the preview calls the shown sources.
const SHOWN_LABEL: &str = "Sources shown";
/// Settings fields an export never writes.
const NOT_EXPORTED: [&str; 1] = ["sourceChosen"];

/// Checks the bytes of a backup file. The error is a sentence for the user.
pub fn read_untrusted(bytes: &[u8]) -> Result<Checked, String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The file is larger than 2 MB, which no Tickpane backup is.".into());
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| "The file is not UTF-8 text, so it is not a Tickpane backup.")?;
    let root: Value = serde_json::from_str(text).map_err(|_| "The file is not valid JSON, so it is not a Tickpane backup.")?;
    let Some(root) = root.as_object() else {
        return Err("This is not a Tickpane backup file.".into());
    };
    if root.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err("This is not a Tickpane backup file.".into());
    }
    match root.get("version").and_then(Value::as_u64) {
        Some(VERSION) => {}
        Some(newer) if newer > VERSION => {
            return Err(format!(
                "This backup was made by a newer Tickpane (backup format {newer}). Update Tickpane, then choose it again."
            ));
        }
        _ => return Err("This backup has a format version Tickpane cannot read.".into()),
    }
    let Some(settings) = root.get("settings").and_then(Value::as_object) else {
        return Err("The backup holds no settings.".into());
    };
    let mut ignored = Vec::new();
    let skins = check_skins(root.get("skins"), &mut ignored)?;
    let (present, patch, notion, file_source) = read_settings(settings, &mut ignored);
    let file_shown = read_shown(settings.get("shownSources"), &mut ignored);
    Ok(Checked {
        app: short(root.get("app")),
        exported_at: short(root.get("exportedAt")),
        present,
        patch,
        ignored,
        skins,
        notion,
        file_source,
        file_shown,
    })
}

/// A text from the file for showing: at most `ECHO` characters, controls gone.
fn short(value: Option<&Value>) -> String {
    let text = value.and_then(Value::as_str).unwrap_or_default();
    clean(text, ECHO)
}

fn clean(text: &str, limit: usize) -> String {
    let mut out: String = text.chars().filter(|c| !c.is_control()).take(limit).collect();
    if text.chars().filter(|c| !c.is_control()).count() > limit {
        out.push('…');
    }
    out.trim().to_string()
}

fn check_skins(value: Option<&Value>, ignored: &mut Vec<String>) -> Result<Vec<CheckedSkin>, String> {
    let list = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => {
            ignored.push("Skins".into());
            return Ok(Vec::new());
        }
    };
    if list.len() > skins::MAX_FILES {
        return Err(format!("The backup holds more than {} skins, which is more than Tickpane keeps.", skins::MAX_FILES));
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for entry in list {
        let content = entry.get("content").filter(|content| content.is_object());
        let Some(content) = content else {
            let label = clean(entry.get("file").and_then(Value::as_str).unwrap_or("a skin"), ECHO);
            out.push(CheckedSkin {
                name: label.clone(),
                file: label,
                problem: Some("The skin's settings are missing.".into()),
                bytes: None,
            });
            continue;
        };
        let named = clean(content.get("name").and_then(Value::as_str).unwrap_or("a skin"), ECHO);
        let bytes = serde_json::to_vec(content).unwrap_or_default();
        match skins::parse(&bytes) {
            Ok(skin) => {
                // The file name is made from the skin's name, as installing does;
                // whatever the file says is not used, so a path in it does nothing.
                let file = format!("{}{}", skins::slug(&skin.name), skins::EXTENSION);
                if seen.insert(file.to_lowercase()) {
                    out.push(CheckedSkin { name: skin.name, file, problem: None, bytes: Some(bytes) });
                } else {
                    out.push(CheckedSkin {
                        name: skin.name,
                        file,
                        problem: Some("Another skin in the backup has the same file name.".into()),
                        bytes: None,
                    });
                }
            }
            Err(error) => {
                let file = format!("{}{}", skins::slug(&named), skins::EXTENSION);
                out.push(CheckedSkin { name: named, file, problem: Some(error.to_string()), bytes: None });
            }
        }
    }
    Ok(out)
}

/// Reads the settings field by field. A field that is there but cannot be
/// used is listed and left out; one that is not there is left out quietly.
fn read_settings(
    file: &Map<String, Value>,
    ignored: &mut Vec<String>,
) -> (BTreeSet<&'static str>, Settings, NotionIn, Option<SourceKind>) {
    let mut usable = Map::new();
    let mut present = BTreeSet::new();
    let mut notion = NotionIn::Missing;
    for (key, label) in FIELDS {
        let Some(value) = file.get(key) else {
            continue;
        };
        if key == "notion" {
            notion = read_notion(value);
            if notion == NotionIn::Invalid {
                // The page says "skipped" itself; the label is listed too, for the settings it sits in.
                ignored.push(label.into());
            }
            continue;
        }
        if field_ok(key, value) {
            usable.insert(key.to_string(), value.clone());
            present.insert(key);
        } else {
            ignored.push(label.into());
        }
    }
    let unknown: Vec<&String> = file
        .keys()
        .filter(|key| !FIELDS.iter().any(|(known, _)| known == key) && !QUIET_KEYS.contains(&key.as_str()))
        .collect();
    for key in unknown.iter().take(MAX_UNKNOWN) {
        ignored.push(format!("Unknown setting “{}”", clean(key, ECHO)));
    }
    if unknown.len() > MAX_UNKNOWN {
        ignored.push(format!("{} more unknown settings", unknown.len() - MAX_UNKNOWN));
    }
    // The tolerant reader does the rest: numbers rounded, ids checked.
    let mut patch: Settings = serde_json::from_value(Value::Object(usable)).unwrap_or_default();
    patch.hotkey = tidy_hotkey(&patch.hotkey);
    patch.peek_hotkey = tidy_hotkey(&patch.peek_hotkey);
    patch.google.calendars = settings::calendar_ids(patch.google.calendars);
    patch.microsoft.calendars = settings::calendar_ids(patch.microsoft.calendars);
    let file_source = file.get("source").and_then(|value| serde_json::from_value::<SourceKind>(value.clone()).ok());
    (present, patch, notion, file_source)
}

/// The shown sources the file lists. A list with kinds this version does not
/// know keeps the ones it does; one with none, or something that is not a
/// list, is listed as unusable and the sources stay as they are.
fn read_shown(value: Option<&Value>, ignored: &mut Vec<String>) -> ShownIn {
    let list = match value {
        None | Some(Value::Null) => return ShownIn::Missing,
        Some(Value::Array(list)) => list,
        Some(_) => {
            ignored.push(SHOWN_LABEL.into());
            return ShownIn::Invalid;
        }
    };
    let known: Vec<SourceKind> = SourceKind::ALL
        .into_iter()
        .filter(|kind| list.iter().any(|item| serde_json::from_value::<SourceKind>(item.clone()).is_ok_and(|each| each == *kind)))
        .collect();
    if known.is_empty() {
        ignored.push(SHOWN_LABEL.into());
        return ShownIn::Invalid;
    }
    ShownIn::Listed(known)
}

/// A number from the file, as the settings reader rounds it, when it is one.
/// Out of range it is not used: unlike the settings file, which brings an odd
/// number into range, a backup says what it would change, and a number no
/// version of Tickpane writes is listed as one that cannot be read.
fn rounded(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite()).map(f64::round)
}

fn field_ok(key: &str, value: &Value) -> bool {
    let within = |lowest: f64, highest: f64| rounded(value).is_some_and(|number| (lowest..=highest).contains(&number));
    match key {
        "locked" | "compact" | "reminders" | "morningSummary" | "parseAddText" | "checkForUpdates" => value.is_boolean(),
        // Every field there is of its kind, and the whole passes the checks Settings makes.
        "markdown" => value.as_object().is_some_and(|object| {
            let texts = ["inbox", "heading", "tagFilter"].iter().all(|key| object.get(*key).is_none_or(|text| text.as_str().is_some_and(|text| text.len() <= 500)));
            let patterns = object.get("ignore").is_none_or(|list| list.as_array().is_some_and(|items| items.iter().all(Value::is_string)));
            texts && patterns && serde_json::from_value::<MarkdownOptions>(value.clone()).is_ok_and(|options| markdown::checked_options(options).is_ok())
        }),
        "opacity" => within(f64::from(settings::MIN_OPACITY), f64::from(settings::MAX_OPACITY)),
        "textSize" => within(f64::from(settings::MIN_TEXT_SIZE), f64::from(settings::MAX_TEXT_SIZE)),
        // Only a lead time on offer.
        "reminderLead" => rounded(value).is_some_and(|minutes| settings::REMINDER_LEADS.iter().any(|lead| f64::from(*lead) == minutes)),
        // A minute of the day, 00:00 to 23:59.
        "morningSummaryMinutes" => within(0.0, f64::from(settings::LAST_MINUTE)),
        "hotkey" | "peekHotkey" => value.as_str().is_some_and(|text| hotkey::parse(text).is_ok()),
        "skin" => value.as_str().is_some_and(skins::is_plausible_id),
        "view" => serde_json::from_value::<View>(value.clone()).is_ok_and(|view| view_ok(&view)),
        // No place at all is "keep where it is", which is nothing to restore.
        "geometry" => value.is_null() || serde_json::from_value::<SavedGeometry>(value.clone()).is_ok_and(|place| geometry_ok(&place)),
        "placements" => value.as_array().is_some_and(|list| {
            list.iter().all(|entry| serde_json::from_value::<Placement>(entry.clone()).is_ok_and(|each| geometry_ok(&each.geometry)))
        }),
        "google" | "microsoft" => value.is_null()
            || value.as_object().is_some_and(|object| match object.get("calendars") {
                None | Some(Value::Null) => true,
                Some(Value::Array(ids)) => ids.iter().all(Value::is_string),
                Some(_) => false,
            }),
        _ => false,
    }
}

fn view_ok(view: &View) -> bool {
    match view {
        View::Project { project_id } => project_id.len() <= MAX_TEXT && !project_id.chars().any(char::is_control),
        View::Filter { query, name } => {
            query.len() <= 1_000
                && !query.chars().any(char::is_control)
                && name.as_ref().is_none_or(|name| name.len() <= MAX_TEXT && !name.chars().any(char::is_control))
        }
        _ => true,
    }
}

fn geometry_ok(place: &SavedGeometry) -> bool {
    let sane = |number: f64| number.is_finite() && (-MAX_PIXELS..=MAX_PIXELS).contains(&number);
    sane(place.dx)
        && sane(place.dy)
        && sane(place.width)
        && sane(place.height)
        && place.monitor.len() <= MAX_TEXT
        && !place.monitor.chars().any(char::is_control)
        && place.screen.as_ref().is_none_or(|screen| screen.len() <= MAX_TEXT && !screen.chars().any(char::is_control))
}

fn read_notion(value: &Value) -> NotionIn {
    let Some(object) = value.as_object() else {
        return if value.is_null() { NotionIn::Missing } else { NotionIn::Invalid };
    };
    match object.get("mapping") {
        None | Some(Value::Null) => NotionIn::Missing,
        Some(mapping) => match serde_json::from_value::<NotionMapping>(mapping.clone()) {
            Ok(parsed) if mapping_sane(&parsed) => NotionIn::Valid(parsed),
            _ => NotionIn::Invalid,
        },
    }
}

/// The shape of a mapping beyond what serde checks: ids present, no long or
/// odd text anywhere in it.
fn mapping_sane(mapping: &NotionMapping) -> bool {
    if mapping.data_source_id.trim().is_empty() || mapping.database_id.trim().is_empty() {
        return false;
    }
    fn texts_ok(value: &Value) -> bool {
        match value {
            Value::String(text) => text.len() <= MAX_TEXT && !text.chars().any(char::is_control),
            Value::Array(list) => list.len() <= 200 && list.iter().all(texts_ok),
            Value::Object(object) => object.len() <= 50 && object.values().all(texts_ok),
            _ => true,
        }
    }
    serde_json::to_value(mapping).is_ok_and(|value| texts_ok(&value))
}

fn tidy_hotkey(text: &str) -> String {
    hotkey::parse(text).ok().flatten().map(|combination| combination.to_string()).unwrap_or_default()
}

impl Checked {
    /// What restoring does about the shown sources, given the sources that are
    /// connected on this PC: the file's list kept to those, in
    /// `SourceKind::ALL` order, new tasks going where the file says if that
    /// source remains, else to the first. A file without the list changes
    /// nothing, as a backup from 0.18.0 or older never did.
    pub fn sources_in(&self, connected: &[SourceKind]) -> SourcesIn {
        let ShownIn::Listed(listed) = &self.file_shown else {
            return SourcesIn::Unchanged;
        };
        let kinds: Vec<SourceKind> = SourceKind::ALL.into_iter().filter(|kind| listed.contains(kind) && connected.contains(kind)).collect();
        let Some(first) = kinds.first().copied() else {
            return SourcesIn::NoneConnected;
        };
        let default = self.file_source.filter(|kind| kinds.contains(kind)).unwrap_or(first);
        SourcesIn::Show { kinds, default }
    }

    /// The settings after applying: the current ones with every usable field
    /// of the file laid over. The source never changes here (`sources_in` is
    /// the rule for the sources).
    pub fn merged(&self, current: &Settings) -> Settings {
        let mut next = current.clone();
        let patch = &self.patch;
        let has = |key: &str| self.present.contains(key);
        if has("locked") {
            next.locked = patch.locked;
        }
        if has("opacity") {
            next.opacity = patch.opacity;
        }
        if has("textSize") {
            next.text_size = patch.text_size;
        }
        if has("compact") {
            next.compact = patch.compact;
        }
        if has("reminders") {
            next.reminders = patch.reminders;
        }
        if has("reminderLead") {
            next.reminder_lead = patch.reminder_lead;
        }
        if has("morningSummary") {
            next.morning_summary = patch.morning_summary;
        }
        if has("morningSummaryMinutes") {
            next.morning_summary_minutes = patch.morning_summary_minutes;
        }
        if has("skin") {
            next.skin = patch.skin.clone();
        }
        if has("hotkey") {
            next.hotkey = patch.hotkey.clone();
        }
        if has("peekHotkey") {
            next.peek_hotkey = patch.peek_hotkey.clone();
        }
        if has("view") {
            // A project or a filter belongs to the service the backup was made
            // with; it is restored only for the same one.
            let belongs = matches!(patch.view, View::Project { .. } | View::Filter { .. });
            if !belongs || self.file_source == Some(current.source) {
                next.view = patch.view.clone();
            }
        }
        if has("geometry") && patch.geometry.is_some() {
            next.geometry = patch.geometry.clone();
        }
        if has("placements") && !patch.placements.is_empty() {
            next.placements = patch.placements.clone();
        }
        if has("google") && patch.google != GoogleSettings::default() {
            next.google.calendars = patch.google.calendars.clone();
        }
        if has("microsoft") && patch.microsoft != MicrosoftSettings::default() {
            next.microsoft.calendars = patch.microsoft.calendars.clone();
        }
        if has("markdown") {
            if let Ok(options) = markdown::checked_options(patch.markdown.clone()) {
                next.markdown = options;
            }
        }
        if has("parseAddText") {
            next.parse_add_text = patch.parse_add_text;
        }
        if has("checkForUpdates") {
            next.check_for_updates = patch.check_for_updates;
        }
        if let NotionIn::Valid(mapping) = &self.notion {
            next.notion.mapping = Some(mapping.clone());
        }
        // Whatever the file said, the source stays.
        next.source = current.source;
        next.visible = current.visible;
        next.collapsed_groups = current.collapsed_groups.clone();
        next
    }

    fn skin_files(&self) -> Vec<Vec<u8>> {
        self.skins.iter().filter_map(|skin| skin.bytes.clone()).collect()
    }
}

// ---------------------------------------------------------------------------
// The preview

/// What applying `checked` would change. `skins_dir` tells which skins would
/// replace one that is installed, and `connected` which sources the shown
/// ones may be kept to.
pub fn preview(current: &Settings, checked: &Checked, skins_dir: &Path, file: &str, connected: &[SourceKind]) -> BackupPreview {
    let next = checked.merged(current);
    let mut ignored = checked.ignored.clone();
    let mut changes = Vec::new();
    let mut push = |setting: &str, from: String, to: String| {
        if from != to {
            changes.push(Change { setting: setting.into(), from, to });
        }
    };
    push("Glass opacity", percent(current.opacity.into()), percent(next.opacity.into()));
    push("Width", width_text(current), width_text(&next));
    push("Text size", percent(current.text_size), percent(next.text_size));
    push("Compact", on_off(current.compact), on_off(next.compact));
    push("Reminders", on_off(current.reminders), on_off(next.reminders));
    push("Reminder lead time", lead_text(current.reminder_lead), lead_text(next.reminder_lead));
    push("Morning summary", on_off(current.morning_summary), on_off(next.morning_summary));
    push("Morning summary time", clock_text(current.morning_summary_minutes), clock_text(next.morning_summary_minutes));
    push("Quick add hotkey", hotkey_text(&current.hotkey), hotkey_text(&next.hotkey));
    push("Peek hotkey", hotkey_text(&current.peek_hotkey), hotkey_text(&next.peek_hotkey));
    push("Skin", skin_text(&current.skin), skin_text(&next.skin));
    push("View", view_text(&current.view), view_text(&next.view));
    if place_differs(current, &next) {
        push("Place on screen", "now".into(), "changes".into());
    }
    let (calendars_from, calendars_to) = calendars_pair(&current.google.calendars, &next.google.calendars);
    push("Calendars shown", calendars_from, calendars_to);
    let (outlook_from, outlook_to) = calendars_pair(&current.microsoft.calendars, &next.microsoft.calendars);
    push("Outlook calendars shown", outlook_from, outlook_to);
    push("Locked", on_off(current.locked), on_off(next.locked));
    push("Reading the add text", on_off(current.parse_add_text), on_off(next.parse_add_text));
    push("Check for updates automatically", on_off(current.check_for_updates), on_off(next.check_for_updates));
    push("Markdown notes options", markdown_text(&current.markdown), markdown_text(&next.markdown));
    match checked.sources_in(connected) {
        SourcesIn::Unchanged => {}
        SourcesIn::NoneConnected => ignored.push(format!("{SHOWN_LABEL} (none is connected here)")),
        SourcesIn::Show { kinds, default } => {
            let shown_now = current.shown();
            let default_now = if shown_now.contains(&current.source) { current.source } else { shown_now[0] };
            push(SHOWN_LABEL, names_text(&shown_now), names_text(&kinds));
            push("New tasks go to", default_now.name().into(), default.name().into());
        }
    }

    let skins = checked
        .skins
        .iter()
        .map(|skin| SkinPreview {
            name: skin.name.clone(),
            file: skin.file.clone(),
            ok: skin.ok(),
            problem: skin.problem.clone(),
            replaces: skin.ok() && skins_dir.join(&skin.file).exists(),
        })
        .collect();
    let notion_mapping = match &checked.notion {
        NotionIn::Missing => NotionMappingChange::None,
        NotionIn::Invalid => NotionMappingChange::Invalid,
        NotionIn::Valid(mapping) if current.notion.mapping.as_ref() == Some(mapping) => NotionMappingChange::Same,
        NotionIn::Valid(_) => NotionMappingChange::New,
    };
    BackupPreview {
        file: clean(file, 80),
        app: checked.app.clone(),
        exported_at: checked.exported_at.clone(),
        changes,
        skins,
        notion_mapping,
        // Google's and Outlook's together.
        calendars: [("google", &checked.patch.google.calendars), ("microsoft", &checked.patch.microsoft.calendars)]
            .iter()
            .filter(|(key, _)| checked.present.contains(key))
            .map(|(_, ids)| ids.len() as u32)
            .sum(),
        ignored,
        source_note: Some("Only sources connected on this PC are shown; a backup never connects or signs in.".into()),
    }
}

/// The sources' names for the preview: "Todoist, Notion".
fn names_text(kinds: &[SourceKind]) -> String {
    kinds.iter().map(|kind| kind.name()).collect::<Vec<_>>().join(", ")
}

/// The Markdown options in a few words: the inbox, its heading, how many
/// patterns, the tag filter. Never the folder, which no backup holds.
fn markdown_text(options: &MarkdownOptions) -> String {
    let mut parts = vec![format!("inbox {}", clean(&options.inbox, ECHO))];
    if !options.heading.is_empty() {
        parts.push(format!("under {}", clean(&options.heading, ECHO)));
    }
    match options.ignore.len() {
        0 => {}
        1 => parts.push("1 ignore pattern".to_string()),
        count => parts.push(format!("{count} ignore patterns")),
    }
    if !options.tag_filter.is_empty() {
        parts.push(format!("only {}", clean(&options.tag_filter, ECHO)));
    }
    parts.join(", ")
}

fn percent(value: u16) -> String {
    format!("{value}%")
}

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.into()
}

fn width_text(settings: &Settings) -> String {
    settings.geometry.as_ref().map_or_else(|| "default".to_string(), |place| format!("{} px", place.width.round()))
}

fn lead_text(minutes: u16) -> String {
    match minutes {
        0 => "at the time".into(),
        1 => "1 minute before".into(),
        minutes => format!("{minutes} minutes before"),
    }
}

/// A minute of the day as a 24-hour clock reads it: 480 is "08:00".
fn clock_text(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn hotkey_text(combination: &str) -> String {
    match tidy_hotkey(combination) {
        tidy if tidy.is_empty() => "off".into(),
        tidy => tidy,
    }
}

fn skin_text(id: &str) -> String {
    if let Some(name) = id.strip_prefix("builtin:") {
        let mut letters = name.chars();
        return letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect());
    }
    id.strip_prefix("installed:").map_or_else(|| id.to_string(), |stem| format!("{stem} (installed)"))
}

fn view_text(view: &View) -> String {
    match view {
        View::Today => "Today".into(),
        View::Day => "Timeline".into(),
        View::Upcoming => "Upcoming".into(),
        View::Projects => "Projects".into(),
        View::Project { .. } => "One project".into(),
        View::Filter { name: Some(name), .. } => format!("Filter {}", clean(name, ECHO)),
        View::Filter { .. } => "A filter".into(),
    }
}

/// Where the widget sits differs (the width has a line of its own).
fn place_differs(from: &Settings, to: &Settings) -> bool {
    let same_corner = match (&from.geometry, &to.geometry) {
        (Some(a), Some(b)) => SavedGeometry { width: 0.0, ..a.clone() } == SavedGeometry { width: 0.0, ..b.clone() },
        (a, b) => a.is_none() == b.is_none(),
    };
    !same_corner || from.placements != to.placements
}

/// How many calendars are shown now and after: "2" and "3"; when the count
/// stays and the calendars do not, the second reads "2 (other ones)".
fn calendars_pair(from: &[String], to: &[String]) -> (String, String) {
    let (before, after) = (from.len(), to.len());
    let same_list = from == to;
    let after_text = if before == after && !same_list { format!("{after} (other ones)") } else { after.to_string() };
    (before.to_string(), after_text)
}

// ---------------------------------------------------------------------------
// Writing a backup

/// The backup as a JSON value: the settings as they are and every installed
/// skin that passes the checker.
pub fn export_document(settings: &Settings, skins: Vec<(String, Value)>, now: SystemTime) -> Value {
    let skins: Vec<Value> = skins.into_iter().map(|(file, content)| json!({ "file": file, "content": content })).collect();
    let current = settings;
    let mut settings = serde_json::to_value(current).unwrap_or_else(|_| json!({}));
    if let Some(fields) = settings.as_object_mut() {
        for key in NOT_EXPORTED {
            fields.remove(key);
        }
        // Always written, whatever the file holds: the sources shown as they
        // are now (a settings file from before there were several has no
        // list), and the one new tasks go to, which is among them.
        let shown = current.shown();
        let default = if shown.contains(&current.source) { current.source } else { shown[0] };
        fields.insert("source".into(), serde_json::to_value(default).unwrap_or(Value::Null));
        fields.insert("shownSources".into(), serde_json::to_value(&shown).unwrap_or_else(|_| json!([])));
    }
    json!({
        "format": FORMAT,
        "version": VERSION,
        "app": env!("CARGO_PKG_VERSION"),
        "exportedAt": rfc3339(now),
        "settings": settings,
        "skins": skins,
    })
}

/// The installed skins as (file name, contents). A file that does not pass
/// the checker is left out: a backup holds nothing it would refuse itself.
pub fn installed_skins(dir: &Path) -> Vec<(String, Value)> {
    skins::installed_files(dir)
        .into_iter()
        .filter_map(|(stem, path)| {
            let bytes = skins::read_file(&path).ok()?;
            skins::parse(&bytes).ok()?;
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
            let content: Value = serde_json::from_slice(bytes).ok()?;
            Some((format!("{stem}{}", skins::EXTENSION), content))
        })
        .collect()
}

/// "2026-11-12T09:30:00Z" for a moment, in UTC.
pub fn rfc3339(moment: SystemTime) -> String {
    let seconds = moment.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());
    let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
    let of_day = seconds % 86_400;
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", of_day / 3600, of_day % 3600 / 60, of_day % 60)
}

/// "2026-11-12" for the suggested file name.
fn date_of(moment: SystemTime) -> String {
    rfc3339(moment)[..10].to_string()
}

/// Days since 1970-01-01 to a calendar date (the proleptic Gregorian one).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_part + 2) / 5 + 1) as u32;
    let month = if month_part < 10 { month_part + 3 } else { month_part - 9 } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The name the save dialog suggests.
pub fn default_file_name(moment: SystemTime) -> String {
    format!("Tickpane backup {}{EXTENSION}", date_of(moment))
}

// ---------------------------------------------------------------------------
// Files

/// Reads a backup file, refusing one over `MAX_BYTES` without reading more of it.
fn read_file(path: &str) -> Result<Vec<u8>, String> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err("Choose the backup file again.".into());
    }
    // Windows will not open a folder as a file, with an error that says nothing useful.
    if path.is_dir() {
        return Err("That is a folder, not a backup file.".into());
    }
    let file = File::open(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => "The file is missing.".to_string(),
        _ => format!("The file could not be read ({}).", error.kind()),
    })?;
    if file.metadata().is_ok_and(|metadata| !metadata.is_file()) {
        return Err("That is a folder, not a backup file.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("The file could not be read ({}).", error.kind()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The file is larger than 2 MB, which no Tickpane backup is.".into());
    }
    Ok(bytes)
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The file's bytes are the ones that were previewed.
fn unchanged_since_preview(previewed: Option<[u8; 32]>, bytes: &[u8]) -> bool {
    previewed == Some(hash(bytes))
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Writes through a temporary file, so a crash leaves no half a backup.
fn write_file(path: &Path, text: &str) -> io::Result<()> {
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

fn settings_window_handle(app: &AppHandle) -> isize {
    app.get_webview_window(settings_window::LABEL)
        .and_then(|window| window.hwnd().ok())
        .map_or(0, |hwnd| hwnd.0 as isize)
}

// ---------------------------------------------------------------------------
// The commands

/// Asks where to save and writes the backup there. The saved file's name, or
/// `None` when the dialog was cancelled.
#[tauri::command]
pub async fn export_backup(app: AppHandle) -> Result<Option<String>, String> {
    let now = SystemTime::now();
    let owner = settings_window_handle(&app);
    let Some(chosen) = skins::save_backup_file(owner, default_file_name(now)).await? else {
        return Ok(None);
    };
    let state = app.state::<AppState>();
    let document = export_document(&state.settings(), installed_skins(state.skins_dir()), now);
    let text = serde_json::to_string_pretty(&document).map_err(|_| "The backup could not be made.".to_string())?;
    write_file(Path::new(&chosen), &text).map_err(|error| format!("The backup could not be saved ({}).", error.kind()))?;
    let skin_count = document["skins"].as_array().map_or(0, Vec::len);
    diagnostics::info("backup", &format!("exported with {skin_count} skins"));
    Ok(Some(file_name(&chosen)))
}

/// The open dialog for a backup file: the path chosen, or `None`.
#[tauri::command]
pub async fn pick_backup(app: AppHandle) -> Result<Option<String>, String> {
    skins::pick_backup_file(settings_window_handle(&app)).await
}

/// Reads and checks a backup file and says what applying it would change.
#[tauri::command]
pub async fn preview_backup(app: AppHandle, path: String) -> Result<BackupPreview, String> {
    let state = app.state::<AppState>();
    state.set_backup_hash(None);
    let bytes = read_file(&path)?;
    let checked = read_untrusted(&bytes).inspect_err(|_| diagnostics::warn("backup", "a file was refused"))?;
    let connected = connected_sources(&app);
    let preview = preview(&state.settings(), &checked, state.skins_dir(), &file_name(&path), &connected);
    state.set_backup_hash(Some(hash(&bytes)));
    diagnostics::info(
        "backup",
        &format!(
            "previewed: {} changes, {} skins, {} ignored",
            preview.changes.len(),
            preview.skins.len(),
            preview.ignored.len()
        ),
    );
    Ok(preview)
}

/// The sources that have a sign-in or folder on this PC.
fn connected_sources(app: &AppHandle) -> Vec<SourceKind> {
    app.state::<SyncEngine>().source_infos().into_iter().filter(|info| info.connected).map(|info| info.kind).collect()
}

/// Puts the restored shown sources in use through the hub, as the settings
/// screen does (`set_shown_sources` in main.rs): when the shown set or the
/// default changed, even if a refusal came after some source was hidden, the
/// settings and the pages are told on the main thread. A refusal (ticked
/// tasks that could not be sent, say) is the note returned; the rest of the
/// backup is applied already.
async fn apply_shown(app: &AppHandle, kinds: Vec<SourceKind>, default: SourceKind) -> Option<String> {
    let engine = app.state::<SyncEngine>();
    let before = (engine.shown(), engine.default_kind());
    let result = engine.set_shown(app, kinds, default).await;
    if (engine.shown(), engine.default_kind()) != before {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || app::after_shown_change(&handle));
    }
    result.err().map(|error| format!("Changing the sources shown stopped: {error}"))
}

/// Applies the backup that was previewed, if the file is still the same.
#[tauri::command]
pub async fn apply_backup(app: AppHandle, path: String) -> Result<Option<String>, String> {
    let state = app.state::<AppState>();
    // Restored already, or never previewed: the preview comes first.
    if state.backup_hash().is_none() {
        return Err("Choose the file with Import… again to see what it would change, then restore it.".into());
    }
    let bytes = read_file(&path)?;
    if !unchanged_since_preview(state.backup_hash(), &bytes) {
        return Err("The file changed since the preview. Choose it again.".into());
    }
    let checked = read_untrusted(&bytes)?;
    // Once is enough: a second apply needs a new preview.
    state.set_backup_hash(None);
    let merged = checked.merged(&state.settings());

    // Whether the mapping can be checked against Notion: only with Notion connected.
    let notion_connected = app.state::<SyncEngine>().source_infos().iter().any(|info| info.kind == SourceKind::Notion && info.connected);
    let new_mapping = merged.notion.mapping.clone().filter(|mapping| state.settings().notion.mapping.as_ref() != Some(mapping));

    let (sender, receiver) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    let restore = Restore { settings: merged, skins: checked.skin_files(), keep_notion_mapping: !notion_connected };
    app.run_on_main_thread(move || {
        let _ = sender.send(app::restore_backup(&handle, restore));
    })
    .map_err(|_| "The backup could not be applied.".to_string())?;
    let mut notes = receiver.await.map_err(|_| "The backup could not be applied.".to_string())?;

    // The shown sources, only when the file lists them, and only the connected ones.
    if let SourcesIn::Show { kinds, default } = checked.sources_in(&connected_sources(&app)) {
        notes.extend(apply_shown(&app, kinds, default).await);
    }

    if let (true, Some(mapping)) = (notion_connected, new_mapping) {
        // Notion has to find the database as the mapping says before it is put in use.
        match app.state::<SyncEngine>().set_notion_mapping(&app, mapping.clone()).await {
            Ok(()) => {
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || app::set_notion_mapping(&handle, mapping));
            }
            Err(error) => notes.push(format!("The Notion mapping was not applied: {error}")),
        }
    }
    diagnostics::info("backup", &format!("restored, {} things did not apply", notes.len()));
    Ok((!notes.is_empty()).then(|| notes.join(" ")))
}

#[cfg(test)]
mod tests;
