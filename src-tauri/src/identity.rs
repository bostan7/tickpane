//! A debug build's test identity: which test copy of Tickpane it is, so that
//! the test copies of several checkouts (git worktrees, one per milestone of a
//! parallel wave) never meet each other or the user's installed copy.
//!
//! build.rs names every debug build after its checkout: `main` for the main
//! checkout, the folder's name for a git worktree, or whatever
//! `TICKPANE_TEST_IDENTITY` holds when it is built (`off` for none). Release
//! builds never have one, and neither has a build whose config sets an
//! identifier of its own (the installer's test build, tools/installer-test).
//! An identity gives the copy:
//! - its own identifier, and with it its own data folders, WebView2 folder,
//!   single-instance key (so `--quit` reaches only a copy of the same
//!   identity) and app ID for its notifications;
//! - its own product name;
//! - its own names for its Credential Manager entries and its startup entry;
//! - no hotkeys until a test sets them (main.rs), so that it never holds the
//!   user's combinations.
//!
//! `tickpane.exe --test-identity` prints all of that as one line of JSON and
//! exits, for tools/rig.ps1.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use serde::Serialize;

/// The identifier of every real Tickpane, and of a debug build without an identity.
pub const BASE_IDENTIFIER: &str = "com.bostan7.tickpane";
const PRODUCT: &str = "Tickpane";
/// A name goes into folder and entry names, so it is kept short.
const MAX_NAME: usize = 40;
/// `tickpane.exe --test-identity` prints this build's identity (`print`) and exits.
pub const SWITCH: &str = "--test-identity";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    name: String,
}

impl Identity {
    /// The identity a name stands for, written with lower-case letters,
    /// digits and single hyphens. None for an empty name or `off`.
    pub fn new(raw: &str) -> Option<Identity> {
        let mut name = String::new();
        for c in raw.trim().chars().flat_map(char::to_lowercase) {
            if c.is_ascii_alphanumeric() {
                name.push(c);
            } else if !name.is_empty() && !name.ends_with('-') {
                name.push('-');
            }
        }
        // Only ASCII is left, so any length is a character boundary.
        name.truncate(MAX_NAME);
        let name = name.trim_end_matches('-');
        (!name.is_empty() && name != "off").then(|| Identity { name: name.to_string() })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn identifier(&self) -> String {
        format!("{BASE_IDENTIFIER}.test-{}", self.name)
    }

    pub fn product_name(&self) -> String {
        format!("{PRODUCT} test {}", self.name)
    }
}

/// What the copy calls itself: "Tickpane", or "Tickpane test main".
pub fn display_name(identity: Option<&Identity>) -> String {
    identity.map_or_else(|| PRODUCT.to_string(), Identity::product_name)
}

/// What the names of the copy's entries start with, and its startup entry's
/// whole name: "Tickpane", with " (mock API)" after it in a test run against
/// stand-ins. Without an identity these are the names every earlier version
/// used, which the installer writes too.
pub fn entry_prefix(identity: Option<&Identity>, mock: bool) -> String {
    let name = display_name(identity);
    if mock {
        format!("{name} (mock API)")
    } else {
        name
    }
}

/// A Credential Manager entry's name, such as "Tickpane: Todoist API token".
pub fn credential_name(identity: Option<&Identity>, mock: bool, what: &str) -> String {
    format!("{}: {what}", entry_prefix(identity, mock))
}

static CURRENT: OnceLock<Option<Identity>> = OnceLock::new();

/// Decides this run's identity, first thing in `main`, and puts its
/// identifier and product name in the config the app is built from. Every
/// folder, key and name that comes from the identifier follows from there.
pub fn settle(config: &mut tauri::Config) {
    let baked = if cfg!(debug_assertions) { option_env!("TICKPANE_IDENTITY_NAME") } else { None };
    let identity = chosen(baked, &config.identifier);
    if let Some(identity) = &identity {
        config.identifier = identity.identifier();
        config.product_name = Some(identity.product_name());
    }
    if CURRENT.set(identity).is_err() {
        eprintln!("identity: settled twice; the first stays");
    }
}

/// The baked-in name's identity, unless the config already names another
/// identifier than the real one: that build is a test identity of its own.
fn chosen(baked: Option<&str>, identifier: &str) -> Option<Identity> {
    baked.and_then(Identity::new).filter(|_| identifier == BASE_IDENTIFIER)
}

/// This run's identity: none in a release build, in unit tests and before `settle`.
pub fn current() -> Option<&'static Identity> {
    CURRENT.get().and_then(Option::as_ref)
}

/// What this copy calls itself (`display_name`), for the tray.
pub fn display() -> &'static str {
    kept(display_name(current()))
}

