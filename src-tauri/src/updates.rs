//! Updates: Tickpane looks for a newer version of itself, says so quietly,
//! and installs it only when the user clicks "Install and restart" in
//! Settings. Tauri's updater plugin does the requests, checks the signature
//! and starts the setup; this module decides where it may go, when, and what
//! the user is told.
//!
//! Where a check goes (`channel`):
//! - A release build asks only `RELEASE_ENDPOINT` on GitHub, with the public
//!   key in `tauri.conf.json` (`plugins.updater.pubkey`), never one from the
//!   environment. Without a key it asks nothing at all.
//! - A debug build (every test copy, the installer's test build) never asks
//!   GitHub: only a mock update server on this PC, `<base>/latest.json`, with
//!   the base built in (`TICKPANE_BUILT_IN_UPDATE_BASE`) or given when it
//!   starts (`TICKPANE_UPDATE_BASE`), and a test key's public half the same
//!   way (`TICKPANE_BUILT_IN_UPDATE_PUBKEY`, `TICKPANE_UPDATE_PUBKEY`), never
//!   the release key in tauri.conf.json. Without a base or a test key it asks
//!   nothing at all.
//!
//! The only requests are the GET for latest.json and, after the user's
//! click, the GET for the setup. latest.json is not signed, so the setup's
//! address is checked before anything is downloaded (`download_allowed`):
//! GitHub's release downloads of Tickpane only (the mock's own address in a
//! test copy). The plugin then checks the setup's signature, and with
//! `requireSignedVersion` that it was signed for the version announced.
//!
//! When (`next_check`): about a minute after the start, so that signing in
//! to Windows is not slowed, then once a day while Tickpane runs, and never
//! more often than once an hour by itself; after a check that could not
//! reach the server, again an hour later. A thread of its own looks at the
//! wall clock every few minutes, so a day that went by while the PC slept is
//! caught up a minute after it wakes. `updates.json` in the cache folder
//! keeps when the last check got an answer and the last version announced.
//!
//! An automatic check that finds a version newer than the last one announced
//! shows one quiet notification; a click on it opens Settings at Updates.
//! "Check now" shows what it found in Settings alone.
//!
//! Installing downloads the setup, has the plugin check it, then does what
//! the program does before it ends (`app::finish_work`: ticked tasks sent,
//! caches written) and starts the setup in passive mode, which ends this
//! copy and starts the new one when it is done. A failure at any step leaves
//! Tickpane running, with a sentence in Settings, and nothing installed.
//!
//! Nothing here logs an address, a key or a release note.

use std::fs;
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, Url};
use tauri_plugin_updater::{Error as UpdaterError, Update, UpdaterExt};

use crate::app;
use crate::diagnostics;
use crate::source;
use crate::sync::SyncEngine;
use crate::toasts::{self, Look, Toast, ToastEvent, Toaster};

/// Where a release build looks for updates: the latest release's latest.json.
pub const RELEASE_ENDPOINT: &str = "https://github.com/bostan7/tickpane/releases/latest/download/latest.json";
/// What every setup a release build downloads must start with.
pub const RELEASE_DOWNLOADS: &str = "https://github.com/bostan7/tickpane/releases/download/";
/// Tells the pages the whole `UpdateState` whenever it changes.
const STATE_EVENT: &str = "update-state";
/// The settings page's section a click on the notice opens.
pub const SETTINGS_SECTION: &str = "updates";

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
/// After a start or a waking, how long before the first automatic check.
const START_DELAY: u64 = MINUTE;
/// How often Tickpane looks while it runs.
const INTERVAL: u64 = 24 * HOUR;
/// Automatic checks never come closer together than this, and a check that
/// could not reach the server is tried again after it.
const MIN_GAP: u64 = HOUR;
/// The thread looks at the clock at least this often...
const TICK: Duration = Duration::from_secs(5 * 60);
/// ...and, after an automatic check it had to pass over, no sooner than this.
const MIN_WAIT: Duration = Duration::from_secs(30);
/// The clock jumping on by this much more than the thread slept means the PC
/// was asleep (or its clock was put forward).
const GAP: u64 = 90_000;
/// The whole check, latest.json read included.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// The whole download of the setup.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Download progress goes to the pages at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(200);
/// The notice is in a group of its own, and there is only ever one.
const GROUP: &str = "updates";
const TAG: &str = "~update";
const STORE_VERSION: u32 = 1;
/// The longest release note passed to the pages, in characters.
const MAX_NOTES: usize = 4_000;
/// The longest version or date text taken from latest.json or a signature.
const MAX_SHORT: usize = 40;

const NO_KEY: &str = "This copy was built without Tickpane's update key, so it does not check for updates.";
const NO_MOCK: &str = "This test copy checks for updates only against a mock update server, and none was given.";
const MOCK_NOT_LOCAL: &str = "This test copy checks for updates only against a mock update server on this PC, and the address it was given is not one.";
const NO_TEST_KEY: &str = "This test copy was given no update key to check the mock server's updates with, so it does not check for updates.";
const NOT_FOUND_YET: &str = "No update has been found since Tickpane started. Check for updates first.";
const BUSY: &str = "An update check or download is already under way.";
const SWEEPING: &str = "Tickpane is removing what earlier updates left behind. Try again in a moment.";

// ---------------------------------------------------------------------------
// Where checks go

/// Where this copy's checks go, when it may check at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Channel {
    /// latest.json's address.
    pub(crate) endpoint: String,
    /// The public key the setup's signature must match.
    pub(crate) pubkey: String,
    /// What every setup's address must start with.
    pub(crate) downloads: String,
    /// A test copy against the mock update server.
    pub(crate) mock: bool,
}

/// What decides the channel, gathered so that the choice can be tested
/// without building for release or setting variables.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Inputs<'a> {
    /// A release build (no debug assertions).
    pub(crate) release: bool,
    /// `plugins.updater.pubkey` in tauri.conf.json.
    pub(crate) config_pubkey: &'a str,
    /// The mock update server's base (`MockAddresses::update`); debug builds only.
    pub(crate) mock_base: Option<&'a str>,
    /// A test key's public half; debug builds only.
    pub(crate) test_pubkey: Option<&'a str>,
}

/// Where checks go, or why there are none, as the sentence Settings shows. A
/// release build ignores the mock and the test key whatever they say.
pub(crate) fn channel(inputs: &Inputs) -> Result<Channel, &'static str> {
    if inputs.release {
        let pubkey = inputs.config_pubkey.trim();
        if pubkey.is_empty() {
            return Err(NO_KEY);
        }
        return Ok(Channel { endpoint: RELEASE_ENDPOINT.into(), pubkey: pubkey.into(), downloads: RELEASE_DOWNLOADS.into(), mock: false });
    }
    let base = inputs.mock_base.map(str::trim).filter(|base| !base.is_empty()).ok_or(NO_MOCK)?;
    let root = local_root(base).ok_or(MOCK_NOT_LOCAL)?;
    // Only a test key: the release key in tauri.conf.json is never used against the mock.
    let pubkey = inputs.test_pubkey.map(str::trim).filter(|key| !key.is_empty()).ok_or(NO_TEST_KEY)?;
    Ok(Channel { endpoint: format!("{root}latest.json"), pubkey: pubkey.into(), downloads: root, mock: true })
}

/// The mock server's base as `http://127.0.0.1:8798/`, ending with one
/// slash: only an http or https address on this PC, with nothing but a path.
fn local_root(base: &str) -> Option<String> {
    let url = Url::parse(base).ok()?;
    let plain = matches!(url.scheme(), "http" | "https") && url.username().is_empty() && url.password().is_none() && url.query().is_none() && url.fragment().is_none();
    let host = url.host_str()?;
    let local = host.eq_ignore_ascii_case("localhost") || host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    (plain && local).then(|| format!("{}/", url.as_str().trim_end_matches('/')))
}

/// Whether a setup may be downloaded from `url`: it must start with
/// `downloads` once it is written the standard way (so `..`, `%2e` and the
/// like have been taken out of the path already), have no user name,
/// password, query or fragment, and go on with a plain file path: letters,
/// digits and `.`, `_`, `-`, `+`, `/`, no empty or dot segment.
pub(crate) fn download_allowed(url: &str, downloads: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.query().is_some() || parsed.fragment().is_some() {
        return false;
    }
    let Some(rest) = parsed.as_str().strip_prefix(downloads) else {
        return false;
    };
    let plain = rest.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '+' | '/'));
    plain && !rest.is_empty() && rest.split('/').all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

