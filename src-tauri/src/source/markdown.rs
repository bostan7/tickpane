//! A folder of Markdown notes (an Obsidian vault) as the fourth task source.
//!
//! Its "secret" is the folder's path. Each note is a project, the heading a
//! task is under its section, and a task indented under another its subtask;
//! the task lines are those of the Obsidian Tasks plugin (`markdown::line`).
//!
//! - A read looks at every note's size and time and reads only those that
//!   changed (`markdown::index`); the index of the notes is kept in the
//!   cache folder (`markdown-index.json`), so that ids last and the first
//!   read after a restart only looks at the notes. A change in the folder
//!   wakes the engine (`markdown::watch`).
//! - A change is worked out on the note as it is on disk just then, changes
//!   only the task's line (or adds the next occurrence of a repeating task
//!   above it) and replaces the note whole and at once (`markdown::write`,
//!   `markdown::files`). A note in use by another program makes the change
//!   wait in the queue; a line that changed meanwhile, a read-only note or a
//!   change notes cannot hold is refused, and nothing is written. A change
//!   carried out is remembered by its id, so that it is never carried out
//!   twice. A done line is never deleted.
//! - In a test run (debug builds) only folders inside the test folder
//!   (`TICKPANE_MARKDOWN_ROOT`) are opened.
//!
//! Nothing here logs a path, a note's name or a task's text: counts,
//! milliseconds and kinds of error only.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::model::{ApiError, CompletedTask, Refusals, SyncDelta, Task};
use super::{Capabilities, Change, ChangeKind, Descriptions, Fut, NewTask, Source, SourceKind};
use crate::diagnostics;
use crate::markdown::clock;
use crate::markdown::date::Date;
use crate::markdown::files::{self, ReadFailure, WriteFailure};
use crate::markdown::glob::Ignore;
use crate::markdown::index::{self, folder_key, in_use, path_key, project_id, ReadRules, SavedVault, Vault};
use crate::markdown::line::{self, Priority};
use crate::markdown::watch::{Watch, Waker};
use crate::markdown::write::{self, Outcome, Target};

/// The inbox note when the user names none.
pub const DEFAULT_INBOX: &str = "Tickpane.md";
/// In the cache folder.
pub const INDEX_FILE: &str = "markdown-index.json";
/// What the cursor of a read starts with; another cursor makes a full read.
const CURSOR: &str = "md1";
const INDEX_VERSION: u32 = 1;
/// Other folders' entries the index file keeps, besides the one in use.
const OTHER_FOLDERS_KEPT: usize = 3;
/// When a line was completed, and for which task, is remembered this long.
const COMPLETED_KEPT_MS: u64 = 3 * 24 * 60 * 60 * 1000;
const APP_SCHEME: &str = "obsidian";
const GONE: &str = "That task is no longer in your notes.";
const NO_FOLDER_FOR_TESTS: &str = "This test run has no test folder for Markdown notes.";
const OUTSIDE_TEST_FOLDER: &str = "This test run opens only folders inside its test folder for Markdown notes.";
const DRIVE: &str = "Choose the folder that holds your notes, not a whole drive.";
const BAD_INBOX: &str = "The inbox note must be a .md file inside the notes folder, such as Tickpane.md.";
const BAD_TAG: &str = "The tag filter must be one tag, such as #task.";

// ---------------------------------------------------------------------------
// Options

/// The Markdown options in the settings (`markdown`). Mirrored by
/// `MarkdownOptions` in src/lib/backend.ts. Each field that cannot be read
/// is its default; the others stay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MarkdownOptions {
    /// The note adds go to, inside the notes folder, with `/`.
    #[serde(deserialize_with = "text_or_default")]
    pub inbox: String,
    /// The heading of the inbox under which adds go; empty for its end.
    #[serde(deserialize_with = "text_or_default")]
    pub heading: String,
    /// Ignore patterns, one per entry (`markdown::glob`).
    #[serde(deserialize_with = "texts_or_none")]
    pub ignore: Vec<String>,
    /// Only lines with this tag are tasks ("#task"); empty for every task line.
    #[serde(deserialize_with = "text_or_default")]
    pub tag_filter: String,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        MarkdownOptions { inbox: DEFAULT_INBOX.to_string(), heading: String::new(), ignore: Vec::new(), tag_filter: String::new() }
    }
}

fn text_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.as_ref().and_then(Value::as_str).map(str::to_string).unwrap_or_default())
}

fn texts_or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let value = Option::<Value>::deserialize(deserializer)?;
    let texts = value.as_ref().and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect());
    Ok(texts.unwrap_or_default())
}

/// Characters a file name cannot hold on Windows.
fn bad_in_name(c: char) -> bool {
    c.is_control() || "<>:\"|?*".contains(c)
}

/// A tag the way Obsidian reads one: no spaces, none of the characters that
/// end a tag, not only digits.
fn tag_name(text: &str) -> Option<String> {
    let name = text.trim().trim_start_matches('#').trim();
    let fits = !name.is_empty()
        && name.len() <= 100
        && !name.chars().any(|c| c.is_whitespace() || c.is_control() || "!@#$%^&*(),.?\":{}|<>[]`'=;~+\\".contains(c))
        && !name.chars().all(|c| c.is_ascii_digit());
    fits.then(|| name.to_string())
}

/// The options as they are kept: the inbox a `.md` path inside the folder,
/// the heading one line without its `#`s, the patterns one per entry, the tag
/// with its `#`. The error is a sentence for the user.
pub fn checked_options(options: MarkdownOptions) -> Result<MarkdownOptions, String> {
    let inbox = options.inbox.trim().replace('\\', "/");
    let inbox = inbox.trim_start_matches("./").to_string();
    let parts: Vec<&str> = inbox.split('/').collect();
    let inbox_ok = files::is_note_name(&inbox)
        && !inbox.starts_with('/')
        && parts.iter().all(|part| !part.is_empty() && !part.starts_with('.') && part.trim() == *part && !part.chars().any(bad_in_name))
        && inbox.len() <= 260;
    if !inbox_ok {
        return Err(BAD_INBOX.to_string());
    }
    let heading = options.heading.trim().trim_start_matches('#').trim().to_string();
    if heading.chars().any(char::is_control) || heading.len() > 200 {
        return Err("The heading must be one line of at most 200 characters.".to_string());
    }
    let ignore: Vec<String> = options.ignore.iter().flat_map(|pattern| pattern.lines()).map(str::trim).filter(|pattern| !pattern.is_empty()).map(str::to_string).collect();
    if ignore.len() > 200 || ignore.iter().any(|pattern| pattern.len() > 500) {
        return Err("Keep to at most 200 ignore patterns of at most 500 characters each.".to_string());
    }
    let tag_filter = match options.tag_filter.trim() {
        "" => String::new(),
        tag => format!("#{}", tag_name(tag).ok_or_else(|| BAD_TAG.to_string())?),
    };
    Ok(MarkdownOptions { inbox, heading, ignore, tag_filter })
}

