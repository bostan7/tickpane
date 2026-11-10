//! User settings, stored as JSON in the app's config folder
//! (`%APPDATA%\com.bostan7.tickpane\settings.json`).

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize};

use crate::geometry::SavedGeometry;
use crate::hotkey;

/// Which list the widget shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum View {
    /// Due today, plus anything overdue.
    #[default]
    Today,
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
    /// Where the widget was last placed; `None` until the user moves it.
    pub geometry: Option<SavedGeometry>,
    /// The view to come back to.
    #[serde(deserialize_with = "view_or_default")]
    pub view: View,
    /// Ids of the groups (projects, "No date") the user folded away.
    pub collapsed_groups: Vec<String>,
    /// The key combination that opens quick add from anywhere, written like
    /// "Ctrl+Alt+T" (see `hotkey::parse`). Empty for no hotkey.
    pub hotkey: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            // Unlocked on first run so the widget can be dragged into place.
            locked: false,
            visible: true,
            geometry: None,
            view: View::default(),
            collapsed_groups: Vec::new(),
            hotkey: hotkey::DEFAULT.to_string(),
        }
    }
}

/// A view this version does not know falls back to Today instead of discarding every setting.
fn view_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<View, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default())
}

/// Reads the settings, falling back to defaults when the file is missing or unreadable.
pub fn load(path: &Path) -> Settings {
    match fs::read_to_string(path) {
        // The file may have been changed by hand, and some editors on Windows
        // put a byte-order mark first, which is not JSON.
        Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_else(|error| {
            eprintln!("settings: {} is not valid, using defaults: {error}", path.display());
            Settings::default()
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            eprintln!("settings: could not read {}: {error}", path.display());
            Settings::default()
        }
    }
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
    fn the_hotkey_is_kept_as_the_user_set_it() {
        let changed: Settings = serde_json::from_str(r#"{"hotkey":"Win+Shift+A"}"#).unwrap();
        assert_eq!(changed.hotkey, "Win+Shift+A");
        // Empty means the user wants no hotkey, which is not the same as never having chosen.
        let off: Settings = serde_json::from_str(r#"{"hotkey":""}"#).unwrap();
        assert_eq!(off.hotkey, "");
        assert!(serde_json::to_string(&Settings::default()).unwrap().contains(r#""hotkey":"Ctrl+Alt+T""#));
    }

    #[test]
    fn a_file_saved_by_an_editor_with_a_byte_order_mark_still_loads() {
        let path = std::env::temp_dir().join(format!("tickpane-settings-test-{}.json", std::process::id()));
        fs::write(&path, "\u{feff}{\"locked\":true,\"hotkey\":\"Ctrl+Alt+Y\"}").unwrap();
        let loaded = load(&path);
        let _ = fs::remove_file(&path);
        // Had the mark made the file unreadable, every setting would have gone back to its default.
        assert!(loaded.locked);
        assert_eq!(loaded.hotkey, "Ctrl+Alt+Y");
    }
}