// ---------------------------------------------------------------------------
// When automatic checks come

/// A check in this run: when, and whether the server answered at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Try {
    pub(crate) at: u64,
    pub(crate) answered: bool,
}

/// What the next automatic check is worked out from (Unix ms throughout).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Schedule {
    /// When this run started, or the PC last woke.
    pub(crate) settled_from: u64,
    /// The last check that got an answer, in any run (`updates.json`).
    pub(crate) last_checked: Option<u64>,
    /// The last check in this run, automatic or not.
    pub(crate) last_try: Option<Try>,
}

/// When the next automatic check is due, or `None` for none (switched off,
/// or this copy cannot check). The first in a run comes `START_DELAY` after
/// the start, unless a check got an answer less than an hour ago; then they
/// come a day apart, or an hour after one that could not reach the server.
/// None comes sooner than `START_DELAY` after a waking. A time ahead of the
/// clock (it was put back) is not gone by.
pub(crate) fn next_check(on: bool, schedule: &Schedule, now: u64) -> Option<u64> {
    if !on {
        return None;
    }
    let checked = schedule.last_checked.filter(|at| *at <= now);
    let due = match schedule.last_try.filter(|tried| tried.at <= now) {
        None => checked.map_or(0, |at| at + MIN_GAP),
        Some(Try { at, answered: true }) => at + INTERVAL,
        Some(Try { at, answered: false }) => at + MIN_GAP,
    };
    Some(due.max(schedule.settled_from + START_DELAY))
}

// ---------------------------------------------------------------------------
// Versions and the notice

/// Whether a version found is to be announced: one newer than the last
/// announced, or any when none was. One that cannot be compared is announced
/// when it differs.
pub(crate) fn should_announce(found: &str, announced: Option<&str>) -> bool {
    match announced {
        None => true,
        Some(announced) => compare_versions(found, announced).map_or(found != announced, |order| order.is_gt()),
    }
}

/// Orders two versions as semantic versioning does: the numbers first, then a
/// release after its pre-releases, pre-releases by their dot-separated parts
/// (numbers by value, before words). Build data after `+` does not count.
/// `None` when either is not a version.
fn compare_versions(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let (a, b) = (parse_version(a)?, parse_version(b)?);
    Some(a.0.cmp(&b.0).then_with(|| match (&a.1, &b.1) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(a), Some(b)) => compare_pre(a, b),
    }))
}

type Version = ([u64; 3], Option<Vec<String>>);

fn parse_version(text: &str) -> Option<Version> {
    let text = text.trim();
    let text = text.split_once('+').map_or(text, |(version, _)| version);
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    let numbers: Vec<u64> = core.split('.').map(|part| (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse().ok()).flatten()).collect::<Option<_>>()?;
    let numbers: [u64; 3] = numbers.try_into().ok()?;
    let pre = match pre {
        Some(pre) => {
            let parts: Vec<String> = pre.split('.').map(str::to_string).collect();
            if parts.iter().any(|part| part.is_empty() || !part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) {
                return None;
            }
            Some(parts)
        }
        None => None,
    };
    Some((numbers, pre))
}

fn compare_pre(a: &[String], b: &[String]) -> std::cmp::Ordering {
    for (a, b) in a.iter().zip(b) {
        let order = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
            (Err(_), Err(_)) => a.cmp(b),
        };
        if order.is_ne() {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

/// The quiet notice of a version found by an automatic check.
fn notice(version: &str, look: Look) -> Toast {
    Toast {
        tag: TAG.into(),
        title: look.title(format!("Tickpane {version} is ready to install")),
        lines: vec!["Open Settings to install it. Nothing changes until you do.".into()],
        attribution: look.attribution(),
        launch: "open".into(),
        buttons: Vec::new(),
        stays: false,
        quiet: true,
    }
}

// ---------------------------------------------------------------------------
// What went wrong, as sentences

/// The step a failure came at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Check,
    Download,
    Install,
}

/// What went wrong, in the terms the user is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// No answer at all: no network, a name not found, refused, or too slow.
    Unreachable { stage: Stage, timed_out: bool },
    /// An answer that was an error (404, 500…) or ended early.
    ErrorAnswer { stage: Stage },
    /// latest.json could not be read.
    Unreadable,
    /// latest.json has no setup for Windows.
    NoWindowsSetup,
    /// The setup's address is not one of Tickpane's release downloads.
    ElsewhereDownload,
    BadSignature,
    VersionMismatch { announced: String, signed: String },
    UnsignedVersion,
    NotASetup,
    /// The setup could not be written out or started.
    NotStarted,
    /// latest.json's address is not https (a release build refuses it).
    Insecure,
    Other { stage: Stage },
}

impl Failure {
    /// The server answered (with whatever): the next automatic check is a day
    /// away. Without an answer it is tried again in an hour.
    pub(crate) fn answered(&self) -> bool {
        !matches!(self, Failure::Unreachable { .. } | Failure::Other { .. })
    }
}

/// Whether a check that failed leaves an update found by an earlier check on
/// offer: only when nothing answered (offline, too slow). An answer that could
/// not be used (an error, a setup elsewhere, a file that cannot be read) is what
/// the server says now, and it offers nothing.
pub(crate) fn keeps_found(failure: &Failure) -> bool {
    !failure.answered()
}

/// What a failure of the plugin's means for the user.
pub(crate) fn failure_of(error: &UpdaterError, stage: Stage) -> Failure {
    match error {
        UpdaterError::Reqwest(error) if error.is_builder() => Failure::Other { stage },
        UpdaterError::Reqwest(error) if error.is_timeout() => Failure::Unreachable { stage, timed_out: true },
        UpdaterError::Reqwest(error) if error.is_decode() && stage == Stage::Check => Failure::Unreadable,
        UpdaterError::Reqwest(error) if error.is_status() || error.is_body() || error.is_decode() => Failure::ErrorAnswer { stage },
        UpdaterError::Reqwest(_) => Failure::Unreachable { stage, timed_out: false },
        // The server answered latest.json's request with an error.
        UpdaterError::ReleaseNotFound => Failure::ErrorAnswer { stage: Stage::Check },
        // The server answered the setup's request with an error.
        UpdaterError::Network(_) => Failure::ErrorAnswer { stage: Stage::Download },
        UpdaterError::Serialization(_) | UpdaterError::Semver(_) | UpdaterError::UrlParse(_) => Failure::Unreadable,
        UpdaterError::TargetNotFound(_) | UpdaterError::TargetsNotFound(_) => Failure::NoWindowsSetup,
        UpdaterError::Minisign(_) | UpdaterError::Base64(_) | UpdaterError::SignatureUtf8(_) => Failure::BadSignature,
        UpdaterError::SignedVersionMismatch { signed, announced } => Failure::VersionMismatch { announced: short_text(announced), signed: short_text(signed) },
        UpdaterError::MissingSignedVersion => Failure::UnsignedVersion,
        UpdaterError::InvalidUpdaterFormat | UpdaterError::BinaryNotFoundInArchive => Failure::NotASetup,
        UpdaterError::InsecureTransportProtocol => Failure::Insecure,
        UpdaterError::Io(_) | UpdaterError::TempDirNotFound | UpdaterError::FailedToDetermineExtractPath if stage == Stage::Install => Failure::NotStarted,
        _ => Failure::Other { stage },
    }
}