/// The rules a read goes by, and what in the options cannot be used, as sentences.
fn rules_of(options: &MarkdownOptions) -> (ReadRules, Vec<String>) {
    let (ignore, unreadable) = Ignore::new(&options.ignore);
    let mut problems: Vec<String> = unreadable.iter().map(|pattern| format!("The ignore pattern “{pattern}” cannot be read, so it ignores nothing.")).collect();
    let checked = checked_options(options.clone());
    let inbox = match &checked {
        Ok(checked) => checked.inbox.clone(),
        Err(_) => {
            problems.push(format!("The inbox note in the settings cannot be used, so new tasks go to {DEFAULT_INBOX}."));
            DEFAULT_INBOX.to_string()
        }
    };
    let tag_filter = tag_name(&options.tag_filter);
    if !options.tag_filter.trim().is_empty() && tag_filter.is_none() {
        problems.push("The tag filter in the settings cannot be read, so every task line counts.".to_string());
    }
    (ReadRules { ignore, tag_filter, inbox }, problems)
}

// ---------------------------------------------------------------------------
// Which folders a run may open

#[derive(Clone, Debug, Default)]
pub struct Folders {
    /// Only folders inside `root` (a test run).
    limited: bool,
    root: Option<PathBuf>,
}

impl Folders {
    /// As this run was started: limited to `TICKPANE_MARKDOWN_ROOT` in a test run.
    pub fn of_this_run() -> Folders {
        Folders { limited: super::markdown_folders_limited(), root: super::markdown_test_root().map(Path::to_path_buf) }
    }

    /// Any folder, as a release build.
    #[cfg(test)]
    pub fn open() -> Folders {
        Folders::default()
    }

    /// Only folders inside `root`, or, with none, no folder at all.
    #[cfg(test)]
    pub fn inside(root: Option<PathBuf>) -> Folders {
        Folders { limited: true, root }
    }
}

// ---------------------------------------------------------------------------
// The source

pub struct MarkdownSource {
    shared: Arc<Shared>,
}

struct Shared {
    cache_dir: PathBuf,
    folders: Folders,
    /// Tells this run's cursors from an earlier run's.
    run: String,
    today: fn() -> Date,
    state: Mutex<State>,
    /// What Settings and the report show, kept apart from `state`, so that
    /// the pages never wait for a long read of the notes to end.
    public: Mutex<Public>,
    /// Options given while `state` may be held by a long read: put in use by
    /// whoever takes `state` next (`Shared::lock`). Settings never waits for a read.
    pending: Mutex<Option<MarkdownOptions>>,
    waker: Mutex<Option<Waker>>,
    /// Ids made for done lines, kept apart by this counter.
    fresh: AtomicU64,
}

/// What `state` held when it was last let go, with options given since
/// (`pending`) in place of its own.
#[derive(Clone, Debug)]
struct Public {
    options: MarkdownOptions,
    /// What in the options cannot be used, then what in the notes cannot be read.
    option_problems: Vec<String>,
    note_problems: Vec<String>,
    report: Value,
}

impl Public {
    fn problems(&self) -> Vec<String> {
        self.option_problems.iter().chain(&self.note_problems).cloned().collect()
    }

    /// With options given and not in use yet.
    fn with_pending(mut self, pending: Option<&MarkdownOptions>) -> Public {
        if let Some(options) = pending {
            self.option_problems = rules_of(options).1;
            self.options = options.clone();
        }
        self
    }
}

/// The state, held; letting it go publishes what Settings shows of it.
struct Held<'a> {
    guard: MutexGuard<'a, State>,
    public: &'a Mutex<Public>,
    pending: &'a Mutex<Option<MarkdownOptions>>,
}

impl std::ops::Deref for Held<'_> {
    type Target = State;
    fn deref(&self) -> &State {
        &self.guard
    }
}

impl std::ops::DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.guard
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // Options given during a long read stay on show until they are in use.
        let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let public = self.guard.public().with_pending(pending.as_ref());
        *self.public.lock().unwrap_or_else(PoisonError::into_inner) = public;
    }
}

struct State {
    options: MarkdownOptions,
    rules: ReadRules,
    option_problems: Vec<String>,
    /// The folder in use, as Tickpane knows it.
    vault: Option<Vault>,
    /// The index file's entries of other folders, read once.
    others: Option<Vec<FolderEntry>>,
    watch: Option<Watch>,
    /// The options changed: the next read is a full one.
    full_needed: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct IndexFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    folders: Vec<FolderEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FolderEntry {
    key: String,
    /// The tag filter the notes were read with; with another one they are read again.
    #[serde(default)]
    tag_filter: String,
    #[serde(default)]
    vault: SavedVault,
}

/// What Settings shows of the Markdown source.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownUi {
    /// The notes folder, when one is connected.
    pub folder: Option<String>,
    /// The folder a test run's notes folder must be inside.
    pub test_root: Option<String>,
    pub options: MarkdownOptions,
    /// What cannot be used or read, as sentences.
    pub problems: Vec<String>,
    /// The folder "On this PC" makes or uses (`…\Documents\Tickpane`, inside
    /// the test folder in a test run), when it can be known (`local_start`).
    pub this_pc_folder: Option<String>,
}

impl MarkdownSource {
    pub fn new(cache_dir: PathBuf, options: MarkdownOptions, folders: Folders) -> MarkdownSource {
        MarkdownSource::with_today(cache_dir, options, folders, clock::today)
    }

    /// With another "today", for tests of repeating tasks.
    pub fn with_today(cache_dir: PathBuf, options: MarkdownOptions, folders: Folders, today: fn() -> Date) -> MarkdownSource {
        let (rules, option_problems) = rules_of(&options);
        let run = Uuid::new_v4().simple().to_string()[..12].to_string();
        let state = State { options, rules, option_problems, vault: None, others: None, watch: None, full_needed: false };
        let public = state.public();
        MarkdownSource {
            shared: Arc::new(Shared {
                cache_dir,
                folders,
                run,
                today,
                state: Mutex::new(state),
                public: Mutex::new(public),
                pending: Mutex::new(None),
                waker: Mutex::new(None),
                fresh: AtomicU64::new(0),
            }),
        }
    }

