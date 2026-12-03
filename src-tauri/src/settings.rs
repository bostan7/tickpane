//! User settings, stored as JSON in the app's config folder
//! (`%APPDATA%\com.bostan7.tickpane\settings.json`).
//!
//! Every field has a default, so a file written by an older version, which
//! lacks the newer fields, loads with the widget looking and sitting exactly
//! as that version left it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::geometry::{self, Placement, SavedGeometry};
use crate::hotkey;
use crate::skins;
use crate::source::markdown::MarkdownOptions;
use crate::source::notion::NotionMapping;
use crate::source::SourceKind;

/// The glass the widget has always had: 60% of the way to a solid colour.
pub const DEFAULT_OPACITY: u8 = 60;
/// Much below this, text on the glass stops being readable over most wallpapers.
pub const MIN_OPACITY: u8 = 20;
pub const MAX_OPACITY: u8 = 100;
// Text sizes are in percent of the normal size.
pub const DEFAULT_TEXT_SIZE: u16 = 100;
pub const MIN_TEXT_SIZE: u16 = 80;
pub const MAX_TEXT_SIZE: u16 = 150;
/// How long before a task's time its reminder can come, in minutes: at the
/// time, or so many minutes before.
pub const REMINDER_LEADS: [u16; 6] = [0, 5, 10, 15, 30, 60];
/// When the morning summary comes until the user sets a time: 08:00, in
/// minutes after midnight.
pub const DEFAULT_SUMMARY_MINUTES: u16 = 480;
/// The last minute of a day, 23:59.
pub const LAST_MINUTE: u16 = 1439;

/// Which list the widget shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum View {
    /// Due today, plus anything overdue.
    #[default]
    Today,
    /// Today as a timeline: the same tasks as Today, with the day's events,
    /// by time ("Timeline" on the page). A version from before it reads
    /// `{"kind":"day"}` as Today (`view_or_default`).
    Day,
    /// The next seven days by day, then tasks with no date.
    Upcoming,
    /// Every open task, grouped by project.
    Projects,
    Project {
        project_id: String,
    },
    /// A Todoist filter query; `name` is set when it came from a saved filter.
    Filter {
        query: String,
        #[serde(default)]
        name: Option<String>,
    },
}

impl View {
    pub fn filter_query(&self) -> Option<String> {
        match self {
            View::Filter { query, .. } => Some(query.clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Position and size are frozen.
    pub locked: bool,
    /// False when the user hid the widget from the tray.
    pub visible: bool,
    /// Where the widget was last placed; `None` until the user moves it. One
    /// that cannot be read is none, and the widget goes to its first place.
    #[serde(deserialize_with = "geometry_or_none")]
    pub geometry: Option<SavedGeometry>,
    /// Where the widget was placed on each arrangement of monitors it was
    /// moved on, most recent first, at most `geometry::MAX_PLACEMENTS`. When
    /// the monitors change, the one for the new arrangement becomes
    /// `geometry` (app.rs, `follow_layout`). A file from before it has none.
    #[serde(deserialize_with = "placements_or_none")]
    pub placements: Vec<Placement>,
    /// The view to come back to.
    #[serde(deserialize_with = "view_or_default")]
    pub view: View,
    /// Ids of the groups (projects, "No date") the user folded away.
    pub collapsed_groups: Vec<String>,
    /// The key combination that opens quick add from anywhere, written like
    /// "Ctrl+Alt+T" (see `hotkey::parse`). Empty for no hotkey.
    pub hotkey: String,
    /// The key combination that brings the widget in front of the windows
    /// until Esc or a click elsewhere, written the same way. Empty for none.
    pub peek_hotkey: String,
    /// How dense the widget's glass is, in percent: 100 is a solid colour, and
    /// less lets more of the desktop show through.
    #[serde(deserialize_with = "opacity_or_default")]
    pub opacity: u8,
    /// The size of everything the widget shows, in percent of the normal size.
    #[serde(deserialize_with = "text_size_or_default")]
    pub text_size: u16,
    /// The widget is folded down to its title and a count of its tasks.
    pub compact: bool,
    /// A Windows notification when a task with a time of day comes due.
    pub reminders: bool,
    /// How long before the task's time the notification comes, in minutes:
    /// one of `REMINDER_LEADS`, 0 being at the time.
    #[serde(deserialize_with = "lead_or_default")]
    pub reminder_lead: u16,
    /// A quiet notification once a day, at `morning_summary_minutes`, saying
    /// what the day holds. A file from before it has it on.
    #[serde(deserialize_with = "on_unless_off")]
    pub morning_summary: bool,
    /// When the morning summary comes, in minutes after midnight (480 is
    /// 08:00). One past the day's last minute, or not a number, is 08:00.
    #[serde(deserialize_with = "summary_minutes_or_default")]
    pub morning_summary_minutes: u16,
    /// The skin in use: `builtin:<name>` or `installed:<file name>` (see skins.rs).
    #[serde(deserialize_with = "skin_or_default")]
    pub skin: String,
    /// Where the tasks come from. A file from before there was a choice has
    /// none, and stays with Todoist.
    #[serde(deserialize_with = "source_or_default")]
    pub source: SourceKind,
    /// The sources whose tasks the widget shows (`shown`), each once, in
    /// `SourceKind::ALL` order. A file from before there were several has
    /// none, and shows `source` alone; it gets the list only once the user
    /// changes what is shown (`shown_to_keep`). `source` is where new tasks
    /// go, and is always one of them.
    #[serde(deserialize_with = "kinds_or_none", skip_serializing_if = "Vec::is_empty")]
    pub shown_sources: Vec<SourceKind>,
    /// What Tickpane keeps about Notion that is not secret.
    #[serde(deserialize_with = "notion_or_default")]
    pub notion: NotionSettings,
    /// What Tickpane keeps about Google that is not secret.
    #[serde(deserialize_with = "google_or_default")]
    pub google: GoogleSettings,
    /// What Tickpane keeps about Microsoft that is not secret.
    #[serde(deserialize_with = "microsoft_or_default")]
    pub microsoft: MicrosoftSettings,
    /// The Markdown notes' options (the folder itself is not here: it is the
    /// source's secret, in `local-sources.json`).
    #[serde(deserialize_with = "markdown_or_default")]
    pub markdown: MarkdownOptions,
    /// Quick add reads dates, priorities, projects and labels out of the text
    /// for a source that does not read it itself; off, the text is the name.
    #[serde(deserialize_with = "on_unless_off")]
    pub parse_add_text: bool,
    /// Where the tasks are kept has been chosen: a source was connected once,
    /// or this install is from before there was a choice. A file without it
    /// (written by 0.15.0 or earlier) is an existing install, so anything but
    /// `false` is true. Only a first start that has not chosen yet has it
    /// false (`chosen_at_start`), and the widget offers its chooser then.
    /// Never in a backup (backup.rs).
    #[serde(deserialize_with = "on_unless_off")]
    pub source_chosen: bool,
    /// Look for a new version of Tickpane about once a day (updates.rs); off,
    /// only "Check now" in Settings does. A file from before it has it on.
    #[serde(deserialize_with = "on_unless_off")]
    pub check_for_updates: bool,
}

impl Settings {
    /// The sources whose tasks the widget shows: the list, each once in
    /// `SourceKind::ALL` order, or `source` alone when there is none. When
    /// `source` is not among them, new tasks go to the first (the engine
    /// settles that, `sync::SyncEngine::new`).
    pub fn shown(&self) -> Vec<SourceKind> {
        let listed: Vec<SourceKind> = SourceKind::ALL.into_iter().filter(|kind| self.shown_sources.contains(kind)).collect();
        if listed.is_empty() {
            vec![self.source]
        } else {
            listed
        }
    }
}

/// What the settings keep as the shown sources once the user has changed
/// them to `shown`: the list as it is, except that one source shown alone
/// while the file had no list (`before` empty) keeps the file without one,
/// so that an install that never showed two sources never gets the key.
pub fn shown_to_keep(before: &[SourceKind], shown: &[SourceKind]) -> Vec<SourceKind> {
    if before.is_empty() && shown.len() <= 1 {
        Vec::new()
    } else {
        shown.to_vec()
    }
}

/// A list of sources that cannot be read is none; a source this version does
/// not know, or something that is not a source, is left out, and each one
/// is kept once, in `SourceKind::ALL` order.
fn kinds_or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<SourceKind>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let listed: Vec<SourceKind> = value
        .as_ref()
        .and_then(serde_json::Value::as_array)
        .map(|items| items.iter().filter_map(|item| serde_json::from_value::<SourceKind>(item.clone()).ok()).collect())
        .unwrap_or_default();
    Ok(SourceKind::ALL.into_iter().filter(|kind| listed.contains(kind)).collect())
}

/// Whether where the tasks are kept counts as chosen at this start: a source
/// with a saved secret always does; else what the settings file said, and a
/// first run (no settings file) has not chosen.
pub fn chosen_at_start(first_run: bool, chosen_in_file: bool, any_connected: bool) -> bool {
    any_connected || (!first_run && chosen_in_file)
}

/// Markdown options that cannot be read at all are the defaults; a field
/// that cannot be read is its default, the others stay.
fn markdown_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<MarkdownOptions, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default())
}