/// The sentence Settings shows: never an address, a key or the plugin's own text.
pub(crate) fn sentence(failure: &Failure, mock: bool) -> String {
    let server = if mock { "the mock update server" } else { "GitHub" };
    let releases = if mock { "the mock update server" } else { "Tickpane's releases on GitHub" };
    let nothing = "Nothing was installed.";
    match failure {
        Failure::Unreachable { stage: Stage::Check, timed_out: false } => format!("Could not reach {server} to check for updates."),
        Failure::Unreachable { stage: Stage::Check, timed_out: true } => format!("{} took too long to answer the check for updates.", capital(server)),
        Failure::Unreachable { timed_out: false, .. } => format!("Could not reach {server} to download the update. {nothing}"),
        Failure::Unreachable { timed_out: true, .. } => format!("The download from {server} took too long. {nothing}"),
        Failure::ErrorAnswer { stage: Stage::Check } => format!("{} did not give the update information just now. Try again later.", capital(server)),
        Failure::ErrorAnswer { .. } => format!("{} did not give the update's setup just now. {nothing}", capital(server)),
        Failure::Unreadable => format!("The update information from {server} could not be read."),
        Failure::NoWindowsSetup => "The newest version has no setup for Windows yet.".into(),
        Failure::ElsewhereDownload => format!("The update information points to a download outside {releases}, so Tickpane did not use it. {nothing}"),
        Failure::BadSignature => format!("The update's signature did not match. {nothing}"),
        Failure::VersionMismatch { announced, signed } => format!("The update is for version {announced}, but its signature is for {signed}. {nothing}"),
        Failure::UnsignedVersion => format!("The update's signature does not say which version it is for. {nothing}"),
        Failure::NotASetup => format!("The downloaded update is not a Windows setup. {nothing}"),
        Failure::NotStarted => format!("Windows did not start the update's setup. {nothing}"),
        Failure::Insecure => "The update address does not use https, so Tickpane did not use it.".into(),
        Failure::Other { stage: Stage::Check } => "Something went wrong while checking for updates.".into(),
        Failure::Other { .. } => format!("Something went wrong while installing the update. {nothing}"),
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// A version or a date from outside, for showing: at most `MAX_SHORT`
/// characters, without controls or spaces.
fn short_text(text: &str) -> String {
    text.chars().filter(|character| !character.is_control() && !character.is_whitespace()).take(MAX_SHORT).collect()
}

/// Release notes for showing: at most `MAX_NOTES` characters, and no
/// control characters but line breaks and tabs.
fn notes_text(text: &str) -> Option<String> {
    let notes: String = text.chars().filter(|character| !character.is_control() || matches!(character, '\n' | '\t')).take(MAX_NOTES).collect();
    let notes = notes.trim().to_string();
    (!notes.is_empty()).then_some(notes)
}

// ---------------------------------------------------------------------------
// What the pages get. Mirrored in src/lib/backend.ts.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Idle,
    Checking,
    Downloading,
    Installing,
}

/// A newer version found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
    /// As latest.json gives it (RFC 3339).
    pub date: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub received: u64,
    pub total: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    pub current_version: String,
    /// False: no key, or a test copy without a mock update server.
    pub can_check: bool,
    /// The sentence Settings shows when `can_check` is false.
    pub cannot_check_reason: Option<String>,
    /// The `checkForUpdates` setting.
    pub automatic: bool,
    pub phase: Phase,
    /// Unix ms of the last check that got an answer.
    pub last_checked: Option<u64>,
    /// A sentence for the user, from the last check or install.
    pub last_error: Option<String>,
    pub update: Option<UpdateInfo>,
    /// While downloading.
    pub progress: Option<Progress>,
    /// A test run against the mock update server.
    pub mock: bool,
}

// ---------------------------------------------------------------------------
// What is kept on disk

/// `updates.json` in the cache folder:
/// `{"version":1,"lastCheckedMs":1764000000000,"announcedVersion":"1.0.1"}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Store {
    version: u32,
    last_checked_ms: Option<u64>,
    announced_version: Option<String>,
}

/// What can be used of the file, field by field; a file that cannot be read
/// at all is a fresh start (nothing in it is the user's).
fn load(path: &Path) -> Store {
    let value = match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Store::default(),
        Err(error) => {
            diagnostics::warn("updates", &format!("updates.json could not be read ({}); starting afresh", error.kind()));
            return Store::default();
        }
    };
    let announced = value["announcedVersion"].as_str().filter(|text| parse_version(text).is_some() && text.len() <= MAX_SHORT).map(str::to_string);
    Store { version: STORE_VERSION, last_checked_ms: value["lastCheckedMs"].as_u64(), announced_version: announced }
}

/// Written to a file beside it first and then put in its place.
fn save(path: &Path, store: &Store) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let store = Store { version: STORE_VERSION, ..store.clone() };
    let text = serde_json::to_string(&store).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

// ---------------------------------------------------------------------------
// The running part

struct Inner {
    channel: Result<Channel, &'static str>,
    current_version: String,
    automatic: bool,
    phase: Phase,
    last_error: Option<String>,
    /// The newer version a check of this run found, for installing.
    found: Option<Update>,
    info: Option<UpdateInfo>,
    progress: Option<Progress>,
    store: Store,
    path: PathBuf,
    settled_from: u64,
    last_try: Option<Try>,
    /// Clicks on the notice, for the thread.
    events: Vec<ToastEvent>,
    /// Something changed: look again now.
    stirred: bool,
    /// Setups earlier updates left are being removed: no install starts meanwhile.
    sweeping: bool,
}

struct Shared {
    inner: Mutex<Inner>,
    wake: Condvar,
    /// One check at a time, automatic or not.
    gate: tokio::sync::Mutex<()>,
    /// The exit work has run for a setup that then did not start.
    exit_work_ran: Arc<AtomicBool>,
    /// One write of `updates.json` at a time (`save_store`).
    saving: Mutex<()>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn stir(&self, change: impl FnOnce(&mut Inner)) {
        let mut inner = self.lock();
        change(&mut inner);
        inner.stirred = true;
        drop(inner);
        self.wake.notify_one();
    }

    fn state(&self) -> UpdateState {
        let inner = self.lock();
        UpdateState {
            current_version: inner.current_version.clone(),
            can_check: inner.channel.is_ok(),
            cannot_check_reason: inner.channel.as_ref().err().map(|reason| reason.to_string()),
            automatic: inner.automatic,
            phase: inner.phase,
            last_checked: inner.store.last_checked_ms,
            last_error: inner.last_error.clone(),
            update: inner.info.clone(),
            progress: inner.progress,
            mock: inner.channel.as_ref().is_ok_and(|channel| channel.mock),
        }
    }

    fn emit(&self, app: &AppHandle) {
        if let Err(error) = app.emit(STATE_EVENT, self.state()) {
            eprintln!("could not send {STATE_EVENT} to the pages: {error}");
        }
    }

    /// Ends a download or an install that went wrong: back to idle, with the
    /// sentence kept for Settings and returned.
    fn fail(&self, app: &AppHandle, failure: Failure, mock: bool) -> String {
        let message = sentence(&failure, mock);
        {
            let mut inner = self.lock();
            inner.phase = Phase::Idle;
            inner.progress = None;
            inner.last_error = Some(message.clone());
        }
        diagnostics::warn("updates", &message);
        self.emit(app);
        message
    }

    /// The notice of `version` has been shown: no automatic check announces it again.
    fn announced(&self, version: &str) {
        self.lock().store.announced_version = Some(version.to_string());
        self.save_store();
    }

    /// Writes `updates.json` as the store is now. One writer at a time, each
    /// taking the store when its turn comes, so that an older copy never lands
    /// last; the state lock is not held while the file is written.
    fn save_store(&self) {
        let _saving = self.saving.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (path, store) = {
            let inner = self.lock();
            (inner.path.clone(), inner.store.clone())
        };
        if let Err(error) = save(&path, &store) {
            eprintln!("updates: could not save updates.json: {error}");
        }
    }
}

/// Who asked for a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trigger {
    Automatic,
    Manual,
}

/// The updates, as the rest of the app sees them.
pub struct Updates {
    shared: Arc<Shared>,
}