    /// What wakes the engine when a note changes.
    pub fn set_waker(&self, waker: Waker) {
        *self.shared.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(waker);
    }

    /// The options in use (Settings reads them through `ui`).
    #[cfg(test)]
    pub fn options(&self) -> MarkdownOptions {
        self.shared.public().options
    }

    /// Puts checked options in use. Other ignore patterns or another tag filter
    /// make the next read a full one, which reads every note again.
    ///
    /// It never waits for a read of the notes, which may take seconds (it is
    /// called on the main thread): the options are put in use by the next
    /// read or change (`Shared::lock`), and Settings shows them at once.
    pub fn set_options(&self, options: MarkdownOptions) -> Result<MarkdownOptions, String> {
        let options = checked_options(options)?;
        *self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner) = Some(options.clone());
        let mut public = self.shared.public.lock().unwrap_or_else(PoisonError::into_inner);
        *public = public.clone().with_pending(Some(&options));
        Ok(options)
    }

    /// The test folder a test run's notes folder must be inside, for Settings.
    pub fn test_root(&self) -> Option<String> {
        let folders = &self.shared.folders;
        folders.limited.then(|| folders.root.as_ref().map(|root| root.display().to_string())).flatten()
    }

    /// What Settings says is wrong: options that cannot be used, and notes not
    /// read (Settings reads it through `ui`).
    #[cfg(test)]
    pub fn problems(&self) -> Vec<String> {
        self.shared.public().problems()
    }

    /// What Settings shows, given the folder connected. The "On this PC"
    /// folder is not the source's to know: app.rs adds it.
    pub fn ui(&self, folder: Option<String>) -> MarkdownUi {
        let public = self.shared.public();
        let problems = public.problems();
        MarkdownUi { folder, test_root: self.test_root(), options: public.options, problems, this_pc_folder: None }
    }

    /// Counts for the diagnostics report: never a path, a name or a text.
    pub fn report(&self) -> Value {
        self.shared.public().report
    }

    /// The folder a secret names, if this run may open it. `connecting`: a
    /// folder that is not there or not readable is turned down (rather than
    /// unreachable for now).
    fn folder(&self, secret: &str, connecting: bool) -> Result<PathBuf, ApiError> {
        let unreachable = || if connecting { ApiError::Unauthorized } else { ApiError::Network("the notes folder cannot be reached".to_string()) };
        let path = PathBuf::from(secret.trim());
        if !path.is_absolute() {
            return Err(unreachable());
        }
        if path.parent().is_none() {
            return Err(ApiError::Setup(DRIVE.to_string()));
        }
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {}
            _ => return Err(unreachable()),
        }
        let folders = &self.shared.folders;
        if folders.limited {
            let root = folders.root.as_ref().and_then(|root| fs::canonicalize(root).ok()).ok_or_else(|| ApiError::Setup(NO_FOLDER_FOR_TESTS.to_string()))?;
            let inside = fs::canonicalize(&path).is_ok_and(|real| real.starts_with(&root));
            if !inside {
                return Err(ApiError::Setup(OUTSIDE_TEST_FOLDER.to_string()));
            }
        }
        Ok(path)
    }

    async fn blocking<T: Send + 'static>(&self, work: impl FnOnce(&Shared) -> Result<T, ApiError> + Send + 'static) -> Result<T, ApiError> {
        let shared = self.shared.clone();
        tauri::async_runtime::spawn_blocking(move || work(&shared))
            .await
            .map_err(|_| ApiError::Server("the notes could not be read just now".to_string()))?
    }

    fn waker_for(shared: &Arc<Shared>) -> Waker {
        let weak: Weak<Shared> = Arc::downgrade(shared);
        Arc::new(move || {
            let waker = weak.upgrade().and_then(|shared| shared.waker.lock().unwrap_or_else(PoisonError::into_inner).clone());
            if let Some(waker) = waker {
                waker();
            }
        })
    }
}

impl Shared {
    /// The state, with any options given since it was last held put in use first.
    fn lock(&self) -> Held<'_> {
        let mut held = Held { guard: self.state.lock().unwrap_or_else(PoisonError::into_inner), public: &self.public, pending: &self.pending };
        if let Some(options) = self.pending.lock().unwrap_or_else(PoisonError::into_inner).take() {
            held.put_options(options);
        }
        held
    }

    fn public(&self) -> Public {
        self.public.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn index_path(&self) -> PathBuf {
        self.cache_dir.join(INDEX_FILE)
    }

    fn cursor(&self, root: &Path) -> String {
        format!("{CURSOR}|{}|{}", self.run, folder_key(root))
    }

    fn fresh_id(&self, task_id: &str) -> String {
        let n = self.fresh.fetch_add(1, Ordering::Relaxed);
        index::fresh_id(&format!("{task_id}\n{}\n{}\n{n}", self.run, clock::now_ms()))
    }
}

impl State {
    /// What Settings and the report show.
    fn public(&self) -> Public {
        Public { options: self.options.clone(), option_problems: self.option_problems.clone(), note_problems: self.note_problems(), report: self.report() }
    }

    /// Puts checked options in use (`MarkdownSource::set_options`).
    fn put_options(&mut self, options: MarkdownOptions) {
        let reread = self.options.tag_filter != options.tag_filter;
        let changed = self.options != options;
        let (rules, problems) = rules_of(&options);
        self.options = options;
        self.rules = rules;
        self.option_problems = problems;
        if changed {
            self.full_needed = true;
        }
        if reread {
            if let Some(vault) = &mut self.vault {
                vault.mark_all_stale();
            }
        }
    }