/// This copy's Credential Manager entry for `what`, such as "Todoist API token".
pub fn credential(mock: bool, what: &str) -> &'static str {
    kept(credential_name(current(), mock, what))
}

/// The name of this copy's startup entry under the Run key.
pub fn run_value(mock: bool) -> &'static str {
    kept(entry_prefix(current(), mock))
}

/// Each name once, for as long as the program runs: there are a handful, and
/// the code that uses them holds them as `&'static str`.
fn kept(text: String) -> &'static str {
    static KEPT: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut names = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(name) = names.iter().find(|name| **name == text) {
        return name;
    }
    let name: &'static str = Box::leak(text.into_boxed_str());
    names.push(name);
    name
}

/// What `--test-identity` prints, as JSON on one line.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// None for a build without a test identity, which is the user's Tickpane
    /// as far as Windows can tell: same identifier, same single instance.
    name: Option<String>,
    identifier: String,
    product_name: String,
    toast_app_id: String,
    config_folder: PathBuf,
    cache_folder: PathBuf,
    /// Where a test run against stand-ins keeps its settings, skins and caches.
    mock_config_folder: PathBuf,
    mock_cache_folder: PathBuf,
    webview_folder: PathBuf,
    /// The entries a test run against stand-ins may make, and its clean-up removes.
    mock_credentials: Vec<String>,
    mock_run_value: String,
}

/// The report for a build whose config ended up with `identifier` (after
/// `settle`), given the roaming and the local app-data folders.
pub fn report(identity: Option<&Identity>, identifier: &str, roaming: &Path, local: &Path, mock_credentials: &[&str]) -> Report {
    let (config_folder, cache_folder) = (roaming.join(identifier), local.join(identifier));
    Report {
        name: identity.map(|identity| identity.name().to_string()),
        identifier: identifier.to_string(),
        product_name: display_name(identity),
        toast_app_id: identifier.to_string(),
        mock_config_folder: config_folder.join("mock"),
        mock_cache_folder: cache_folder.join("mock"),
        webview_folder: cache_folder.join("EBWebView"),
        config_folder,
        cache_folder,
        mock_credentials: mock_credentials.iter().map(|name| name.to_string()).collect(),
        mock_run_value: entry_prefix(identity, true),
    }
}