impl Updates {
    /// Works out where checks go, reads `updates.json` from the cache folder
    /// and starts the thread. `app_id` is the app ID Windows knows Tickpane
    /// by, as for the reminders.
    pub fn start(app: &AppHandle, cache_dir: &Path, app_id: String, automatic: bool) -> Updates {
        let config_pubkey = app.config().plugins.0.get("updater").and_then(|updater| updater.get("pubkey")).and_then(Value::as_str).unwrap_or_default().to_string();
        let test_pubkey = test_pubkey();
        let inputs = Inputs {
            release: !cfg!(debug_assertions),
            config_pubkey: &config_pubkey,
            mock_base: source::mock_addresses().update.as_deref(),
            test_pubkey: test_pubkey.as_deref(),
        };
        let channel = channel(&inputs);
        match &channel {
            Ok(channel) => diagnostics::info("updates", if channel.mock { "checks go to the mock update server" } else { "checks go to GitHub" }),
            Err(reason) => diagnostics::info("updates", reason),
        }
        let path = cache_dir.join("updates.json");
        let now = now_ms();
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                channel,
                current_version: app.package_info().version.to_string(),
                automatic,
                phase: Phase::Idle,
                last_error: None,
                found: None,
                info: None,
                progress: None,
                store: load(&path),
                path,
                settled_from: now,
                last_try: None,
                events: Vec::new(),
                stirred: false,
                sweeping: false,
            }),
            wake: Condvar::new(),
            gate: tokio::sync::Mutex::new(()),
            exit_work_ran: Arc::new(AtomicBool::new(false)),
            saving: Mutex::new(()),
        });
        let (thread_app, thread_shared) = (app.clone(), shared.clone());
        let started = std::thread::Builder::new().name("updates".into()).spawn(move || run(thread_app, thread_shared, app_id, now, Look::of_this_run()));
        if let Err(error) = started {
            eprintln!("updates: could not start: {error}");
            diagnostics::warn("updates", &format!("the update checks could not start ({error})"));
        }
        Updates { shared }
    }

    pub fn state(&self) -> UpdateState {
        self.shared.state()
    }

    /// The `checkForUpdates` setting, handed over.
    pub fn set_automatic(&self, app: &AppHandle, on: bool) {
        self.shared.stir(|inner| inner.automatic = on);
        self.shared.emit(app);
    }

    /// "Check now": returns when the check is done. While another check is
    /// under way, its answer is the one returned.
    pub async fn check_now(&self, app: &AppHandle) -> UpdateState {
        let unable = self.shared.lock().channel.is_err();
        if unable {
            return self.state();
        }
        match self.shared.gate.try_lock() {
            Ok(_held) => {
                check(app, &self.shared, Trigger::Manual).await;
            }
            Err(_) => {
                let _held = self.shared.gate.lock().await;
            }
        }
        self.state()
    }

    /// "Install and restart": downloads the update a check of this run found,
    /// has its signature checked, does the exit work and starts the setup,
    /// which ends this copy. Only a failure returns; its sentence is kept
    /// for Settings too.
    pub async fn install(&self, app: &AppHandle) -> Result<(), String> {
        let shared = &self.shared;
        let (mut update, channel) = {
            let mut inner = shared.lock();
            let channel = inner.channel.clone().map_err(str::to_string)?;
            if inner.sweeping {
                return Err(SWEEPING.into());
            }
            if inner.phase != Phase::Idle {
                return Err(BUSY.into());
            }
            let update = inner.found.clone().ok_or_else(|| NOT_FOUND_YET.to_string())?;
            if !download_allowed(update.download_url.as_str(), &channel.downloads) {
                drop(inner);
                return Err(shared.fail(app, Failure::ElsewhereDownload, channel.mock));
            }
            inner.phase = Phase::Downloading;
            inner.progress = Some(Progress { received: 0, total: None });
            inner.last_error = None;
            (update, channel)
        };
        shared.emit(app);
        diagnostics::info("updates", &format!("downloading {}", short_text(&update.version)));

        update.timeout = Some(DOWNLOAD_TIMEOUT);
        let (progress_app, progress_shared) = (app.clone(), shared.clone());
        let (mut received, mut sent) = (0u64, Instant::now());
        let downloaded = update
            .download(
                move |chunk, total| {
                    received += chunk as u64;
                    progress_shared.lock().progress = Some(Progress { received, total });
                    if sent.elapsed() >= PROGRESS_EVERY {
                        sent = Instant::now();
                        progress_shared.emit(&progress_app);
                    }
                },
                || {},
            )
            .await;
        let bytes = match downloaded {
            Ok(bytes) => bytes,
            Err(error) => return Err(shared.fail(app, failure_of(&error, Stage::Download), channel.mock)),
        };

        shared.lock().phase = Phase::Installing;
        shared.emit(app);
        diagnostics::info("updates", &format!("the signature matched; starting the setup of {}", short_text(&update.version)));
        // The plugin writes the setup out, runs the exit work, starts the
        // setup and ends the program. The exit work blocks while the ticked
        // tasks are sent, which the async runtime must not: a thread of its own.
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let started = std::thread::Builder::new().name("update-install".into()).spawn(move || {
            let _ = sender.send(update.install(bytes));
        });
        if started.is_err() {
            return Err(shared.fail(app, Failure::NotStarted, channel.mock));
        }
        // Only reached when the setup did not start.
        let failure = match receiver.await {
            Ok(Err(error)) => failure_of(&error, Stage::Install),
            _ => Failure::NotStarted,
        };
        if shared.exit_work_ran.swap(false, SeqCst) {
            app::set_tray_icon_shown(app, true);
        }
        // Ticks and adds, refused while the setup was taking over, are taken again.
        if let Some(engine) = app.try_state::<SyncEngine>() {
            engine.set_leaving(false);
        }
        Err(shared.fail(app, failure, channel.mock))
    }

    /// For the diagnostics report, at `now` (Unix ms): plain facts, no
    /// address or key; the sentences are this module's own.
    pub fn diagnostics(&self, now: u64) -> Value {
        let inner = self.shared.lock();
        json!({
            "automatic": inner.automatic,
            "canCheck": inner.channel.is_ok(),
            "cannotCheckReason": inner.channel.as_ref().err(),
            "mock": inner.channel.as_ref().is_ok_and(|channel| channel.mock),
            "phase": inner.phase,
            "checkedMinutesAgo": inner.store.last_checked_ms.map(|at| now.saturating_sub(at) / MINUTE),
            "lastError": inner.last_error,
            "found": inner.info.as_ref().map(|info| short_text(&info.version)),
        })
    }
}