    /// What in the notes cannot be read.
    fn note_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(vault) = &self.vault {
            let stats = &vault.stats;
            let count = |n: usize, one: &str, many: &str| if n == 1 { one.to_string() } else { many.replace("{n}", &n.to_string()) };
            if stats.online_only > 0 {
                problems.push(count(
                    stats.online_only,
                    "1 note is kept only online by OneDrive and is not read. To read it, choose “Always keep on this device” for the notes folder in Explorer.",
                    "{n} notes are kept only online by OneDrive and are not read. To read them, choose “Always keep on this device” for the notes folder in Explorer.",
                ));
            }
            if stats.too_big > 0 {
                problems.push(count(stats.too_big, "1 note is larger than 8 MB and is not read.", "{n} notes are larger than 8 MB and are not read."));
            }
            if stats.not_utf8 > 0 {
                problems.push(count(stats.not_utf8, "1 note is not UTF-8 text and is not read.", "{n} notes are not UTF-8 text and are not read."));
            }
            if stats.unlisted_folders > 0 {
                problems.push(count(stats.unlisted_folders, "1 folder could not be opened and is not read.", "{n} folders could not be opened and are not read."));
            }
        }
        problems
    }

    /// Counts for the diagnostics report: never a path, a name or a text.
    fn report(&self) -> Value {
        let options = &self.options;
        let custom = *options != MarkdownOptions::default();
        match &self.vault {
            None => json!({ "inUse": false, "optionsChanged": custom }),
            Some(vault) => {
                let stats = &vault.stats;
                json!({
                    "inUse": true,
                    "notes": vault.notes.len(),
                    "openTasks": vault.open_count(),
                    "onlineOnly": stats.online_only,
                    "tooBig": stats.too_big,
                    "notUtf8": stats.not_utf8,
                    "locked": stats.locked,
                    "unlistedFolders": stats.unlisted_folders,
                    "lastReadMs": stats.last_ms,
                    "lastReadFull": stats.last_full,
                    "lastReadNotes": stats.read,
                    "watching": self.watch.as_ref().is_some_and(Watch::running),
                    "optionsChanged": custom,
                    "ignorePatterns": options.ignore.len(),
                    "tagFilter": !options.tag_filter.is_empty(),
                })
            }
        }
    }

    /// The index file's entries of other folders, read the first time.
    fn others(&mut self, path: &Path) -> &mut Vec<FolderEntry> {
        self.others.get_or_insert_with(|| {
            let read = fs::read_to_string(path).ok().and_then(|text| serde_json::from_str::<IndexFile>(&text).ok());
            match read {
                Some(file) if file.version == INDEX_VERSION => file.folders,
                _ => Vec::new(),
            }
        })
    }

    /// The tag filter `vault`'s notes were read with (empty for none); for one
    /// not read yet, the one in use (it will be read with that).
    fn tag_read(&self, vault: &Vault) -> String {
        vault.read_tag.clone().unwrap_or_else(|| self.rules.tag_filter.clone().unwrap_or_default())
    }

    /// The vault of `root`: the one in use, or the one the index file kept, or a new one.
    fn vault_for(&mut self, root: &Path, index_path: &Path) -> &mut Vault {
        let same = self.vault.as_ref().is_some_and(|vault| folder_key(&vault.root) == folder_key(root));
        if !same {
            if let Some(old) = self.vault.take() {
                // Kept with the filter its notes were read with, which may not be the one in use by now.
                let entry = FolderEntry { key: folder_key(&old.root), tag_filter: self.tag_read(&old), vault: old.saved() };
                let others = self.others(index_path);
                others.retain(|each| each.key != entry.key);
                others.insert(0, entry);
            }
            let key = folder_key(root);
            let tag = self.rules.tag_filter.clone().unwrap_or_default();
            let others = self.others(index_path);
            let kept = others.iter().position(|entry| entry.key == key).map(|at| others.remove(at));
            let vault = match kept {
                Some(entry) => {
                    let stale = entry.tag_filter != tag;
                    let mut vault = Vault::from_saved(root.to_path_buf(), entry.vault);
                    vault.read_tag = Some(entry.tag_filter);
                    if stale {
                        vault.mark_all_stale();
                    }
                    vault
                }
                None => Vault::new(root.to_path_buf()),
            };
            self.vault = Some(vault);
            self.watch = None;
        }
        self.vault.as_mut().expect("put in place above")
    }

    /// Writes the index file when something changed: the vault in use first, then the others.
    fn save(&mut self, index_path: &Path, now: u64) {
        let unsaved = self.vault.as_ref().is_some_and(|vault| vault.unsaved);
        if !unsaved {
            return;
        }
        let Some(tag) = self.vault.as_ref().map(|vault| self.tag_read(vault)) else { return };
        let Some(vault) = self.vault.as_mut() else { return };
        vault.completed_at.retain(|_, at| now.saturating_sub(*at) < COMPLETED_KEPT_MS);
        vault.completed_for.retain(|line, _| vault.completed_at.contains_key(line));
        vault.lost.retain(|line, _| vault.completed_at.contains_key(line));
        let mut folders = vec![FolderEntry { key: folder_key(&vault.root), tag_filter: tag, vault: vault.saved() }];
        vault.unsaved = false;
        let others = self.others(index_path);
        others.truncate(OTHER_FOLDERS_KEPT);
        folders.extend(others.iter().cloned());
        write_index(index_path, &IndexFile { version: INDEX_VERSION, folders });
    }

    /// Forgets a folder: from memory and from the index file.
    fn forget(&mut self, root: &Path, index_path: &Path) {
        let key = folder_key(root);
        if self.vault.as_ref().is_some_and(|vault| folder_key(&vault.root) == key) {
            self.vault = None;
        }
        self.watch = None;
        let others = self.others(index_path);
        others.retain(|entry| entry.key != key);
        let folders = others.clone();
        let mut kept: Vec<FolderEntry> = Vec::new();
        if let Some(vault) = &self.vault {
            kept.push(FolderEntry { key: folder_key(&vault.root), tag_filter: self.tag_read(vault), vault: vault.saved() });
        }
        kept.extend(folders);
        if kept.is_empty() {
            let _ = fs::remove_file(index_path);
            let _ = fs::remove_file(index_path.with_extension("json.tmp"));
        } else {
            write_index(index_path, &IndexFile { version: INDEX_VERSION, folders: kept });
        }
    }

    /// Keeps a watch on the folder in use, started again when it stopped.
    fn keep_watching(&mut self, root: &Path, wake: impl FnOnce() -> Waker) {
        let fine = self.watch.as_ref().is_some_and(|watch| watch.running() && folder_key(watch.folder()) == folder_key(root));
        if !fine {
            self.watch = match Watch::start(root, wake()) {
                Ok(watch) => Some(watch),
                Err(error) => {
                    diagnostics::warn("markdown", &format!("the notes folder cannot be watched ({:?}); changes show at the next read", error.kind()));
                    None
                }
            };
        }
        if let Some(watch) = &self.watch {
            watch.touch();
        }
    }
}

fn write_index(path: &Path, file: &IndexFile) {
    let written = (|| -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string(file).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, text)?;
        fs::rename(&temporary, path)
    })();
    if let Err(error) = written {
        diagnostics::warn("markdown", &format!("the index of the notes could not be saved ({:?})", error.kind()));
    }
}

