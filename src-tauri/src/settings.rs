//! User settings, stored as JSON in the app's config folder
//! (`%APPDATA%\com.bostan7.tickpane\settings.json`).

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::geometry::SavedGeometry;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Position and size are frozen.
    pub locked: bool,
    /// False when the user hid the widget from the tray.
    pub visible: bool,
    /// Where the widget was last placed; `None` until the user moves it.
    pub geometry: Option<SavedGeometry>,
}

impl Default for Settings {
    fn default() -> Self {
        // Unlocked on first run so the widget can be dragged into place.
        Settings { locked: false, visible: true, geometry: None }
    }
}

/// Reads the settings, falling back to defaults when the file is missing or unreadable.
pub fn load(path: &Path) -> Settings {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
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