/// For `--test-identity`: prints this build's report. The folders are the
/// ones Tauri uses (the roaming and local app-data folders, then the identifier).
pub fn print(config: &tauri::Config, mock_credentials: &[&str]) {
    let folder = |variable: &str| std::env::var_os(variable).map(PathBuf::from).unwrap_or_default();
    let report = report(current(), &config.identifier, &folder("APPDATA"), &folder("LOCALAPPDATA"), mock_credentials);
    match serde_json::to_string(&report) {
        Ok(line) => println!("{line}"),
        Err(error) => eprintln!("identity: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Identity {
        Identity::new(name).expect("a usable name")
    }

    #[test]
    fn a_name_is_written_plainly_and_off_or_nothing_is_none() {
        assert_eq!(named("main").name(), "main");
        assert_eq!(named("m13-find-and-plan-e2b12b").name(), "m13-find-and-plan-e2b12b");
        assert_eq!(named("  M14 Markdown & Obsidian  ").name(), "m14-markdown-obsidian");
        assert_eq!(named("--x__y--").name(), "x-y");
        assert_eq!(named("Câmp").name(), "c-mp");
        let long = named(&"a".repeat(39).chars().chain("-bcd".chars()).collect::<String>());
        assert_eq!(long.name(), "a".repeat(39), "cut to 40, without the hyphen it would end in");
        for none in ["", "   ", "off", "OFF", " Off ", "---", "ăîș"] {
            assert_eq!(Identity::new(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_build_without_an_identity_keeps_every_earlier_name() {
        assert_eq!(display_name(None), "Tickpane");
        assert_eq!(credential_name(None, false, "Todoist API token"), "Tickpane: Todoist API token");
        assert_eq!(credential_name(None, true, "Todoist API token"), "Tickpane (mock API): Todoist API token");
        assert_eq!(credential_name(None, false, "Google OAuth client"), "Tickpane: Google OAuth client");
        assert_eq!(entry_prefix(None, false), "Tickpane");
        assert_eq!(entry_prefix(None, true), "Tickpane (mock API)");
        // Unit tests never settle one, so the names in use are these.
        assert_eq!(current(), None);
        assert_eq!(credential(true, "Notion integration token"), "Tickpane (mock API): Notion integration token");
        assert_eq!(run_value(false), "Tickpane");
        assert_eq!(display(), "Tickpane");
    }

    #[test]
    fn two_identities_share_nothing_with_each_other_or_the_user_s_copy() {
        let (main, worktree) = (named("main"), named("m13-find-and-plan-e2b12b"));
        let (roaming, local) = (Path::new(r"C:\Roaming"), Path::new(r"C:\Local"));
        let real = report(None, BASE_IDENTIFIER, roaming, local, &[]);
        let installer_test = report(None, "com.bostan7.tickpane.installer-test", roaming, local, &[]);
        let one = report(Some(&main), &main.identifier(), roaming, local, &[]);
        let two = report(Some(&worktree), &worktree.identifier(), roaming, local, &[]);
        assert_eq!(one.identifier, "com.bostan7.tickpane.test-main");
        assert_eq!(one.product_name, "Tickpane test main");
        assert_eq!(one.mock_config_folder, Path::new(r"C:\Roaming\com.bostan7.tickpane.test-main\mock"));
        assert_eq!(one.webview_folder, Path::new(r"C:\Local\com.bostan7.tickpane.test-main\EBWebView"));
        assert_eq!(one.mock_run_value, "Tickpane test main (mock API)");
        let all = [&real, &installer_test, &one, &two];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.identifier, b.identifier);
                assert_ne!(a.toast_app_id, b.toast_app_id);
                assert_ne!(a.config_folder, b.config_folder);
                assert_ne!(a.cache_folder, b.cache_folder);
                assert_ne!(a.webview_folder, b.webview_folder);
                // The data folders do not nest either: one copy's clean-up cannot reach into another's.
                assert!(!a.cache_folder.starts_with(&b.cache_folder) && !b.cache_folder.starts_with(&a.cache_folder));
            }
        }
        for mock in [false, true] {
            let names: Vec<String> = [None, Some(&main), Some(&worktree)].iter().map(|identity| credential_name(*identity, mock, "Todoist API token")).collect();
            assert_ne!(names[0], names[1]);
            assert_ne!(names[0], names[2]);
            assert_ne!(names[1], names[2]);
            assert_ne!(entry_prefix(Some(&main), mock), entry_prefix(Some(&worktree), mock));
            assert_ne!(entry_prefix(None, mock), entry_prefix(Some(&main), mock));
        }
    }

    #[test]
    fn a_test_identity_s_mock_entries_are_the_ones_the_rig_may_clean_up() {
        // tools/rig.ps1 removes only names that start like this and say "(mock API)".
        let identity = named("main");
        for what in ["Todoist API token", "Notion integration token", "Google refresh token", "Google OAuth client"] {
            let name = credential_name(Some(&identity), true, what);
            assert!(name.starts_with("Tickpane test ") && name.contains("(mock API)"), "{name}");
            assert!(!credential_name(Some(&identity), false, what).contains("(mock API)"));
        }
        assert_eq!(credential_name(Some(&identity), true, "Todoist API token"), "Tickpane test main (mock API): Todoist API token");
    }

    #[test]
    fn a_config_with_its_own_identifier_keeps_it() {
        assert_eq!(chosen(Some("main"), BASE_IDENTIFIER), Some(named("main")));
        // The installer's test build names its own identifier and keeps the old names.
        assert_eq!(chosen(Some("main"), "com.bostan7.tickpane.installer-test"), None);
        assert_eq!(chosen(Some("off"), BASE_IDENTIFIER), None);
        assert_eq!(chosen(Some(""), BASE_IDENTIFIER), None);
        assert_eq!(chosen(None, BASE_IDENTIFIER), None);
    }

    #[test]
    fn the_report_is_one_line_of_json_with_the_rig_s_fields() {
        let identity = named("main");
        let report = report(Some(&identity), &identity.identifier(), Path::new("R"), Path::new("L"), &["Tickpane test main (mock API): Todoist API token"]);
        let value = serde_json::to_value(&report).unwrap();
        for field in [
            "name", "identifier", "productName", "toastAppId", "configFolder", "cacheFolder", "mockConfigFolder", "mockCacheFolder", "webviewFolder", "mockCredentials", "mockRunValue",
        ] {
            assert!(value.get(field).is_some(), "{field}");
        }
        assert_eq!(value["name"], "main");
        assert_eq!(value["mockCredentials"][0], "Tickpane test main (mock API): Todoist API token");
        assert!(!serde_json::to_string(&report).unwrap().contains('\n'));
        let none = serde_json::to_value(report_without()).unwrap();
        assert!(none["name"].is_null());
        assert_eq!(none["identifier"], BASE_IDENTIFIER);
    }

    fn report_without() -> Report {
        report(None, BASE_IDENTIFIER, Path::new("R"), Path::new("L"), &[])
    }
}