fn now_filetime() -> u64 {
    clock::ms_to_filetime(clock::now_ms())
}

fn note_name(relative: &str) -> &str {
    relative.rsplit('/').next().unwrap_or(relative)
}

fn task_id_of(kind: &ChangeKind) -> &str {
    match kind {
        ChangeKind::Close { task_id }
        | ChangeKind::Update { task_id, .. }
        | ChangeKind::Move { task_id, .. }
        | ChangeKind::Uncomplete { task_id }
        | ChangeKind::UncompleteOccurrence { task_id, .. } => task_id,
    }
}

/// What became of one change.
enum Applied {
    /// Written to this note (path key), or nothing to write (`None`).
    Done(Option<String>),
    Refused(String),
}

/// Carries out one change on the notes; an error that may pass stops the batch.
fn apply_one(shared: &Shared, vault: &mut Vault, rules: &ReadRules, change: &Change, looked_again: &mut bool) -> Result<Applied, ApiError> {
    if let ChangeKind::Move { .. } = change.kind {
        return Ok(Applied::Refused("Move the line to another note in Obsidian.".to_string()));
    }
    let id = task_id_of(&change.kind);
    let mut found = vault.locate(id);
    if found.is_none() && !*looked_again {
        // Not known (yet): the notes as they are now.
        *looked_again = true;
        vault.refresh(rules, now_filetime())?;
        found = vault.locate(id);
    }
    let Some((key, index)) = found else {
        return Ok(Applied::Refused(GONE.to_string()));
    };
    let file = &vault.notes[&key];
    let relative = file.relative.clone();
    let (line, text) = (file.note.tasks[index].line, file.note.tasks[index].text.clone());
    let path = files::note_path(&vault.root, &relative);
    // Read and held until written: no other program writes the note meanwhile (`files::read_for_change`).
    let (on_disk, held) = match files::read_for_change(&path) {
        Ok(read) => read,
        Err(failure) => return read_refusal(failure, &relative).map(Applied::Refused),
    };
    let today = (shared.today)();
    let fresh = || shared.fresh_id(id);
    let target = Target { relative: &relative, line, text: &text, id };
    let edited = match write::change(&on_disk, &target, &change.kind, today, rules.tag_filter.as_deref(), &fresh) {
        Outcome::Nothing => return Ok(Applied::Done(None)),
        Outcome::Refused(reason) => return Ok(Applied::Refused(reason)),
        Outcome::Written(edited) => edited,
    };
    if let Err(failure) = files::replace_note(&path, edited.text.as_bytes(), Some(held)) {
        return write_refusal(failure, &relative).map(Applied::Refused);
    }
    if let ChangeKind::UncompleteOccurrence { due, .. } = &change.kind {
        vault.taken_back(&key, index, due.date.get(..10).unwrap_or_default());
    }
    let (size, modified) = files::stat_note(&path).unwrap_or((edited.text.len() as u64, 0));
    vault.index_text(&relative, &edited.text, size, modified, now_filetime(), rules, &edited.pinned, None);
    let now = clock::now_ms();
    for line in &edited.completed {
        if let Some(done) = vault.notes.get(&key).and_then(|file| file.note.tasks.iter().find(|task| task.line == *line)) {
            vault.completed_at.insert(done.id.clone(), now);
            // The done line of a repeating task got an id of its own, so the task's is remembered with it.
            // A line done under its own id may have been another task's before (reopened in Obsidian since).
            if done.id == id {
                vault.completed_for.remove(id);
            } else {
                vault.completed_for.insert(done.id.clone(), id.to_string());
            }
        }
    }
    Ok(Applied::Done(Some(key)))
}

/// Why a change was not made to a note that could not be read for it:
/// `Ok`, a lasting cause, refuses this change alone and the batch goes on;
/// `Err`, one that passes, stops the batch, which is tried again later.
fn read_refusal(failure: ReadFailure, relative: &str) -> Result<String, ApiError> {
    let name = note_name(relative);
    match failure {
        ReadFailure::Locked => Err(ApiError::Server(in_use(relative))),
        ReadFailure::Unreachable => Err(ApiError::Network(format!("“{name}” cannot be reached just now"))),
        ReadFailure::Gone => Ok(format!("“{name}” is not in the notes folder any more.")),
        ReadFailure::NotUtf8 => Ok(format!("“{name}” is not UTF-8 text, so Tickpane does not change it.")),
        ReadFailure::TooBig => Ok(format!("“{name}” is larger than 8 MB, so Tickpane does not change it.")),
        // Not "to read": where only writing is denied, Windows can refuse to open the note even for
        // reading (denying "write" with icacls denies SYNCHRONIZE too, which every open asks for),
        // and it does not say which right is missing.
        ReadFailure::Denied => Ok(format!("Tickpane is not allowed to open “{name}”, so it was not changed.")),
        ReadFailure::Other(kind) => {
            diagnostics::warn("markdown", &format!("a note could not be read for a change ({kind:?})"));
            Ok(format!("“{name}” could not be read ({kind:?}), so it was not changed."))
        }
    }
}

/// The same, for a note that could not be written.
fn write_refusal(failure: WriteFailure, relative: &str) -> Result<String, ApiError> {
    let name = note_name(relative);
    match failure {
        WriteFailure::Locked => Err(ApiError::Server(in_use(relative))),
        WriteFailure::Changed => Err(ApiError::Server(format!("“{name}” was saved by another program just as Tickpane was writing it. Tickpane tries again shortly."))),
        WriteFailure::Exists => Err(ApiError::Server(format!("“{name}” was made by another program just now. Tickpane tries again shortly."))),
        WriteFailure::Unreachable => Err(ApiError::Network(format!("“{name}” cannot be reached just now"))),
        WriteFailure::ReadOnly => Ok(format!("“{name}” is read-only, so Tickpane does not change it.")),
        WriteFailure::Denied => Ok(format!("Tickpane is not allowed to write “{name}”, so it was not changed.")),
        WriteFailure::Gone => Ok(format!("“{name}” is not in the notes folder any more.")),
        WriteFailure::Other(code) => {
            diagnostics::warn("markdown", &format!("a note could not be written ({code})"));
            Ok(format!("“{name}” could not be written, so it was not changed."))
        }
    }
}