/// Anything but `false` is on: the switch is on unless the user turned it off.
fn on_unless_off<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| value.as_bool()).unwrap_or(true))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GoogleSettings {
    /// The calendars whose events the widget shows, by Google's id. They stay
    /// when signing out, so that signing in again (which Google asks for every
    /// week while the user's Cloud app is in Testing) shows the same ones.
    #[serde(deserialize_with = "calendars_or_none")]
    pub calendars: Vec<String>,
}

/// Settings for Google that cannot be read are the defaults; the rest stays.
fn google_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<GoogleSettings, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MicrosoftSettings {
    /// The Outlook calendars whose events the widget shows, by Graph's id.
    /// They stay when signing out, so that signing in again shows the same ones.
    #[serde(deserialize_with = "calendars_or_none")]
    pub calendars: Vec<String>,
}

/// Settings for Microsoft that cannot be read are the defaults; the rest stays.
fn microsoft_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<MicrosoftSettings, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default())
}

/// At most this many calendars are kept, each id at most this long.
const MAX_CALENDARS: usize = 100;
const MAX_CALENDAR_ID: usize = 1024;

/// The calendar ids the pages chose, as they are kept: each once, in the
/// order given, without the empty, the overlong or those with control characters.
pub fn calendar_ids(ids: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for id in ids {
        let id = id.trim().to_string();
        let usable = !id.is_empty() && id.len() <= MAX_CALENDAR_ID && !id.chars().any(char::is_control);
        if usable && !kept.contains(&id) && kept.len() < MAX_CALENDARS {
            kept.push(id);
        }
    }
    kept
}

/// A list of calendars that cannot be read is none; an id that is not text is left out.
fn calendars_or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let ids = value.as_ref().and_then(serde_json::Value::as_array).map(|ids| ids.iter().filter_map(serde_json::Value::as_str).map(str::to_string).collect());
    Ok(ids.unwrap_or_default())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NotionSettings {
    /// The database the tasks are read from and what its properties stand
    /// for. It stays when Notion is disconnected, so a new token goes straight
    /// back to the same database.
    #[serde(deserialize_with = "mapping_or_none")]
    pub mapping: Option<NotionMapping>,
}

/// A source this version does not know, or something that is not a source
/// at all, is read as Todoist; the other settings stay.
fn source_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SourceKind, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default())
}

fn notion_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<NotionSettings, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default())
}

/// A mapping that cannot be read is no mapping: Settings asks for one again.
fn mapping_or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<NotionMapping>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// A placement that cannot be read is none; the other settings stay.
fn geometry_or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<SavedGeometry>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// The longest layout key kept. Eight monitors make one of about 300 characters.
const MAX_LAYOUT_KEY: usize = 1024;

/// A list of placements that cannot be read is none. An entry that cannot be
/// read, has no layout that could be a layout key, or is for the same layout
/// as one before it is left out, and only the first `MAX_PLACEMENTS` are kept.
fn placements_or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Placement>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let entries = value.as_ref().and_then(serde_json::Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut kept: Vec<Placement> = Vec::new();
    for entry in entries {
        let Ok(placement) = serde_json::from_value::<Placement>(entry.clone()) else {
            continue;
        };
        let layout = &placement.layout;
        let usable = !layout.trim().is_empty() && layout.len() <= MAX_LAYOUT_KEY && !layout.chars().any(char::is_control);
        if usable && !kept.iter().any(|earlier| earlier.layout == *layout) {
            kept.push(placement);
        }
        if kept.len() == geometry::MAX_PLACEMENTS {
            break;
        }
    }
    Ok(kept)
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            // Unlocked on first run so the widget can be dragged into place.
            locked: false,
            visible: true,
            geometry: None,
            placements: Vec::new(),
            view: View::default(),
            collapsed_groups: Vec::new(),
            hotkey: hotkey::DEFAULT.to_string(),
            peek_hotkey: hotkey::PEEK_DEFAULT.to_string(),
            opacity: DEFAULT_OPACITY,
            text_size: DEFAULT_TEXT_SIZE,
            compact: false,
            reminders: true,
            reminder_lead: 0,
            morning_summary: true,
            morning_summary_minutes: DEFAULT_SUMMARY_MINUTES,
            skin: skins::DEFAULT_ID.to_string(),
            source: SourceKind::Todoist,
            shown_sources: Vec::new(),
            notion: NotionSettings::default(),
            google: GoogleSettings::default(),
            microsoft: MicrosoftSettings::default(),
            markdown: MarkdownOptions::default(),
            parse_add_text: true,
            // The defaults stand in for an unreadable file too, which is an
            // existing install's; a first run is settled by `chosen_at_start`.
            source_chosen: true,
            check_for_updates: true,
        }
    }
}