/// A test key's public half: built in first, else given when the program
/// starts. Debug builds only; a release build reads no key from outside.
fn test_pubkey() -> Option<String> {
    #[cfg(debug_assertions)]
    {
        option_env!("TICKPANE_BUILT_IN_UPDATE_PUBKEY")
            .map(str::to_string)
            .filter(|key| !key.trim().is_empty())
            .or_else(|| std::env::var("TICKPANE_UPDATE_PUBKEY").ok())
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty())
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

/// One check: latest.json read, the setup's address checked, and the result
/// kept. Returns the version to announce with the notice, for an automatic
/// check that found one not announced yet.
async fn check(app: &AppHandle, shared: &Arc<Shared>, trigger: Trigger) -> Option<String> {
    let channel = {
        let mut inner = shared.lock();
        let channel = inner.channel.clone().ok()?;
        if inner.phase != Phase::Idle {
            return None;
        }
        inner.phase = Phase::Checking;
        channel
    };
    shared.emit(app);
    let result = ask(app, shared, &channel).await;
    let now = now_ms();
    let mut announce = None;
    // Written once the lock is let go (`save_store`).
    let mut store_changed = false;
    {
        let mut inner = shared.lock();
        inner.phase = Phase::Idle;
        match result {
            Ok(found) => {
                inner.store.last_checked_ms = Some(now);
                inner.last_error = None;
                inner.last_try = Some(Try { at: now, answered: true });
                match found {
                    Some(update) => {
                        let version = update.version.clone();
                        // Found by "Check now", it is in front of the user already: no notice later.
                        // Found by an automatic check, it counts as announced once its
                        // notice has been shown (`Shared::announced`).
                        if should_announce(&version, inner.store.announced_version.as_deref()) {
                            if trigger == Trigger::Automatic {
                                announce = Some(version.clone());
                            } else {
                                inner.store.announced_version = Some(version.clone());
                            }
                        }
                        let date = update.date.and(update.raw_json.get("pub_date").and_then(Value::as_str)).map(short_text);
                        inner.info = Some(UpdateInfo { version: version.clone(), notes: update.body.as_deref().and_then(notes_text), date });
                        inner.found = Some(update);
                        diagnostics::info("updates", &format!("found {}", short_text(&version)));
                    }
                    None => {
                        inner.found = None;
                        inner.info = None;
                    }
                }
                store_changed = true;
            }
            Err(failure) => {
                inner.last_try = Some(Try { at: now, answered: failure.answered() });
                if !keeps_found(&failure) {
                    // What the server says now has no update in it to offer.
                    inner.found = None;
                    inner.info = None;
                }
                let message = sentence(&failure, channel.mock);
                diagnostics::warn("updates", &message);
                inner.last_error = Some(message);
            }
        }
    }
    if store_changed {
        shared.save_store();
    }
    shared.emit(app);
    announce
}

/// The request itself, through the plugin, with the exit work set to run
/// before a setup starts.
async fn ask(app: &AppHandle, shared: &Arc<Shared>, channel: &Channel) -> Result<Option<Update>, Failure> {
    let check_failure = |error: UpdaterError| failure_of(&error, Stage::Check);
    let endpoint = Url::parse(&channel.endpoint).map_err(|_| Failure::Other { stage: Stage::Check })?;
    let (exit_app, ran) = (app.clone(), shared.exit_work_ran.clone());
    let updater = app
        .updater_builder()
        .endpoints(vec![endpoint])
        .map_err(check_failure)?
        .pubkey(channel.pubkey.clone())
        .timeout(CHECK_TIMEOUT)
        .on_before_exit(move || {
            diagnostics::info("updates", "finishing before the setup takes over");
            // A tick or an add from here on would end with the program, unsent:
            // refused until the program has started again (or the setup did not start).
            if let Some(engine) = exit_app.try_state::<SyncEngine>() {
                engine.set_leaving(true);
            }
            app::finish_work(&exit_app);
            app::set_tray_icon_shown(&exit_app, false);
            ran.store(true, SeqCst);
        })
        .build()
        .map_err(check_failure)?;
    match updater.check().await.map_err(check_failure)? {
        Some(update) if !download_allowed(update.download_url.as_str(), &channel.downloads) => Err(Failure::ElsewhereDownload),
        found => Ok(found),
    }
}

/// The thread: keeps time for the automatic checks and owns the notice.
fn run(app: AppHandle, shared: Arc<Shared>, app_id: String, started: u64, look: Look) {
    toasts::init_thread();
    let events = shared.clone();
    let mut toaster = match Toaster::new(&app_id, GROUP, move |event| events.stir(|inner| inner.events.push(event))) {
        Ok(mut toaster) => {
            // An earlier run's notice can no longer be answered.
            toaster.clear();
            Some(toaster)
        }
        Err(error) => {
            eprintln!("updates: Windows notifications could not be used: {error}");
            None
        }
    };
    let mut last_tick = started;
    // The setups earlier updates left in the temp folder go once this copy
    // has run a while: by then the setup that started it has ended.
    let mut swept = false;

    loop {
        let now = now_ms();
        if !swept && now >= started + START_DELAY {
            // Only while nothing is downloaded or installed, and marked so that
            // no install starts meanwhile: the setup of an update about to
            // start is never taken away. The folders go without the lock held.
            let sweep = {
                let mut inner = shared.lock();
                inner.sweeping = inner.phase == Phase::Idle;
                inner.sweeping
            };
            if sweep {
                swept = true;
                let removed = remove_left_setups(&std::env::temp_dir(), &app.package_info().name);
                shared.lock().sweeping = false;
                if removed > 0 {
                    diagnostics::info("updates", &format!("removed {removed} setup folder(s) earlier updates left in the temp folder"));
                }
            }
        }
        let (events, due) = {
            let mut inner = shared.lock();
            inner.stirred = false;
            if now > last_tick + TICK.as_millis() as u64 + GAP {
                // Asleep, or the clock put forward: as after a start, the network may not be back yet.
                inner.settled_from = now;
            }
            let schedule = Schedule { settled_from: inner.settled_from, last_checked: inner.store.last_checked_ms, last_try: inner.last_try };
            let due = next_check(inner.automatic && inner.channel.is_ok(), &schedule, now);
            (std::mem::take(&mut inner.events), due)
        };
        last_tick = now;

        for event in events {
            match event {
                ToastEvent::Activated { tag, .. } => {
                    if let Some(toaster) = &mut toaster {
                        toaster.forget(&tag);
                    }
                    let handle = app.clone();
                    if let Err(error) = app.run_on_main_thread(move || app::open_settings_at(&handle, SETTINGS_SECTION)) {
                        eprintln!("updates: could not open the settings: {error}");
                    }
                }
                ToastEvent::Failed { tag, error } => {
                    eprintln!("updates: Windows could not show the notification {tag}: {error}");
                    if let Some(toaster) = &mut toaster {
                        toaster.forget(&tag);
                    }
                }
            }
        }

        if due.is_some_and(|due| due <= now) {
            // Passed over while "Check now", a download or an install is under way.
            let announce = tauri::async_runtime::block_on(async {
                let Ok(_held) = shared.gate.try_lock() else {
                    return None;
                };
                check(&app, &shared, Trigger::Automatic).await
            });
            if let Some(version) = announce {
                let shown = match &mut toaster {
                    Some(toaster) => toaster.show(&notice(&version, look)),
                    None => Err("Windows notifications could not be used.".to_string()),
                };
                match shown {
                    Ok(()) => {
                        // Not before: a notice that could not be shown is tried again at the next check.
                        shared.announced(&version);
                        diagnostics::info("updates", "the notice of the update was shown");
                    }
                    Err(error) => diagnostics::warn("updates", &format!("the notice of the update could not be shown ({error})")),
                }
            }
        }

        let inner = shared.lock();
        let wait = wait_for(due, now_ms());
        if inner.events.is_empty() && !inner.stirred {
            drop(shared.wake.wait_timeout_while(inner, wait, |inner| inner.events.is_empty() && !inner.stirred));
        }
    }
}

// ---------------------------------------------------------------------------
// Setups left behind

/// Whether a folder in the temp folder is one the updater plugin made for an
/// update's setup and keeps afterwards: `<product>-<version>-updater-<random>`,
/// with this copy's own product name ("Tickpane", "Tickpane test main"), so
/// that one copy never touches another's.
pub(crate) fn is_left_setup_folder(name: &str, product: &str) -> bool {
    let Some(rest) = name.strip_prefix(product).and_then(|rest| rest.strip_prefix('-')) else {
        return false;
    };
    let Some((version, random)) = rest.split_once("-updater-") else {
        return false;
    };
    let version_ok = version.starts_with(|c: char| c.is_ascii_digit()) && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    version_ok && !random.is_empty() && random.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Removes the setups that earlier updates left in `temp`, and says how many
/// went. Only folders (never what a link points to); one still in use stays
/// for the next start.
fn remove_left_setups(temp: &Path, product: &str) -> usize {
    let Ok(entries) = fs::read_dir(temp) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let left = name.to_str().is_some_and(|name| is_left_setup_folder(name, product));
        if left && entry.file_type().is_ok_and(|kind| kind.is_dir()) && fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// How long the thread sleeps: until the check is due, within `MIN_WAIT`
/// and `TICK`, or `TICK` with none due.
fn wait_for(due: Option<u64>, now: u64) -> Duration {
    due.map_or(TICK, |due| Duration::from_millis(due.saturating_sub(now)).clamp(MIN_WAIT, TICK))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// The commands

/// Everything Settings shows about updates.
#[tauri::command]
pub fn get_update_state(app: AppHandle) -> UpdateState {
    app.state::<Updates>().state()
}

/// Switches the automatic checks on or off; "Check now" works either way.
#[tauri::command]
pub fn set_check_for_updates(app: AppHandle, on: bool) -> UpdateState {
    app::set_check_for_updates(&app, on);
    app.state::<Updates>().state()
}

/// "Check now": returns once the check is done.
#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> UpdateState {
    let updates = app.state::<Updates>();
    updates.check_now(&app).await
}

/// "Install and restart". On success the program ends, so the page never
/// sees the answer; the error is a sentence for the user.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let updates = app.state::<Updates>();
    updates.install(&app).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IFRFU1QK";

    fn release(config_pubkey: &str) -> Inputs<'_> {
        Inputs { release: true, config_pubkey, ..Inputs::default() }
    }

    #[test]
    fn the_release_endpoint_is_the_latest_release_on_github() {
        assert_eq!(RELEASE_ENDPOINT, "https://github.com/bostan7/tickpane/releases/latest/download/latest.json");
        assert_eq!(RELEASE_DOWNLOADS, "https://github.com/bostan7/tickpane/releases/download/");
    }

    #[test]
    fn a_release_build_asks_github_with_the_configured_key_and_nothing_else() {
        let channel = channel(&release(KEY)).unwrap();
        assert_eq!(channel, Channel { endpoint: RELEASE_ENDPOINT.into(), pubkey: KEY.into(), downloads: RELEASE_DOWNLOADS.into(), mock: false });
        // A mock and a test key given to a release build change nothing.
        let tempted = Inputs { mock_base: Some("http://127.0.0.1:8798"), test_pubkey: Some("another key"), ..release(KEY) };
        assert_eq!(super::channel(&tempted).unwrap(), channel);
        // Without the configured key it asks nothing at all, whatever else it is given.
        assert_eq!(super::channel(&release("")), Err(NO_KEY));
        assert_eq!(super::channel(&release("  \n")), Err(NO_KEY));
        assert_eq!(super::channel(&Inputs { test_pubkey: Some(KEY), mock_base: Some("http://127.0.0.1:8798"), ..release("") }), Err(NO_KEY));
        assert_eq!(NO_KEY, "This copy was built without Tickpane's update key, so it does not check for updates.");
    }

    #[test]
    fn a_debug_build_never_asks_github() {
        let debug = |mock_base: Option<&'static str>, test_pubkey: Option<&'static str>, config_pubkey: &'static str| {
            super::channel(&Inputs { release: false, config_pubkey, mock_base, test_pubkey })
        };
        // No mock: nothing at all, even with a key.
        assert_eq!(debug(None, Some(KEY), KEY), Err(NO_MOCK));
        assert_eq!(debug(Some("  "), Some(KEY), KEY), Err(NO_MOCK));
        assert_eq!(NO_MOCK, "This test copy checks for updates only against a mock update server, and none was given.");
        // The mock, with the test key only: the release key is never used against it.
        let mock = debug(Some("http://127.0.0.1:8798/"), Some(" test-key "), KEY).unwrap();
        assert_eq!(mock, Channel { endpoint: "http://127.0.0.1:8798/latest.json".into(), pubkey: "test-key".into(), downloads: "http://127.0.0.1:8798/".into(), mock: true });
        assert_eq!(debug(Some("http://127.0.0.1:8798"), None, KEY), Err(NO_TEST_KEY));
        assert_eq!(debug(Some("http://127.0.0.1:8798"), Some(""), KEY), Err(NO_TEST_KEY));
        assert_eq!(debug(Some("http://127.0.0.1:8798"), None, ""), Err(NO_TEST_KEY));
        assert_eq!(debug(Some("http://localhost:8798/updates"), Some(KEY), "").unwrap().endpoint, "http://localhost:8798/updates/latest.json");
        assert_eq!(debug(Some("http://[::1]:8798"), Some(KEY), "").unwrap().downloads, "http://[::1]:8798/");
        // Only a server on this PC: GitHub, or anything else, is refused as a mock.
        for elsewhere in [
            "https://github.com/bostan7/tickpane/releases/latest/download",
            "https://example.com",
            "http://192.168.1.20:8798",
            "http://127.0.0.1.example.com:8798",
            "http://user@127.0.0.1:8798",
            "http://127.0.0.1:8798/?x=1",
            "file:///C:/updates",
            "not an address",
        ] {
            assert_eq!(debug(Some(elsewhere), Some(KEY), KEY), Err(MOCK_NOT_LOCAL), "{elsewhere}");
        }
        for each in [debug(Some("http://127.0.0.1:8798"), Some(KEY), KEY).unwrap(), debug(Some("http://localhost:1"), Some(KEY), "").unwrap()] {
            assert!(!each.endpoint.contains("github") && !each.downloads.contains("github"), "{each:?}");
        }
    }

    #[test]
    fn only_tickpane_s_release_downloads_are_fetched_in_a_release_build() {
        let allowed = |url: &str| download_allowed(url, RELEASE_DOWNLOADS);
        assert!(allowed("https://github.com/bostan7/tickpane/releases/download/v1.0.1/Tickpane_1.0.1_x64-setup.exe"));
        assert!(allowed("https://github.com/bostan7/tickpane/releases/download/v1.2.0-beta.1/Tickpane_1.2.0-beta.1_x64-setup.exe"));
        // The host is written in small letters once read, and :443 is https's own port.
        assert!(allowed("https://GITHUB.COM/bostan7/tickpane/releases/download/v1.0.1/Tickpane_1.0.1_x64-setup.exe"));
        assert!(allowed("https://github.com:443/bostan7/tickpane/releases/download/v1.0.1/x.exe"));
        for refused in [
            // Another repository whose name starts the same.
            "https://github.com/bostan7/tickpane.evil/releases/download/v1.0.1/x.exe",
            "https://github.com/bostan7/tickpane-evil/releases/download/v1.0.1/x.exe",
            "https://github.com/bostan7/tickpanex/releases/download/v1.0.1/x.exe",
            // Out of the downloads by the path.
            "https://github.com/bostan7/tickpane/releases/download/../../x",
            "https://github.com/bostan7/tickpane/releases/download/%2e%2e/%2e%2e/other/x.exe",
            "https://github.com/bostan7/tickpane/releases/download/v1/..%2f..%2fx.exe",
            "https://github.com/bostan7/tickpane/releases/download/v1%5C..%5Cx.exe",
            "https://github.com/bostan7/tickpane/releases/download/v1//x.exe",
            "https://github.com/bostan7/tickpane/releases/download/",
            "https://github.com/bostan7/tickpane/releases/download",
            "https://github.com/bostan7/tickpane/releases/latest/download/x.exe",
            "https://github.com/bostan7/Tickpane/releases/download/v1.0.1/x.exe",
            // Other hosts, and ones made to look like GitHub.
            "https://evil.com/bostan7/tickpane/releases/download/v1.0.1/x.exe",
            "https://github.com.evil.com/bostan7/tickpane/releases/download/v1.0.1/x.exe",
            "https://github.com@evil.com/bostan7/tickpane/releases/download/v1.0.1/x.exe",
            "https://evil.com@github.com/bostan7/tickpane/releases/download/v1.0.1/x.exe",
            "https://github.com:8443/bostan7/tickpane/releases/download/v1.0.1/x.exe",
            "https://objects.githubusercontent.com/bostan7/tickpane/releases/download/v1.0.1/x.exe",
            // Not https.
            "http://github.com/bostan7/tickpane/releases/download/v1.0.1/x.exe",
            // A query or a fragment.
            "https://github.com/bostan7/tickpane/releases/download/v1.0.1/x.exe?y=1",
            "https://github.com/bostan7/tickpane/releases/download/v1.0.1/x.exe#y",
            "not an address",
            "",
        ] {
            assert!(!allowed(refused), "{refused}");
        }
    }

    #[test]
    fn a_test_copy_fetches_only_from_the_mock() {
        let mock = super::channel(&Inputs { release: false, config_pubkey: KEY, mock_base: Some("http://127.0.0.1:8798"), test_pubkey: Some(KEY) }).unwrap();
        assert!(download_allowed("http://127.0.0.1:8798/Tickpane_1.0.1_x64-setup.exe", &mock.downloads));
        assert!(download_allowed("http://127.0.0.1:8798/files/v1.0.1/Tickpane_1.0.1_x64-setup.exe", &mock.downloads));
        for refused in [
            "https://github.com/bostan7/tickpane/releases/download/v1.0.1/Tickpane_1.0.1_x64-setup.exe",
            "http://127.0.0.1:8799/Tickpane_1.0.1_x64-setup.exe",
            "http://127.0.0.1:87980/x.exe",
            "http://localhost:8798/x.exe",
            "http://127.0.0.1:8798/../x.exe/..",
            "http://127.0.0.1:8798/",
        ] {
            assert!(!download_allowed(refused, &mock.downloads), "{refused}");
        }
    }

    fn schedule(settled_from: u64, last_checked: Option<u64>, last_try: Option<Try>) -> Schedule {
        Schedule { settled_from, last_checked, last_try }
    }

    #[test]
    fn the_first_check_comes_a_minute_after_the_start() {
        let start = 1_000 * HOUR;
        // A fresh install, and one that last checked yesterday.
        assert_eq!(next_check(true, &schedule(start, None, None), start), Some(start + MINUTE));
        assert_eq!(next_check(true, &schedule(start, Some(start - 30 * HOUR), None), start), Some(start + MINUTE));
        // Even one that checked three hours ago, at each start.
        assert_eq!(next_check(true, &schedule(start, Some(start - 3 * HOUR), None), start), Some(start + MINUTE));
    }

    #[test]
    fn then_once_a_day_while_it_runs() {
        let start = 1_000 * HOUR;
        let checked = start + MINUTE;
        let after = schedule(start, Some(checked), Some(Try { at: checked, answered: true }));
        assert_eq!(next_check(true, &after, checked + 5 * HOUR), Some(checked + 24 * HOUR));
        // A server that answered with an error counts as an answer: a day too.
        let refused = schedule(start, None, Some(Try { at: checked, answered: false }));
        assert_eq!(next_check(true, &refused, checked), Some(checked + HOUR));
        assert!(Failure::ErrorAnswer { stage: Stage::Check }.answered() && Failure::NoWindowsSetup.answered() && Failure::ElsewhereDownload.answered());
        assert!(!Failure::Unreachable { stage: Stage::Check, timed_out: true }.answered());
    }

    #[test]
    fn a_day_that_went_by_asleep_is_caught_up_a_minute_after_waking() {
        let start = 1_000 * HOUR;
        let checked = start + MINUTE;
        // Asleep for two days: the thread sees the clock jump, and the PC woke at `woke`.
        let woke = checked + 50 * HOUR;
        let after = schedule(woke, Some(checked), Some(Try { at: checked, answered: true }));
        assert_eq!(next_check(true, &after, woke), Some(woke + MINUTE));
        // Woken before the day was over: the day still counts.
        let early = checked + 10 * HOUR;
        assert_eq!(next_check(true, &schedule(early, Some(checked), Some(Try { at: checked, answered: true })), early), Some(checked + 24 * HOUR));
        // The thread itself notices the jump by the wall clock.
        assert_eq!(wait_for(Some(woke + MINUTE), woke), Duration::from_secs(60));
        assert_eq!(wait_for(None, woke), TICK);
        assert_eq!(wait_for(Some(woke + 10 * HOUR), woke), TICK);
    }

    #[test]
    fn never_more_than_once_an_hour_by_itself() {
        let start = 1_000 * HOUR;
        // A check 20 minutes before this start (a restart): the first one waits for the hour.
        assert_eq!(next_check(true, &schedule(start, Some(start - 20 * MINUTE), None), start), Some(start + 40 * MINUTE));
        // "Check now" a moment ago counts too.
        let now = start + 2 * HOUR;
        assert_eq!(next_check(true, &schedule(start, Some(now), Some(Try { at: now, answered: true })), now), Some(now + 24 * HOUR));
        // Could not reach the server: an hour later, and no sooner.
        assert_eq!(next_check(true, &schedule(start, None, Some(Try { at: now, answered: false })), now), Some(now + HOUR));
        // The thread never wakes in a spin when a check had to be passed over.
        assert_eq!(wait_for(Some(now - 5), now), MIN_WAIT);
        // A clock put back: times ahead of it are not gone by, so the check is not put off for days.
        let ahead = schedule(start, Some(now + 48 * HOUR), Some(Try { at: now + 48 * HOUR, answered: true }));
        assert_eq!(next_check(true, &ahead, now), Some(start + MINUTE));
    }

    #[test]
    fn switched_off_or_unable_there_is_none() {
        let start = 1_000 * HOUR;
        assert_eq!(next_check(false, &schedule(start, None, None), start + 10 * INTERVAL), None);
        assert_eq!(next_check(false, &schedule(start, Some(start - 100 * HOUR), Some(Try { at: start, answered: false })), start + HOUR), None);
    }

    #[test]
    fn each_new_version_is_announced_once() {
        assert!(should_announce("1.0.1", None));
        assert!(!should_announce("1.0.1", Some("1.0.1")));
        assert!(should_announce("1.0.2", Some("1.0.1")));
        assert!(should_announce("1.10.0", Some("1.9.9")));
        // An older one found later (a release taken back) is not news.
        assert!(!should_announce("1.0.1", Some("1.0.2")));
        // A release after its pre-releases, pre-releases in order.
        assert!(should_announce("1.1.0", Some("1.1.0-beta.2")));
        assert!(should_announce("1.1.0-beta.10", Some("1.1.0-beta.2")));
        assert!(should_announce("1.1.0-rc.1", Some("1.1.0-beta.9")));
        assert!(!should_announce("1.1.0-beta.1", Some("1.1.0")));
        assert!(!should_announce("1.1.0-beta", Some("1.1.0-beta.1")));
        // Build data does not count.
        assert!(!should_announce("1.0.1+build.5", Some("1.0.1")));
        // What cannot be compared is news when it differs.
        assert!(should_announce("1.0.1", Some("garbage")));
        assert!(!should_announce("odd", Some("odd")));
        assert_eq!(parse_version("1.0"), None);
        assert_eq!(parse_version("1.0.0.0"), None);
        assert_eq!(parse_version("01x.0.0"), None);
        assert_eq!(parse_version("1.0.0-"), None);
    }

    #[test]
    fn the_notice_is_quiet_and_says_what_to_do() {
        let toast = notice("1.0.1", Look::default());
        assert_eq!(toast.title, "Tickpane 1.0.1 is ready to install");
        assert_eq!(toast.lines, ["Open Settings to install it. Nothing changes until you do."]);
        assert!(toast.quiet && !toast.stays && toast.buttons.is_empty() && toast.attribution.is_none());
        let text = toasts::xml(&toast);
        assert!(text.contains(r#"<audio silent="true"/>"#) && !text.contains("scenario"), "{text}");
        // A test run labels it.
        let test = notice("1.0.1", Look { labelled: true, quiet: true });
        assert_eq!(test.title, "[Test] Tickpane 1.0.1 is ready to install");
        assert!(test.attribution.is_some());
    }

    #[test]
    fn failures_read_as_plain_sentences_without_addresses() {
        let cases = [
            (Failure::Unreachable { stage: Stage::Check, timed_out: false }, "Could not reach GitHub to check for updates."),
            (Failure::Unreachable { stage: Stage::Check, timed_out: true }, "GitHub took too long to answer the check for updates."),
            (Failure::Unreachable { stage: Stage::Download, timed_out: false }, "Could not reach GitHub to download the update. Nothing was installed."),
            (Failure::ErrorAnswer { stage: Stage::Check }, "GitHub did not give the update information just now. Try again later."),
            (Failure::ErrorAnswer { stage: Stage::Download }, "GitHub did not give the update's setup just now. Nothing was installed."),
            (Failure::BadSignature, "The update's signature did not match. Nothing was installed."),
            (
                Failure::VersionMismatch { announced: "1.0.2".into(), signed: "1.0.1".into() },
                "The update is for version 1.0.2, but its signature is for 1.0.1. Nothing was installed.",
            ),
            (Failure::NotStarted, "Windows did not start the update's setup. Nothing was installed."),
            (
                Failure::ElsewhereDownload,
                "The update information points to a download outside Tickpane's releases on GitHub, so Tickpane did not use it. Nothing was installed.",
            ),
        ];
        for (failure, expected) in cases {
            assert_eq!(sentence(&failure, false), expected);
        }
        assert_eq!(sentence(&Failure::Unreachable { stage: Stage::Check, timed_out: false }, true), "Could not reach the mock update server to check for updates.");
        assert_eq!(sentence(&Failure::Unreachable { stage: Stage::Check, timed_out: true }, true), "The mock update server took too long to answer the check for updates.");
        let every = [
            Failure::Unreachable { stage: Stage::Install, timed_out: true },
            Failure::Unreadable,
            Failure::NoWindowsSetup,
            Failure::UnsignedVersion,
            Failure::NotASetup,
            Failure::Insecure,
            Failure::Other { stage: Stage::Check },
            Failure::Other { stage: Stage::Install },
        ];
        for failure in every {
            for mock in [false, true] {
                let text = sentence(&failure, mock);
                assert!(text.ends_with('.') && !text.contains("://") && !text.contains("127.0.0.1"), "{text}");
            }
        }
    }

    #[test]
    fn the_plugin_s_errors_become_failures() {
        use UpdaterError as E;
        assert_eq!(failure_of(&E::ReleaseNotFound, Stage::Check), Failure::ErrorAnswer { stage: Stage::Check });
        assert_eq!(failure_of(&E::Network("Download request failed with status: 404".into()), Stage::Download), Failure::ErrorAnswer { stage: Stage::Download });
        assert_eq!(failure_of(&E::Serialization(serde_json::from_str::<u8>("x").unwrap_err()), Stage::Check), Failure::Unreadable);
        assert_eq!(failure_of(&E::UrlParse(Url::parse("nope").unwrap_err()), Stage::Check), Failure::Unreadable);
        assert_eq!(failure_of(&E::TargetsNotFound(vec!["windows-x86_64-nsis".into()]), Stage::Check), Failure::NoWindowsSetup);
        assert_eq!(failure_of(&E::SignatureUtf8("x".into()), Stage::Download), Failure::BadSignature);
        assert_eq!(
            failure_of(&E::SignedVersionMismatch { signed: "1.0.1".into(), announced: "1.0.2".into() }, Stage::Download),
            Failure::VersionMismatch { announced: "1.0.2".into(), signed: "1.0.1".into() }
        );
        // What comes from outside is kept short and plain in the sentence.
        let long = E::SignedVersionMismatch { signed: format!("1.0.1\n{}", "9".repeat(200)), announced: "1.0.2 <b>".into() };
        let Failure::VersionMismatch { announced, signed } = failure_of(&long, Stage::Download) else { panic!("not a mismatch") };
        assert_eq!((announced.as_str(), signed.len()), ("1.0.2<b>", MAX_SHORT));
        assert_eq!(failure_of(&E::MissingSignedVersion, Stage::Download), Failure::UnsignedVersion);
        assert_eq!(failure_of(&E::InvalidUpdaterFormat, Stage::Install), Failure::NotASetup);
        assert_eq!(failure_of(&E::InsecureTransportProtocol, Stage::Check), Failure::Insecure);
        assert_eq!(failure_of(&E::Io(io::Error::other("x")), Stage::Install), Failure::NotStarted);
        assert_eq!(failure_of(&E::Io(io::Error::other("x")), Stage::Check), Failure::Other { stage: Stage::Check });
        assert_eq!(failure_of(&E::EmptyEndpoints, Stage::Check), Failure::Other { stage: Stage::Check });
    }

    #[test]
    fn release_notes_and_dates_are_tidied() {
        assert_eq!(notes_text("  Fixes:\n- one\u{7}\n\t- two  ").as_deref(), Some("Fixes:\n- one\n\t- two"));
        assert_eq!(notes_text(" \n "), None);
        assert_eq!(notes_text(&"x".repeat(MAX_NOTES + 10)).map(|notes| notes.len()), Some(MAX_NOTES));
        assert_eq!(short_text("2026-11-25T10:00:00Z"), "2026-11-25T10:00:00Z");
    }

    #[test]
    fn the_state_has_the_names_the_pages_read() {
        let state = UpdateState {
            current_version: "1.0.0".into(),
            can_check: true,
            cannot_check_reason: None,
            automatic: true,
            phase: Phase::Downloading,
            last_checked: Some(1_764_000_000_000),
            last_error: None,
            update: Some(UpdateInfo { version: "1.0.1".into(), notes: Some("Fixes".into()), date: Some("2026-11-25T10:00:00Z".into()) }),
            progress: Some(Progress { received: 10, total: Some(100) }),
            mock: true,
        };
        assert_eq!(
            serde_json::to_value(&state).unwrap(),
            json!({
                "currentVersion": "1.0.0", "canCheck": true, "cannotCheckReason": null, "automatic": true, "phase": "downloading",
                "lastChecked": 1_764_000_000_000u64, "lastError": null,
                "update": { "version": "1.0.1", "notes": "Fixes", "date": "2026-11-25T10:00:00Z" },
                "progress": { "received": 10, "total": 100 }, "mock": true
            })
        );
        for (phase, word) in [(Phase::Idle, "idle"), (Phase::Checking, "checking"), (Phase::Downloading, "downloading"), (Phase::Installing, "installing")] {
            assert_eq!(serde_json::to_value(phase).unwrap(), word);
        }
        let quiet = UpdateState { can_check: false, cannot_check_reason: Some(NO_KEY.into()), update: None, progress: None, phase: Phase::Idle, ..state };
        let value = serde_json::to_value(&quiet).unwrap();
        assert_eq!((value["update"].is_null(), value["progress"].is_null(), value["cannotCheckReason"].as_str()), (true, true, Some(NO_KEY)));
    }

    #[test]
    fn updates_json_reads_back_and_a_bad_one_is_a_fresh_start() {
        let folder = std::env::temp_dir().join(format!("tickpane-updates-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = folder.join("updates.json");
        assert_eq!(load(&path), Store::default());
        let store = Store { version: 0, last_checked_ms: Some(1_764_000_000_000), announced_version: Some("1.0.1".into()) };
        save(&path, &store).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"version":1,"lastCheckedMs":1764000000000,"announcedVersion":"1.0.1"}"#);
        assert_eq!(load(&path), Store { version: STORE_VERSION, ..store });
        assert!(!folder.join("updates.json.tmp").exists());
        for (text, expected) in [
            ("not json", Store { version: STORE_VERSION, ..Store::default() }),
            (r#"{"lastCheckedMs":"soon","announcedVersion":"<script>"}"#, Store { version: STORE_VERSION, ..Store::default() }),
            (r#"{"lastCheckedMs":5,"announcedVersion":7}"#, Store { version: STORE_VERSION, last_checked_ms: Some(5), announced_version: None }),
        ] {
            fs::write(&path, text).unwrap();
            assert_eq!(load(&path), expected, "{text}");
        }
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_failed_check_takes_back_an_earlier_offer_only_when_the_server_answered() {
        // Offline or too slow: what an earlier check found stays on offer (its signature is checked when it is downloaded).
        assert!(keeps_found(&Failure::Unreachable { stage: Stage::Check, timed_out: false }));
        assert!(keeps_found(&Failure::Unreachable { stage: Stage::Check, timed_out: true }));
        // An answer that cannot be used is what the server says now: nothing to offer.
        for failure in [Failure::ErrorAnswer { stage: Stage::Check }, Failure::Unreadable, Failure::NoWindowsSetup, Failure::ElsewhereDownload, Failure::Insecure] {
            assert!(!keeps_found(&failure), "{failure:?}");
        }
    }

    #[test]
    fn only_this_copy_s_own_left_setup_folders_are_taken_for_one() {
        for name in ["Tickpane-1.0.1-updater-YYNpHv", "Tickpane-1.2.0-beta.1-updater-a1B2c3", "Tickpane-10.0.0+build.5-updater-Zz9"] {
            assert!(is_left_setup_folder(name, "Tickpane"), "{name}");
        }
        assert!(is_left_setup_folder("Tickpane test main-1.0.1-updater-x1y2z3", "Tickpane test main"));
        for name in [
            "Tickpane test main-1.0.1-updater-x1y2z3",
            "Tickpane-1.0.1-updater-",
            "Tickpane-1.0.1-updater-a b",
            "Tickpane-1.0.1-updater-..",
            "Tickpane-updater-abc",
            "Tickpane-v1.0.1-updater-abc",
            "Tickpane-1.0.1",
            "Tickpane",
            "Tickpanes-1.0.1-updater-abc",
            "Other-1.0.1-updater-abc",
            "tickpane-cache",
        ] {
            assert!(!is_left_setup_folder(name, "Tickpane"), "{name}");
        }
        assert!(!is_left_setup_folder("Tickpane-1.0.1-updater-abc", "Tickpane test main"));
    }

    #[test]
    fn the_left_setup_folders_are_removed_and_nothing_else() {
        let temp = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(".tickpane-test").join("unit").join(format!("updates-sweep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let left = temp.join("Tickpane-1.0.1-updater-YYNpHv");
        fs::create_dir_all(&left).unwrap();
        fs::write(left.join("Tickpane-1.0.1-installer.exe"), b"MZ").unwrap();
        let other_copy = temp.join("Tickpane test main-1.0.1-updater-x1y2z3");
        fs::create_dir_all(&other_copy).unwrap();
        let unrelated = temp.join("Tickpane-notes");
        fs::create_dir_all(&unrelated).unwrap();
        // A file with a folder's name is not a folder.
        fs::write(temp.join("Tickpane-1.0.2-updater-file01"), b"x").unwrap();
        assert_eq!(remove_left_setups(&temp, "Tickpane"), 1);
        assert!(!left.exists());
        assert!(other_copy.exists() && unrelated.exists() && temp.join("Tickpane-1.0.2-updater-file01").exists());
        assert_eq!(remove_left_setups(&temp.join("missing"), "Tickpane"), 0);
        let _ = fs::remove_dir_all(&temp);
    }
}