/// The note a task is added to: its path inside the folder, its path key,
/// and whether it is the inbox. The error, for a project that is no note.
fn add_target(vault: &Vault, rules: &ReadRules, project: Option<&str>) -> Result<(String, String, bool), ApiError> {
    let inbox = rules.inbox_key();
    match project {
        Some(id) if id != project_id(&inbox) => match vault.note_of_project(id) {
            Some(file) => Ok((file.relative.clone(), path_key(&file.relative), false)),
            None => Err(ApiError::Rejected { status: 400, message: "that note is not in the notes folder any more".to_string() }),
        },
        _ => {
            let relative = vault.notes.get(&inbox).map_or_else(|| rules.inbox.clone(), |file| file.relative.clone());
            Ok((relative, inbox, true))
        }
    }
}

/// The line an add writes.
fn new_line(task: &NewTask, rules: &ReadRules) -> Result<String, ApiError> {
    let due = match &task.due {
        None => None,
        Some(due) => Some(due.date.get(..10).and_then(Date::parse).ok_or_else(|| ApiError::Rejected { status: 400, message: "That date could not be read.".to_string() })?),
    };
    let priority = task.priority.map_or(Priority::Normal, |level| Priority::for_level(level, Priority::Normal));
    let mut labels: Vec<String> = task.labels.clone();
    if let Some(filter) = &rules.tag_filter {
        if !labels.iter().any(|label| label.trim_start_matches('#').eq_ignore_ascii_case(filter)) {
            labels.push(filter.clone());
        }
    }
    Ok(line::new_task_line(&task.text, due, priority, &labels))
}

impl Source for MarkdownSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Markdown
    }

    fn capabilities(&self) -> Capabilities {
        capabilities()
    }

    /// Closing the account: the watch stops, and what the index file kept of the folder goes.
    fn forget_account<'a>(&'a self, secret: Option<&'a str>) -> Fut<'a, Result<Option<String>, String>> {
        Box::pin(async move {
            let shared = self.shared.clone();
            let root = secret.map(|secret| PathBuf::from(secret.trim()));
            let _ = tauri::async_runtime::spawn_blocking(move || {
                let mut state = shared.lock();
                match root {
                    Some(root) => state.forget(&root, &shared.index_path()),
                    None => state.watch = None,
                }
            })
            .await;
            Ok(None)
        })
    }

    /// The folder is checked (there, a folder, readable, allowed in this run)
    /// and read in full, so that its tasks show at once.
    fn check<'a>(&'a self, secret: &'a str) -> Fut<'a, Result<Option<SyncDelta>, ApiError>> {
        Box::pin(async move {
            let root = self.folder(secret, true)?;
            let waker = MarkdownSource::waker_for(&self.shared);
            self.blocking(move |shared| read(shared, &root, None, Some(waker)).map(Some)).await
        })
    }

    fn sync<'a>(&'a self, secret: &'a str, cursor: &'a str) -> Fut<'a, Result<SyncDelta, ApiError>> {
        Box::pin(async move {
            let root = self.folder(secret, false)?;
            let cursor = cursor.to_string();
            let waker = MarkdownSource::waker_for(&self.shared);
            self.blocking(move |shared| read(shared, &root, Some(&cursor), Some(waker))).await
        })
    }

    fn apply<'a>(&'a self, secret: &'a str, cursor: &'a str, changes: &'a [Change]) -> Fut<'a, Result<(SyncDelta, Refusals), ApiError>> {
        Box::pin(async move {
            let root = self.folder(secret, false)?;
            let (cursor, changes) = (cursor.to_string(), changes.to_vec());
            self.blocking(move |shared| {
                let (written, refused) = carry_out(shared, &root, &changes)?;
                let mut state = shared.lock();
                let rules = state.rules.clone();
                let vault = state.vault_for(&root, &shared.index_path());
                let (mut delta, told) = vault.delta(false, &rules, &written);
                vault.commit(told);
                // Nothing was read: the next read goes on from where the last one ended.
                delta.sync_token = cursor;
                delta.writes_only = true;
                Ok((delta, refused))
            })
            .await
        })
    }

    fn send<'a>(&'a self, secret: &'a str, changes: &'a [Change]) -> Fut<'a, Result<Refusals, ApiError>> {
        Box::pin(async move {
            let root = self.folder(secret, false)?;
            let changes = changes.to_vec();
            self.blocking(move |shared| carry_out(shared, &root, &changes).map(|(_, refused)| refused)).await
        })
    }

    /// Adds the line to the project's note, at its end, or to the inbox: under
    /// its heading when it has one (the heading is added when missing), else
    /// at its end. The inbox is made when it is not there.
    fn add<'a>(&'a self, secret: &'a str, task: NewTask, _key: &'a str) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async move {
            let root = self.folder(secret, false)?;
            self.blocking(move |shared| add(shared, &root, &task)).await
        })
    }

    /// An open task with the added text in the target note, not one of `known`.
    fn find_added<'a>(&'a self, secret: &'a str, task: &'a NewTask, _since_ms: u64, known: &'a HashSet<String>) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async move {
            let root = self.folder(secret, false)?;
            let (task, known) = (task.clone(), known.clone());
            self.blocking(move |shared| {
                let mut state = shared.lock();
                let rules = state.rules.clone();
                let vault = state.vault_for(&root, &shared.index_path());
                let Ok((relative, key, _)) = add_target(vault, &rules, task.project_id.as_deref()) else {
                    return Ok(None);
                };
                if !vault.refresh_one(&relative, &rules, now_filetime())? {
                    return Ok(None);
                }
                let wanted = line::parse_task_line(&new_line(&task, &rules)?).map(|parsed| parsed.content).unwrap_or_default();
                let Some(file) = vault.notes.get(&key) else { return Ok(None) };
                let found = file.note.tasks.iter().enumerate().rev().find(|(_, each)| index::is_open(&each.task) && each.task.content == wanted && !known.contains(&each.id));
                Ok(found.map(|(at, _)| file.note.task(at, &project_id(&key))))
            })
            .await
        })
    }

    fn filter<'a>(&'a self, _secret: &'a str, _query: &'a str) -> Fut<'a, Result<Vec<Task>, ApiError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The done lines whose done date is a local day of the window. A line
    /// Tickpane completed was completed when it did; another, when its note
    /// was last written, if that was on that day, else at the start of the
    /// day. It keeps the time it is given (`Vault::completed_at`), however
    /// often its note is written after that: with another time it would be
    /// another completion to the engine and the done history. The done line
    /// of a repeating task goes by the id of the task it was done for
    /// (`Vault::done_for`), which the engine knows it by.
    fn completed_between<'a>(&'a self, secret: &'a str, since_ms: u64, until_ms: u64) -> Fut<'a, Result<Vec<CompletedTask>, ApiError>> {
        Box::pin(async move {
            let root = self.folder(secret, false)?;
            self.blocking(move |shared| {
                let mut state = shared.lock();
                let rules = state.rules.clone();
                let vault = state.vault_for(&root, &shared.index_path());
                if vault.notes.is_empty() {
                    vault.refresh(&rules, now_filetime())?;
                }
                let (first, last) = (clock::local_date(since_ms), clock::local_date(until_ms));
                // Each completion with the id of its line, and whether the line has its time already.
                let mut list: Vec<(CompletedTask, String, bool)> = Vec::new();
                for (key, file) in &vault.notes {
                    let project = project_id(key);
                    let written = clock::filetime_to_ms(file.modified);
                    for (at, each) in file.note.tasks.iter().enumerate() {
                        let Some(done) = each.task.done.map(|field| field.date).filter(|day| *day >= first && *day <= last) else { continue };
                        if each.task.status != line::Status::Done {
                            continue;
                        }
                        let kept = vault.completed_at.get(&each.id).copied().filter(|ms| clock::local_date(*ms) == done);
                        let when = kept
                            .or_else(|| (clock::local_date(written) == done).then_some(written))
                            .unwrap_or_else(|| clock::local_midnight(done));
                        if when < since_ms || when >= until_ms {
                            continue;
                        }
                        let mut task = file.note.task(at, &project);
                        if let Some(id) = vault.done_for(&file.note, at) {
                            task.id = id.to_string();
                        }
                        list.push((CompletedTask { task, completed_at: Some(when) }, each.id.clone(), kept.is_some()));
                    }
                }
                // Occurrences of one task ticked elsewhere on the same day all have the time of
                // their note, or of the day's start, and the engine and the page tell completions
                // apart by the task's id and the time together. So each is a moment later than
                // the one below it, which was done before it: the next occurrence goes above.
                // Those that have their time already come first, and the others take what is free.
                let mut taken: HashSet<(String, u64)> = HashSet::new();
                let mut given = false;
                for had_it in [true, false] {
                    for (each, line, _) in list.iter_mut().rev().filter(|(_, _, kept)| *kept == had_it) {
                        let Some(at) = &mut each.completed_at else { continue };
                        while !taken.insert((each.task.id.clone(), *at)) {
                            *at += 1;
                        }
                        given |= vault.completed_at.insert(line.clone(), *at) != Some(*at);
                        if each.task.id != *line {
                            given |= vault.completed_for.insert(line.clone(), each.task.id.clone()).as_ref() != Some(&each.task.id);
                        }
                    }
                }
                if given {
                    vault.unsaved = true;
                    state.save(&shared.index_path(), clock::now_ms());
                }
                Ok(list.into_iter().map(|(each, _, _)| each).collect())
            })
            .await
        })
    }

    fn description<'a>(&'a self, _secret: &'a str, _task_id: &'a str) -> Fut<'a, Result<Option<String>, ApiError>> {
        Box::pin(async { Ok(None) })
    }

    fn app_scheme(&self) -> Option<&'static str> {
        Some(APP_SCHEME)
    }

    /// The note in Obsidian (`obsidian://open?path=…`, the note's full path).
    fn task_link(&self, task_id: &str, app_installed: bool) -> Result<String, String> {
        let state = self.shared.lock();
        let vault = state.vault.as_ref().ok_or(GONE)?;
        let (key, _) = vault.locate(task_id).ok_or(GONE)?;
        let relative = &vault.notes[&key].relative;
        if !app_installed {
            return Err(format!("Obsidian is not installed. Open “{}” in your notes app.", note_name(relative)));
        }
        let path = files::note_path(&vault.root, relative);
        Ok(format!("{APP_SCHEME}://open?path={}", encode(&path.to_string_lossy())))
    }
}