/// A skin id this version could not hold, or something that is not an id at
/// all, is read as Default; the other settings stay.
fn skin_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .filter(|id| skins::is_plausible_id(id))
        .map_or_else(|| skins::DEFAULT_ID.to_string(), str::to_string))
}

pub fn clamp_opacity(percent: u8) -> u8 {
    percent.clamp(MIN_OPACITY, MAX_OPACITY)
}

/// The lead time on offer nearest to `minutes`, the shorter one when two are as near.
pub fn nearest_lead(minutes: u16) -> u16 {
    REMINDER_LEADS.into_iter().min_by_key(|lead| (lead.abs_diff(minutes), *lead)).unwrap_or(0)
}

/// A lead time edited by hand to something not on offer becomes the nearest
/// one; anything that is not a number, the default.
fn lead_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    Ok(number(deserializer)?.map_or(0, |minutes| nearest_lead(minutes.clamp(0.0, f64::from(u16::MAX)) as u16)))
}

/// A time for the morning summary as it is kept: a minute of the day, 0 to
/// 1439; any other is 08:00.
pub fn summary_minutes(minutes: u16) -> u16 {
    if minutes <= LAST_MINUTE {
        minutes
    } else {
        DEFAULT_SUMMARY_MINUTES
    }
}

/// A summary time edited by hand: a whole minute of the day is kept, a
/// fraction rounded; anything else (out of the day, not a number) is 08:00.
fn summary_minutes_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    let minutes = number(deserializer)?.filter(|minutes| (0.0..=f64::from(LAST_MINUTE)).contains(minutes));
    Ok(minutes.map_or(DEFAULT_SUMMARY_MINUTES, |minutes| minutes as u16))
}

pub fn clamp_text_size(percent: u16) -> u16 {
    percent.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE)
}

/// A view this version does not know falls back to Today instead of discarding every setting.
fn view_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<View, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default())
}

/// A number outside the range is brought into it, and anything that is not a
/// number gives the default: one odd value must not cost every other setting.
fn opacity_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    let (lowest, highest) = (f64::from(MIN_OPACITY), f64::from(MAX_OPACITY));
    Ok(number(deserializer)?.map_or(DEFAULT_OPACITY, |percent| percent.clamp(lowest, highest) as u8))
}

fn text_size_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    let (lowest, highest) = (f64::from(MIN_TEXT_SIZE), f64::from(MAX_TEXT_SIZE));
    Ok(number(deserializer)?.map_or(DEFAULT_TEXT_SIZE, |percent| percent.clamp(lowest, highest) as u16))
}

fn number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| value.as_f64()).filter(|number| number.is_finite()).map(f64::round))
}

/// What `load` found.
#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    /// Set when there was a settings file that could not be used: what
    /// happened to it, as sentences for the user.
    pub problem: Option<String>,
    /// False when that file is still in place. Nothing may be saved then, or
    /// the file, which the user may want to repair, would be written over.
    pub writable: bool,
}

/// Reads the settings. With no file yet, these are the defaults.
///
/// A file that cannot be read is never replaced by defaults behind the user's
/// back: it is moved aside under another name, where it stays, and `problem`
/// says so. The user may have changed it by hand and will want it back.
pub fn load(path: &Path) -> Loaded {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Loaded { settings: Settings::default(), problem: None, writable: true };
        }
        Err(error) => return set_aside(path, &error.to_string()),
    };
    // Some editors on Windows put a byte-order mark first, which is not JSON.
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(settings) => Loaded { settings, problem: None, writable: true },
        Err(error) => set_aside(path, &error.to_string()),
    }
}

/// Starts from the defaults and keeps the unreadable file under another name.
fn set_aside(path: &Path, why: &str) -> Loaded {
    let folder = path.parent().unwrap_or(Path::new(".")).display();
    let start = format!("The settings file could not be read ({why}), so Tickpane started with its default settings.");
    let (problem, writable) = match keep_aside(path) {
        Ok(kept) => {
            let name = kept.file_name().unwrap_or_default().to_string_lossy();
            (format!("{start} The file was kept as {name} in {folder}."), true)
        }
        Err(error) => {
            let rest = format!(
                "It could not be moved aside either ({error}), so it stays where it is, and changes to the settings \
                 are not saved until it is repaired or deleted: {}.",
                path.display()
            );
            (format!("{start} {rest}"), false)
        }
    };
    Loaded { settings: Settings::default(), problem: Some(problem), writable }
}

/// Renames the file to the first name of this kind that is free:
/// `settings.unreadable.json`, `settings.unreadable-2.json`, and so on.
/// Also used for `focus.json` (src-tauri/src/focus.rs).
pub(crate) fn keep_aside(path: &Path) -> io::Result<PathBuf> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    for number in 1..=99 {
        let suffix = if number == 1 { String::new() } else { format!("-{number}") };
        let aside = path.with_file_name(format!("{stem}.unreadable{suffix}.json"));
        if !aside.exists() {
            fs::rename(path, &aside)?;
            return Ok(aside);
        }
    }
    Err(io::Error::other("too many unreadable files of this name have been kept already"))
}