/// What notes can do: no times, no descriptions, no moves between notes.
pub fn capabilities() -> Capabilities {
    Capabilities {
        projects: true,
        labels: true,
        priorities: true,
        times_of_day: false,
        repeating: true,
        subtasks: true,
        descriptions: Descriptions::Absent,
        natural_language_add: false,
        completed_today: true,
        filters: false,
        edit_descriptions: false,
        choose_project_on_add: false,
        move_tasks: false,
    }
}

/// Every byte but letters, digits and `-._~` as `%XX`, as a URI component.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A read: full when the cursor is not this run's for this folder (or there
/// is none, for a check), or the options changed; else what changed since.
fn read(shared: &Shared, root: &Path, cursor: Option<&str>, waker: Option<Waker>) -> Result<SyncDelta, ApiError> {
    let began = Instant::now();
    let mut state = shared.lock();
    let rules = state.rules.clone();
    let full_needed = state.full_needed;
    let expected = shared.cursor(root);
    let vault = state.vault_for(root, &shared.index_path());
    vault.refresh(&rules, now_filetime())?;
    let full = cursor.is_none_or(|cursor| cursor != expected) || !vault.told_full || full_needed;
    let (mut delta, told) = vault.delta(full, &rules, &[]);
    vault.commit(told);
    vault.stats.last_ms = Some(began.elapsed().as_millis() as u64);
    vault.stats.last_full = full;
    let (notes, read_notes, changed) = (vault.notes.len(), vault.stats.read, delta.tasks.len());
    state.full_needed = false;
    state.save(&shared.index_path(), clock::now_ms());
    if let Some(waker) = waker {
        state.keep_watching(root, || waker);
    }
    drop(state);
    delta.sync_token = expected;
    let ms = began.elapsed().as_millis();
    diagnostics::info("markdown", &format!("{} read in {ms} ms: {notes} notes, {read_notes} read, {changed} task(s) told", if full { "full" } else { "incremental" }));
    Ok(delta)
}

/// Carries out changes in order; one that was carried out before (by its id)
/// is skipped. Returns the notes written and the refusals. An error that
/// may pass stops the rest; what was carried out before it stays, and is
/// remembered.
fn carry_out(shared: &Shared, root: &Path, changes: &[Change]) -> Result<(Vec<String>, Refusals), ApiError> {
    let mut state = shared.lock();
    let rules = state.rules.clone();
    let index_path = shared.index_path();
    let vault = state.vault_for(root, &index_path);
    if vault.notes.is_empty() {
        vault.refresh(&rules, now_filetime())?;
    }
    let mut written: Vec<String> = Vec::new();
    let mut refused = Refusals::new();
    let mut looked_again = false;
    let mut stopped = None;
    for change in changes {
        if vault.was_applied(&change.id) {
            continue;
        }
        match apply_one(shared, vault, &rules, change, &mut looked_again) {
            Ok(Applied::Done(note)) => {
                vault.remember_applied(&change.id);
                if let Some(note) = note {
                    if !written.contains(&note) {
                        written.push(note);
                    }
                }
            }
            Ok(Applied::Refused(reason)) => refused.insert_here(change.id.clone(), reason),
            Err(error) => {
                diagnostics::warn("markdown", &format!("change {} not made: {} error", change.id, kind_word(&error)));
                stopped = Some(error);
                break;
            }
        }
    }
    let written_count = written.len();
    state.save(&index_path, clock::now_ms());
    if let Some(error) = stopped {
        return Err(error);
    }
    if written_count > 0 {
        diagnostics::info("markdown", &format!("{} change(s) carried out in {written_count} note(s), {} refused", changes.len() - refused_count(&refused, changes), refused_count(&refused, changes)));
    }
    Ok((written, refused))
}

/// The kind of an error, in a word, for the log: never its text.
fn kind_word(error: &ApiError) -> &'static str {
    match error {
        ApiError::Unauthorized => "unauthorized",
        ApiError::RateLimited(_) => "rate-limited",
        ApiError::Rejected { .. } => "rejected",
        ApiError::Server(_) => "server",
        ApiError::Network(_) => "network",
        ApiError::Setup(_) => "setup",
    }
}

fn refused_count(refused: &Refusals, changes: &[Change]) -> usize {
    changes.iter().filter(|change| refused.contains_key(&change.id)).count()
}

/// Adds a task (see `Source::add`). `None`: the line was written, but does
/// not read back as a task.
fn add(shared: &Shared, root: &Path, task: &NewTask) -> Result<Option<Task>, ApiError> {
    let mut state = shared.lock();
    let (rules, heading) = (state.rules.clone(), state.options.heading.clone());
    let index_path = shared.index_path();
    let vault = state.vault_for(root, &index_path);
    if vault.notes.is_empty() {
        vault.refresh(&rules, now_filetime())?;
    }
    let (relative, key, inbox) = add_target(vault, &rules, task.project_id.as_deref())?;
    let line = new_line(task, &rules)?;
    let name = note_name(&relative).to_string();
    let path = files::note_path(&vault.root, &relative);
    let rejected = |message: String| ApiError::Rejected { status: 400, message };
    // Read and held until written, as for a change (`files::read_for_change`).
    let (existing, held) = match files::read_for_change(&path) {
        Ok((text, held)) => (Some(text), Some(held)),
        Err(ReadFailure::Gone) if inbox => (None, None),
        Err(ReadFailure::Gone) => return Err(rejected("that note is not in the notes folder any more".to_string())),
        Err(ReadFailure::Locked) => return Err(ApiError::Server(in_use(&relative))),
        Err(ReadFailure::Unreachable) => return Err(ApiError::Network(format!("“{name}” cannot be reached just now"))),
        Err(ReadFailure::NotUtf8) => return Err(rejected(format!("“{name}” is not UTF-8 text, so Tickpane does not add to it"))),
        Err(ReadFailure::TooBig) => return Err(rejected(format!("“{name}” is larger than 8 MB, so Tickpane does not add to it"))),
        Err(ReadFailure::Denied) => return Err(rejected(format!("Tickpane is not allowed to open “{name}”, so nothing was added"))),
        Err(ReadFailure::Other(kind)) => {
            diagnostics::warn("markdown", &format!("a note could not be read for an add ({kind:?})"));
            return Err(rejected(format!("“{name}” could not be read ({kind:?}), so nothing was added")));
        }
    };
    let heading = (inbox && !heading.is_empty()).then_some(heading.as_str());
    let (text, at) = write::add_line(existing.as_deref(), &line, heading);
    // A line that would not read as a task (a note that ends inside an open
    // code block or comment) is not written at all, rather than hidden in the note.
    if !index::scan(&text, rules.tag_filter.as_deref()).tasks.iter().any(|each| each.line == at) {
        return Err(rejected(format!("“{name}” ends inside a code block or a comment, so a line added at its end would not be a task. Nothing was added")));
    }
    let wrote = match &existing {
        Some(_) => files::replace_note(&path, text.as_bytes(), held),
        None => files::create_note(&path, text.as_bytes()),
    };
    match wrote {
        Ok(()) => {}
        Err(WriteFailure::Locked) => return Err(ApiError::Server(in_use(&relative))),
        Err(WriteFailure::Changed) => return Err(ApiError::Server(format!("“{name}” was saved by another program just as Tickpane was adding to it. Tickpane tries again shortly."))),
        // Made by another program just now: tried again, against it.
        Err(WriteFailure::Exists) => return Err(ApiError::Server(format!("“{name}” was made by another program just now. Tickpane tries again shortly."))),
        Err(WriteFailure::Unreachable) => return Err(ApiError::Network(format!("“{name}” cannot be reached just now"))),
        Err(WriteFailure::ReadOnly) => return Err(rejected(format!("“{name}” is read-only, so Tickpane does not add to it"))),
        Err(WriteFailure::Denied) => return Err(rejected(format!("Tickpane is not allowed to write “{name}”, so nothing was added"))),
        Err(WriteFailure::Gone) => return Err(rejected("that note is not in the notes folder any more".to_string())),
        Err(WriteFailure::Other(code)) => {
            diagnostics::warn("markdown", &format!("a note could not be written for an add ({code})"));
            return Err(rejected(format!("“{name}” could not be written, so nothing was added")));
        }
    }
    let (size, modified) = files::stat_note(&path).unwrap_or((text.len() as u64, 0));
    vault.index_text(&relative, &text, size, modified, now_filetime(), &rules, &HashMap::new(), None);
    let added = vault.notes.get(&key).and_then(|file| file.note.tasks.iter().position(|each| each.line == at).map(|index| file.note.task(index, &project_id(&key))));
    state.save(&index_path, clock::now_ms());
    // The line is written either way. One that does not read back as a task
    // (the note ends inside an open code block, say) is no error: an error
    // here would make the queue write the line again, and again.
    match &added {
        Some(_) => diagnostics::info("markdown", "a task was added to a note"),
        None => diagnostics::warn("markdown", "a line was added to a note but does not read back as a task"),
    }
    Ok(added)
}

#[cfg(test)]
mod tests;