/// Writes the settings through a temporary file, so a crash cannot leave half a file behind.
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder of the test's own, under the temporary folder.
    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("tickpane-settings-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn views_use_the_shape_the_page_sends() {
        let project: View = serde_json::from_str(r#"{"kind":"project","projectId":"p1"}"#).unwrap();
        assert_eq!(project, View::Project { project_id: "p1".into() });
        let filter = View::Filter { query: "p1 & today".into(), name: None };
        assert_eq!(serde_json::to_string(&filter).unwrap(), r#"{"kind":"filter","query":"p1 & today","name":null}"#);
        assert_eq!(serde_json::to_string(&View::Today).unwrap(), r#"{"kind":"today"}"#);
    }

    #[test]
    fn older_and_unknown_settings_still_load() {
        let old: Settings = serde_json::from_str(r#"{"locked":true,"visible":true,"geometry":null}"#).unwrap();
        assert!(old.locked);
        assert_eq!(old.view, View::Today);
        // Settings from before the hotkey existed get the default one.
        assert_eq!(old.hotkey, "Ctrl+Alt+T");
        let future: Settings = serde_json::from_str(r#"{"locked":true,"view":{"kind":"calendar"}}"#).unwrap();
        assert!(future.locked);
        assert_eq!(future.view, View::Today);
    }

    #[test]
    fn a_file_from_before_the_settings_screen_keeps_the_widget_as_it_was() {
        // What milestone 4 wrote: none of the fields the settings screen added.
        let text = r#"{
            "locked": true, "visible": true,
            "geometry": { "monitor": "\\\\.\\DISPLAY1", "anchorRight": true, "anchorBottom": false, "dx": 24.0, "dy": 24.0, "width": 360.0, "height": 520.0 },
            "view": { "kind": "upcoming" }, "collapsedGroups": ["undated"], "hotkey": "Ctrl+Alt+T"
        }"#;
        let old: Settings = serde_json::from_str(text).unwrap();
        assert_eq!(old.opacity, 60);
        assert_eq!(old.text_size, 100);
        assert!(!old.compact);
        // And what it did hold is untouched.
        let geometry = old.geometry.unwrap();
        assert_eq!((geometry.width, geometry.height, geometry.dx), (360.0, 520.0, 24.0));
        assert_eq!(old.view, View::Upcoming);
        assert_eq!(old.collapsed_groups, ["undated"]);
    }

    #[test]
    fn the_new_settings_are_written_and_read_back() {
        let changed = Settings { opacity: 85, text_size: 115, compact: true, ..Settings::default() };
        let text = serde_json::to_string(&changed).unwrap();
        assert!(text.contains(r#""opacity":85,"textSize":115,"compact":true"#), "{text}");
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!((back.opacity, back.text_size, back.compact), (85, 115, true));
    }

    #[test]
    fn odd_values_are_brought_into_range_without_losing_the_rest() {
        let low: Settings = serde_json::from_str(r#"{"locked":true,"opacity":3,"textSize":10}"#).unwrap();
        assert_eq!((low.opacity, low.text_size), (MIN_OPACITY, MIN_TEXT_SIZE));
        let high: Settings = serde_json::from_str(r#"{"opacity":500,"textSize":900.5}"#).unwrap();
        assert_eq!((high.opacity, high.text_size), (MAX_OPACITY, MAX_TEXT_SIZE));
        let fraction: Settings = serde_json::from_str(r#"{"opacity":72.6}"#).unwrap();
        assert_eq!(fraction.opacity, 73);
        // Not numbers at all: the defaults, and the other settings stay.
        let wrong: Settings = serde_json::from_str(r#"{"locked":true,"opacity":"dense","textSize":null}"#).unwrap();
        assert_eq!((wrong.opacity, wrong.text_size), (DEFAULT_OPACITY, DEFAULT_TEXT_SIZE));
        assert!(wrong.locked);
        assert_eq!((clamp_opacity(0), clamp_opacity(255), clamp_text_size(0), clamp_text_size(999)), (20, 100, 80, 150));
    }

    #[test]
    fn the_hotkey_is_kept_as_the_user_set_it() {
        let changed: Settings = serde_json::from_str(r#"{"hotkey":"Win+Shift+A"}"#).unwrap();
        assert_eq!(changed.hotkey, "Win+Shift+A");
        // Empty means the user wants no hotkey, which is not the same as never having chosen.
        let off: Settings = serde_json::from_str(r#"{"hotkey":""}"#).unwrap();
        assert_eq!(off.hotkey, "");
        assert!(serde_json::to_string(&Settings::default()).unwrap().contains(r#""hotkey":"Ctrl+Alt+T""#));
    }

    #[test]
    fn a_file_from_before_peeking_gets_the_peek_hotkey_and_keeps_its_own() {
        // What milestone 5 wrote: a quick add hotkey the user changed, no peek hotkey.
        let old: Settings = serde_json::from_str(r#"{"locked":true,"hotkey":"Ctrl+Alt+Y","compact":true}"#).unwrap();
        assert_eq!(old.peek_hotkey, hotkey::PEEK_DEFAULT);
        assert_eq!(old.hotkey, "Ctrl+Alt+Y");
        assert!(old.compact);

        let changed: Settings = serde_json::from_str(r#"{"peekHotkey":"Win+Shift+L"}"#).unwrap();
        assert_eq!(changed.peek_hotkey, "Win+Shift+L");
        let off: Settings = serde_json::from_str(r#"{"peekHotkey":""}"#).unwrap();
        assert_eq!(off.peek_hotkey, "");
        let written = serde_json::to_string(&Settings::default()).unwrap();
        assert!(written.contains(r#""peekHotkey":"Ctrl+Alt+W""#), "{written}");
    }

    #[test]
    fn reminders_are_on_by_default_and_come_at_the_time() {
        // What milestone 7 wrote: nothing about reminders.
        let old: Settings = serde_json::from_str(r#"{"locked":true,"hotkey":"Ctrl+Alt+Y","peekHotkey":"Ctrl+Alt+W"}"#).unwrap();
        assert!(old.reminders);
        assert_eq!(old.reminder_lead, 0);
        assert!(old.locked);

        let changed = Settings { reminders: false, reminder_lead: 15, ..Settings::default() };
        let text = serde_json::to_string(&changed).unwrap();
        assert!(text.contains(r#""reminders":false,"reminderLead":15"#), "{text}");
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!((back.reminders, back.reminder_lead), (false, 15));
    }

    #[test]
    fn the_morning_summary_is_on_at_eight_by_default_and_an_odd_time_is_eight() {
        // What 0.16.0 wrote: nothing about it.
        let old: Settings = serde_json::from_str(r#"{"locked":true,"reminders":false,"reminderLead":15}"#).unwrap();
        assert!(old.morning_summary);
        assert_eq!(old.morning_summary_minutes, 480);
        assert!(old.locked && !old.reminders);

        let changed = Settings { morning_summary: false, morning_summary_minutes: 450, ..Settings::default() };
        let text = serde_json::to_string(&changed).unwrap();
        assert!(text.contains(r#""reminderLead":0,"morningSummary":false,"morningSummaryMinutes":450"#), "{text}");
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!((back.morning_summary, back.morning_summary_minutes), (false, 450));

        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap();
        assert_eq!(read(r#"{"morningSummaryMinutes":0}"#).morning_summary_minutes, 0);
        assert_eq!(read(r#"{"morningSummaryMinutes":1439}"#).morning_summary_minutes, 1439);
        assert_eq!(read(r#"{"morningSummaryMinutes":419.6}"#).morning_summary_minutes, 420);
        // Past the day, before it, or not a number: 08:00, and nothing else is lost.
        for odd in ["1440", "99999", "-5", r#""07:30""#, "null", "[]", "true"] {
            let settings = read(&format!(r#"{{"locked":true,"morningSummaryMinutes":{odd}}}"#));
            assert_eq!(settings.morning_summary_minutes, 480, "{odd}");
            assert!(settings.locked, "{odd}");
        }
        // Only false switches it off.
        for odd in ["null", "0", r#""off""#] {
            assert!(read(&format!(r#"{{"morningSummary":{odd}}}"#)).morning_summary, "{odd}");
        }
        assert_eq!((summary_minutes(0), summary_minutes(1439), summary_minutes(1440), summary_minutes(u16::MAX)), (0, 1439, 480, 480));
    }

    #[test]
    fn the_timeline_view_is_kept_as_day() {
        assert_eq!(serde_json::to_string(&View::Day).unwrap(), r#"{"kind":"day"}"#);
        let settings: Settings = serde_json::from_str(r#"{"locked":true,"view":{"kind":"day"}}"#).unwrap();
        assert_eq!(settings.view, View::Day);
        assert_eq!(View::Day.filter_query(), None);
    }

    #[test]
    fn a_lead_time_not_on_offer_becomes_the_nearest_one() {
        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap().reminder_lead;
        assert_eq!(read(r#"{"reminderLead":20}"#), 15);
        assert_eq!(read(r#"{"reminderLead":45}"#), 30);
        assert_eq!(read(r#"{"reminderLead":600}"#), 60);
        assert_eq!(read(r#"{"reminderLead":-5}"#), 0);
        assert_eq!(read(r#"{"reminderLead":"soon"}"#), 0);
        assert_eq!(read(r#"{"reminderLead":10}"#), 10);
        assert!(REMINDER_LEADS.iter().all(|lead| nearest_lead(*lead) == *lead));
    }

    #[test]
    fn the_skin_is_default_until_chosen_and_an_odd_one_reads_as_default() {
        // What milestone 8 wrote: no skin.
        let old: Settings = serde_json::from_str(r#"{"locked":true,"reminderLead":15}"#).unwrap();
        assert_eq!(old.skin, "builtin:default");
        assert!(old.locked);
        assert_eq!(old.reminder_lead, 15);

        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap().skin;
        assert_eq!(read(r#"{"skin":"builtin:paper"}"#), "builtin:paper");
        assert_eq!(read(r#"{"skin":"installed:my-skin"}"#), "installed:my-skin");
        // Odd values: the default, and nothing else is lost.
        for odd in [
            r#""builtin:nonesuch""#,
            r#""installed:""#,
            r#""installed:../../secret""#,
            r#""installed:a\\b""#,
            r#""https://example.com/skin""#,
            r#""""#,
            "null",
            "42",
            "[1]",
            r#"{"id":"builtin:paper"}"#,
        ] {
            let settings: Settings = serde_json::from_str(&format!(r#"{{"locked":true,"skin":{odd}}}"#)).unwrap();
            assert_eq!(settings.skin, "builtin:default", "{odd}");
            assert!(settings.locked, "{odd}");
        }

        let written = serde_json::to_string(&Settings { skin: "builtin:contrast".into(), ..Settings::default() }).unwrap();
        assert!(written.contains(r#""skin":"builtin:contrast""#), "{written}");
        assert!(serde_json::to_string(&Settings::default()).unwrap().contains(r#""skin":"builtin:default""#));
    }

    #[test]
    fn a_file_from_before_sources_stays_with_todoist_and_odd_values_lose_nothing_else() {
        // What milestone 9 wrote: no source, no Notion.
        let old: Settings = serde_json::from_str(r#"{"locked":true,"skin":"builtin:paper"}"#).unwrap();
        assert_eq!(old.source, SourceKind::Todoist);
        assert_eq!(old.notion.mapping, None);
        assert_eq!(old.skin, "builtin:paper");

        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap();
        assert_eq!(read(r#"{"source":"notion"}"#).source, SourceKind::Notion);
        for odd in [r#""google""#, r#""Notion""#, "null", "7", r#"{"kind":"notion"}"#] {
            let settings = read(&format!(r#"{{"locked":true,"source":{odd}}}"#));
            assert_eq!(settings.source, SourceKind::Todoist, "{odd}");
            assert!(settings.locked, "{odd}");
        }
        // A mapping that cannot be read is none, and nothing else is lost.
        for odd in [r#"{"mapping":{"dataSourceId":"ds1"}}"#, r#"{"mapping":42}"#, "[]", "null", r#""notion""#] {
            let settings = read(&format!(r#"{{"locked":true,"source":"notion","notion":{odd}}}"#));
            assert_eq!(settings.notion.mapping, None, "{odd}");
            assert_eq!(settings.source, SourceKind::Notion, "{odd}");
            assert!(settings.locked, "{odd}");
        }
        let written = serde_json::to_string(&Settings::default()).unwrap();
        assert!(written.contains(r#""source":"todoist","notion":{"mapping":null}"#), "{written}");
    }

    #[test]
    fn the_chosen_calendars_are_kept_and_odd_values_lose_nothing_else() {
        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap();
        // A file from before Google: no calendars, and Google Tasks can be the source.
        assert_eq!(read(r#"{"locked":true}"#).google, GoogleSettings::default());
        assert_eq!(read(r#"{"source":"googletasks"}"#).source, SourceKind::GoogleTasks);
        let chosen = read(r#"{"google":{"calendars":["tickpane-test@example.com","en.romanian#holiday@group.v.calendar.google.com"]}}"#);
        assert_eq!(chosen.google.calendars, ["tickpane-test@example.com", "en.romanian#holiday@group.v.calendar.google.com"]);
        for odd in [r#"{"calendars":"x"}"#, r#"{"calendars":null}"#, "[]", "null", "7", r#""google""#] {
            let settings = read(&format!(r#"{{"locked":true,"source":"notion","google":{odd}}}"#));
            assert!(settings.google.calendars.is_empty(), "{odd}");
            assert!(settings.locked && settings.source == SourceKind::Notion, "{odd}");
        }
        assert_eq!(read(r#"{"google":{"calendars":["a",7,null,"b"]}}"#).google.calendars, ["a", "b"]);
        let written = serde_json::to_string(&Settings::default()).unwrap();
        assert!(written.contains(r#""google":{"calendars":[]}"#), "{written}");

        // What the pages choose is kept once each, without what cannot be an id.
        let given = ["work@example.com", " work@example.com ", "", "a\nb", &"x".repeat(1_025), "home@example.com"].map(str::to_string).to_vec();
        assert_eq!(calendar_ids(given), ["work@example.com", "home@example.com"]);
        assert_eq!(calendar_ids((0..150).map(|index| format!("c{index}")).collect()).len(), 100);
    }

    #[test]
    fn the_chosen_outlook_calendars_are_kept_and_odd_values_lose_nothing_else() {
        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap();
        // A file from before Microsoft: no calendars, and Microsoft To Do can be the source.
        assert_eq!(read(r#"{"locked":true}"#).microsoft, MicrosoftSettings::default());
        assert_eq!(read(r#"{"source":"microsofttodo"}"#).source, SourceKind::MicrosoftTodo);
        let chosen = read(r#"{"microsoft":{"calendars":["AAMkAGI2TGuLAAA=","AQMkADAwATM0MDAAMS1iNTcwLWI2NTEtMDACLTAwCgBGAAAD"]},"google":{"calendars":["g@example.com"]}}"#);
        assert_eq!(chosen.microsoft.calendars, ["AAMkAGI2TGuLAAA=", "AQMkADAwATM0MDAAMS1iNTcwLWI2NTEtMDACLTAwCgBGAAAD"]);
        assert_eq!(chosen.google.calendars, ["g@example.com"]);
        for odd in [r#"{"calendars":"x"}"#, r#"{"calendars":null}"#, "[]", "null", "7", r#""microsoft""#] {
            let settings = read(&format!(r#"{{"locked":true,"source":"notion","google":{{"calendars":["g"]}},"microsoft":{odd}}}"#));
            assert!(settings.microsoft.calendars.is_empty(), "{odd}");
            assert!(settings.locked && settings.source == SourceKind::Notion && settings.google.calendars == ["g"], "{odd}");
        }
        assert_eq!(read(r#"{"microsoft":{"calendars":["a",7,null,"b"]}}"#).microsoft.calendars, ["a", "b"]);
        let written = serde_json::to_string(&Settings::default()).unwrap();
        assert!(written.contains(r#""google":{"calendars":[]},"microsoft":{"calendars":[]}"#), "{written}");
    }

    #[test]
    fn a_notion_mapping_is_kept_as_the_page_sent_it() {
        let mapping = serde_json::json!({
            "dataSourceId": "ds1", "databaseId": "db1", "databaseName": "Tasks",
            "title": { "id": "title", "name": "Name" }, "date": { "id": "d%3A", "name": "Due" },
            "done": { "kind": "checkbox", "property": { "id": "x", "name": "Done" } },
            "priority": null, "project": { "kind": "select", "property": { "id": "p", "name": "Project" } },
            "tags": { "property": { "id": "t", "name": "Tags" } }
        });
        let text = serde_json::json!({ "source": "notion", "notion": { "mapping": mapping.clone() } }).to_string();
        let settings: Settings = serde_json::from_str(&text).unwrap();
        let kept = settings.notion.mapping.clone().unwrap();
        assert_eq!(kept.database_name, "Tasks");
        let back = serde_json::to_value(&settings).unwrap();
        assert_eq!(back["notion"]["mapping"], mapping);
        assert_eq!(back["source"], "notion");
    }

    fn placement(layout: &str, width: f64) -> serde_json::Value {
        serde_json::json!({
            "layout": layout,
            "geometry": { "monitor": "\\\\.\\DISPLAY1", "anchorRight": true, "anchorBottom": false, "dx": 24.0, "dy": 24.0, "width": width, "height": 520.0, "screen": "2560x1440@0,0" }
        })
    }

    #[test]
    fn placements_for_each_layout_are_kept_and_a_file_from_before_them_has_none() {
        // What milestone 11 wrote: a place, and no placements.
        let old: Settings = serde_json::from_str(
            r#"{"locked":true,"geometry":{"monitor":"\\\\.\\DISPLAY1","anchorRight":true,"anchorBottom":false,"dx":24.0,"dy":24.0,"width":400.0,"height":520.0}}"#,
        )
        .unwrap();
        assert!(old.placements.is_empty());
        assert_eq!(old.geometry.as_ref().map(|geometry| (geometry.width, geometry.screen.clone())), Some((400.0, None)));
        let written = serde_json::to_string(&Settings::default()).unwrap();
        assert!(written.contains(r#""geometry":null,"placements":[]"#), "{written}");

        let text = serde_json::json!({ "placements": [placement("docked", 360.0), placement("laptop", 300.0)] }).to_string();
        let settings: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(settings.placements.len(), 2);
        assert_eq!(settings.placements[1].layout, "laptop");
        assert_eq!(settings.placements[1].geometry.screen.as_deref(), Some("2560x1440@0,0"));
        let back = serde_json::to_value(&settings).unwrap();
        assert_eq!(back["placements"][0], placement("docked", 360.0));
    }

    #[test]
    fn placements_that_cannot_be_read_are_left_out_without_losing_the_rest() {
        let read = |placements: serde_json::Value| {
            let text = serde_json::json!({ "locked": true, "placements": placements }).to_string();
            serde_json::from_str::<Settings>(&text).unwrap()
        };
        for odd in [serde_json::json!("docked"), serde_json::json!(42), serde_json::json!({ "layout": "x" }), serde_json::Value::Null] {
            let settings = read(odd.clone());
            assert!(settings.placements.is_empty(), "{odd}");
            assert!(settings.locked, "{odd}");
        }
        // Each entry on its own: the broken, the empty layout, a control
        // character, an overlong key and a repeated layout go; the rest stay in order.
        let entries = serde_json::json!([
            placement("docked", 360.0),
            { "layout": "broken", "geometry": { "width": "wide" } },
            7,
            placement("", 360.0),
            placement("a\nb", 360.0),
            placement(&"x".repeat(1_025), 360.0),
            placement("docked", 500.0),
            placement("laptop", 300.0),
        ]);
        let settings = read(entries);
        let kept: Vec<(&str, f64)> = settings.placements.iter().map(|each| (each.layout.as_str(), each.geometry.width)).collect();
        assert_eq!(kept, [("docked", 360.0), ("laptop", 300.0)]);
        // At most eight, the most recent ones.
        let many = serde_json::Value::Array((0..12).map(|index| placement(&format!("layout {index}"), 360.0)).collect());
        let settings = read(many);
        assert_eq!(settings.placements.len(), geometry::MAX_PLACEMENTS);
        assert_eq!(settings.placements[7].layout, "layout 7");
    }

    #[test]
    fn a_place_that_cannot_be_read_is_none_and_the_other_settings_stay() {
        for odd in [r#""top right""#, "42", "[]", r#"{"monitor":"x"}"#, r#"{"monitor":1,"anchorRight":true}"#] {
            let settings: Settings = serde_json::from_str(&format!(r#"{{"locked":true,"compact":true,"geometry":{odd}}}"#)).unwrap();
            assert!(settings.geometry.is_none(), "{odd}");
            assert!(settings.locked && settings.compact, "{odd}");
        }
    }

    #[test]
    fn with_no_file_yet_the_defaults_are_used_and_nothing_is_wrong() {
        let path = scratch("fresh").join("settings.json");
        let loaded = load(&path);
        assert!(loaded.problem.is_none());
        assert!(loaded.writable);
        assert_eq!(loaded.settings.hotkey, hotkey::DEFAULT);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_file_saved_by_an_editor_with_a_byte_order_mark_still_loads() {
        let path = scratch("bom").join("settings.json");
        fs::write(&path, "\u{feff}{\"locked\":true,\"hotkey\":\"Ctrl+Alt+Y\"}").unwrap();
        let loaded = load(&path);
        // Had the mark made the file unreadable, every setting would have gone back to its default.
        assert!(loaded.problem.is_none());
        assert!(loaded.settings.locked);
        assert_eq!(loaded.settings.hotkey, "Ctrl+Alt+Y");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_kept_aside_and_the_user_is_told() {
        let folder = scratch("broken");
        let path = folder.join("settings.json");
        // A comma too few, as happens when a value is changed by hand.
        let by_hand = "{\n  \"locked\": true\n  \"hotkey\": \"Ctrl+Alt+Y\"\n}";
        fs::write(&path, by_hand).unwrap();

        let loaded = load(&path);
        assert_eq!(loaded.settings.hotkey, hotkey::DEFAULT);
        assert!(!loaded.settings.locked);
        assert!(loaded.writable);
        let problem = loaded.problem.unwrap();
        assert!(problem.contains("could not be read"), "{problem}");
        assert!(problem.contains("line 3"), "{problem}");
        assert!(problem.contains("kept as settings.unreadable.json"), "{problem}");
        assert!(problem.contains(&folder.display().to_string()), "{problem}");

        // The user's file is whole under its new name, and its old name is free for a fresh one.
        assert_eq!(fs::read_to_string(folder.join("settings.unreadable.json")).unwrap(), by_hand);
        assert!(!path.exists());
        save(&path, &loaded.settings).unwrap();
        assert!(load(&path).problem.is_none());
        assert_eq!(fs::read_to_string(folder.join("settings.unreadable.json")).unwrap(), by_hand);

        // A second accident does not write over what was kept from the first.
        fs::write(&path, "not json at all").unwrap();
        let again = load(&path).problem.unwrap();
        assert!(again.contains("kept as settings.unreadable-2.json"), "{again}");
        assert_eq!(fs::read_to_string(folder.join("settings.unreadable.json")).unwrap(), by_hand);
        assert_eq!(fs::read_to_string(folder.join("settings.unreadable-2.json")).unwrap(), "not json at all");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn text_that_is_not_text_and_json_that_is_not_settings_are_kept_aside_too() {
        let folder = scratch("odd");
        let path = folder.join("settings.json");
        // Not valid UTF-8, so it cannot even be read as text.
        fs::write(&path, [0xFFu8, 0xFE, 0x00, 0x7B]).unwrap();
        assert!(load(&path).problem.is_some());
        assert!(folder.join("settings.unreadable.json").exists());
        // Valid JSON of the wrong shape, and an empty file.
        fs::write(&path, "[1, 2, 3]").unwrap();
        assert!(load(&path).problem.is_some());
        fs::write(&path, "").unwrap();
        assert!(load(&path).problem.is_some());
        assert!(folder.join("settings.unreadable-3.json").exists());
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_markdown_options_and_the_add_text_switch_read_from_old_and_odd_files() {
        // A file from before them: the defaults, with the switch on.
        let old: Settings = serde_json::from_str(r#"{"locked":true}"#).unwrap();
        assert_eq!(old.markdown, MarkdownOptions::default());
        assert_eq!(old.markdown.inbox, "Tickpane.md");
        assert!(old.parse_add_text);
        // Turned off, and options set; they write back as camelCase.
        let set: Settings = serde_json::from_str(
            r##"{"parseAddText":false,"markdown":{"inbox":"Inbox/Tasks.md","heading":"Tasks","ignore":["Archive/"],"tagFilter":"#task"}}"##,
        )
        .unwrap();
        assert!(!set.parse_add_text);
        assert_eq!(set.markdown.inbox, "Inbox/Tasks.md");
        assert_eq!(set.markdown.tag_filter, "#task");
        let text = serde_json::to_value(&set).unwrap();
        assert_eq!(text["parseAddText"], false);
        assert_eq!(text["markdown"]["tagFilter"], "#task");
        assert_eq!(text["markdown"]["ignore"], serde_json::json!(["Archive/"]));
        // A field that cannot be read is its default; the others stay.
        let odd: Settings = serde_json::from_str(r#"{"parseAddText":"yes","markdown":{"inbox":7,"heading":"Inbox","ignore":"Archive"}}"#).unwrap();
        assert!(odd.parse_add_text);
        assert_eq!((odd.markdown.inbox.as_str(), odd.markdown.heading.as_str()), ("", "Inbox"));
        assert!(odd.markdown.ignore.is_empty());
        let worse: Settings = serde_json::from_str(r#"{"locked":true,"markdown":"nonsense"}"#).unwrap();
        assert!(worse.locked);
        assert_eq!(worse.markdown, MarkdownOptions::default());
    }

    #[test]
    fn update_checks_are_on_by_default_and_only_false_turns_them_off() {
        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap();
        // What 0.19.0 and earlier wrote: nothing about it.
        assert!(read(r#"{"locked":true,"parseAddText":false}"#).check_for_updates);
        assert!(Settings::default().check_for_updates);
        let off = read(r#"{"checkForUpdates":false}"#);
        assert!(!off.check_for_updates);
        // Written like the other switches, and read back.
        let text = serde_json::to_value(&off).unwrap();
        assert_eq!(text["checkForUpdates"], false);
        assert!(!serde_json::from_value::<Settings>(text).unwrap().check_for_updates);
        assert_eq!(serde_json::to_value(Settings::default()).unwrap()["checkForUpdates"], true);
        // Anything but false, and the rest of the file stays.
        for odd in [r#""no""#, "0", "null", "[]", "{}"] {
            let settings = read(&format!(r#"{{"locked":true,"checkForUpdates":{odd}}}"#));
            assert!(settings.check_for_updates && settings.locked, "{odd}");
        }
    }

    #[test]
    fn a_file_without_the_source_choice_is_an_existing_install_and_only_false_is_not_chosen() {
        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap();
        // What 0.15.0 and earlier wrote: no such field, so the choice was made long ago.
        let old = read(r#"{"locked":true,"source":"notion"}"#);
        assert!(old.source_chosen);
        assert!(old.locked && old.source == SourceKind::Notion);
        assert!(!read(r#"{"sourceChosen":false}"#).source_chosen);
        assert!(read(r#"{"sourceChosen":true}"#).source_chosen);
        // Odd values: chosen, and nothing else is lost.
        for odd in ["null", "0", r#""false""#, "[]", r#"{"chosen":false}"#] {
            let settings = read(&format!(r#"{{"locked":true,"sourceChosen":{odd}}}"#));
            assert!(settings.source_chosen, "{odd}");
            assert!(settings.locked, "{odd}");
        }
        // The defaults, which also stand in for an unreadable file, count as chosen.
        assert!(Settings::default().source_chosen);
        let written = serde_json::to_string(&Settings::default()).unwrap();
        assert!(written.contains(r#""sourceChosen":true"#), "{written}");
    }

    #[test]
    fn a_first_run_that_has_not_chosen_yet_is_saved_and_read_back_as_not_chosen() {
        let folder = scratch("chosen");
        let path = folder.join("settings.json");
        let first = Settings { source_chosen: false, ..Settings::default() };
        save(&path, &first).unwrap();
        let loaded = load(&path);
        assert!(loaded.problem.is_none());
        assert!(!loaded.settings.source_chosen);
        assert!(fs::read_to_string(&path).unwrap().contains(r#""sourceChosen": false"#));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_chooser_waits_only_for_a_start_with_no_secret_and_no_choice_in_a_file() {
        // (first run, chosen in the file, any source connected) → chosen
        let table = [
            (true, true, true, true),
            (true, true, false, false),
            (true, false, true, true),
            (true, false, false, false),
            (false, true, true, true),
            (false, true, false, true),
            (false, false, true, true),
            (false, false, false, false),
        ];
        for (first_run, in_file, connected, chosen) in table {
            assert_eq!(chosen_at_start(first_run, in_file, connected), chosen, "{first_run} {in_file} {connected}");
        }
        // A first run starts from the defaults, which say chosen: the file is not there to say so.
        assert!(!chosen_at_start(true, Settings::default().source_chosen, false));
    }

    #[test]
    fn a_file_without_shown_sources_shows_its_source_alone_and_never_gets_the_list_by_itself() {
        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap();
        // What 0.18.0 and earlier wrote: the source in use, shown alone.
        let old = read(r#"{"locked":true,"source":"notion"}"#);
        assert!(old.shown_sources.is_empty());
        assert_eq!(old.shown(), [SourceKind::Notion]);
        assert_eq!(Settings::default().shown(), [SourceKind::Todoist]);
        // Written back unchanged, it still has no list.
        let written = serde_json::to_string(&old).unwrap();
        assert!(!written.contains("shownSources"), "{written}");
        // Several: each once, in order, whatever the file says.
        let both = read(r#"{"source":"notion","shownSources":["notion","todoist","notion"]}"#);
        assert_eq!(both.shown_sources, [SourceKind::Todoist, SourceKind::Notion]);
        assert_eq!(both.shown(), [SourceKind::Todoist, SourceKind::Notion]);
        assert!(serde_json::to_string(&both).unwrap().contains(r#""shownSources":["todoist","notion"]"#));
        // A default not among them: the engine sends new tasks to the first (`sync::hub::normalised`).
        let elsewhere = read(r#"{"source":"markdown","shownSources":["googletasks","microsofttodo"]}"#);
        assert_eq!(elsewhere.shown(), [SourceKind::GoogleTasks, SourceKind::MicrosoftTodo]);
    }

    #[test]
    fn shown_sources_that_cannot_be_read_are_none_and_the_rest_of_the_file_stays() {
        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap();
        for odd in ["7", "\"notion\"", "{}", "null", "[null, 3, \"later\", {\"kind\":\"notion\"}]", "[]"] {
            let settings = read(&format!(r#"{{"locked":true,"source":"googletasks","shownSources":{odd}}}"#));
            assert!(settings.shown_sources.is_empty(), "{odd}");
            assert_eq!(settings.shown(), [SourceKind::GoogleTasks], "{odd}");
            assert!(settings.locked, "{odd}");
        }
        // A source this version does not know is left out, the others stay.
        let some = read(r#"{"shownSources":["todoist","somewhere-new","markdown"]}"#);
        assert_eq!(some.shown_sources, [SourceKind::Todoist, SourceKind::Markdown]);
    }

    #[test]
    fn the_shown_sources_are_kept_as_shown_once_changed_but_one_alone_adds_no_list() {
        use SourceKind::{Markdown, Notion, Todoist};
        // A 0.18.0 file switching from one source to another: still no list.
        assert!(shown_to_keep(&[], &[Notion]).is_empty());
        // Showing two: the list, as shown.
        assert_eq!(shown_to_keep(&[], &[Todoist, Notion]), [Todoist, Notion]);
        // Once there is a list, it follows what is shown, one alone too.
        assert_eq!(shown_to_keep(&[Todoist, Notion], &[Notion]), [Notion]);
        assert_eq!(shown_to_keep(&[Notion], &[Todoist, Notion, Markdown]), [Todoist, Notion, Markdown]);
        let mut settings = Settings { source: Notion, ..Settings::default() };
        settings.shown_sources = shown_to_keep(&settings.shown_sources, &[Notion]);
        assert!(!serde_json::to_string(&settings).unwrap().contains("shownSources"));
    }
}
