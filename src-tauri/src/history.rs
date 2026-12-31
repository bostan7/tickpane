//! The done history: what was completed each day, kept on this PC only.
//!
//! Done today (sync/done.rs) knows only the last day and a half, as the
//! source lists it. This module keeps what it lists, so that the widget can
//! show the week and a streak of days with something done. The engine hands it
//! each list right after the pages were sent it, in the order they were sent
//! (`SyncEngine::on_done_today`), and it folds each into `done-history.json`
//! in the cache folder, beside the task caches: never in a backup, never sent
//! anywhere, and removed with the application data.
//!
//! The rules of the fold (`fold`):
//! - A list that is not `ready` (the source not asked yet) changes nothing.
//! - Its completions belong to the source it was read for (its `sourceKind`;
//!   a list without one, from an older build, to `SyncEngine::default_kind`).
//! - A completion not kept yet is added; one kept already takes the list's
//!   name for the task, which may have been renamed since.
//! - A task that does not repeat has one completion: a newer one replaces
//!   the one kept for the same task of the same source.
//! - A list that is the source's own (`source: "source"`) holds every
//!   completion there is: one of that source kept for today's local date that
//!   it no longer holds was taken back (restored here or elsewhere) and goes.
//!   A list of only what was completed here (`"widget"`) removes nothing, and
//!   nor does a list of a source no longer shown (one hidden while it was on
//!   its way): only a shown source's list reconciles.
//! - Completions more than 14 local days before today become a count for
//!   their day; counts more than 730 days old go; at most 5,000 completions
//!   are kept, the oldest becoming counts.
//!
//! The file holds task names, as the task caches do. The log gets counts only.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::diagnostics;
use crate::settings;
use crate::source::SourceKind;
use crate::summary::{format_day, local_clock, parse_day};
use crate::sync::{DoneEntry, DoneSource, DoneToday, SyncEngine};

/// Tells the pages the history has changed, with all of it (`DoneHistory`).
const HISTORY_EVENT: &str = "done-history";
const FILE_VERSION: u32 = 1;
/// Completions more than this many local days before today become a count.
const ENTRY_DAYS: i64 = 14;
/// Counts more than this many local days before today go.
const COUNT_DAYS: i64 = 730;
const MAX_ENTRIES: usize = 5_000;
/// How many days before today Done today still lists (it looks 36 hours back):
/// a completion of these days left out by the 5,000 is not counted, since
/// the next list would bring it back.
const LISTED_DAYS: i64 = 1;
/// The longest task name kept, and the longest key, id or project id, in characters.
const MAX_CONTENT: usize = 500;
/// As focus.rs's: Microsoft To Do's ids hold the list's and the task's Graph
/// ids, each up to 512 characters (`microsoft::todo`), and a key adds the time.
const MAX_ID: usize = 2048;

// ---------------------------------------------------------------------------
// What the pages get. Mirrored by `HistoryEntry` and `DoneHistory` in src/lib/backend.ts.

/// One completion as the history keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    /// The source it was completed in.
    pub source: SourceKind,
    /// As `DoneEntry.key`: the task's id and the completion's time.
    pub key: String,
    pub id: String,
    pub content: String,
    #[serde(default)]
    pub project_id: Option<String>,
    /// Unix milliseconds.
    pub completed_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DayCount {
    /// "YYYY-MM-DD", the PC's local date.
    pub day: String,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DoneHistory {
    /// The completions of the last 14 days, newest first.
    pub entries: Vec<HistoryEntry>,
    /// Older days by count only, oldest first.
    pub counts: Vec<DayCount>,
}

/// `done-history.json`: `{"version":1,"entries":[…],"counts":{"YYYY-MM-DD":n}}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct HistoryFile {
    version: u32,
    /// Newest first.
    entries: Vec<HistoryEntry>,
    counts: BTreeMap<String, u32>,
}

impl HistoryFile {
    fn empty() -> HistoryFile {
        HistoryFile { version: FILE_VERSION, entries: Vec::new(), counts: BTreeMap::new() }
    }
}

// ---------------------------------------------------------------------------
// What Done today lists: `DoneToday` in sync/done.rs, as far as it is read
// here. (The tests write their lists as JSON, in the shape the pages are sent.)

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DoneList {
    #[serde(default)]
    items: Vec<DoneItem>,
    source: ListedBy,
    #[serde(default)]
    ready: bool,
    /// The source the list was read for; none from a build before it said so.
    #[serde(default)]
    source_kind: Option<SourceKind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ListedBy {
    /// The source's own list: every completion there is.
    Source,
    /// Only what was completed from this widget.
    Widget,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DoneItem {
    key: String,
    id: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    project_id: Option<String>,
    completed_at: u64,
    #[serde(default)]
    repeats: bool,
}

impl From<&DoneToday> for DoneList {
    fn from(list: &DoneToday) -> DoneList {
        DoneList {
            items: list.items.iter().map(DoneItem::from).collect(),
            source: match list.source {
                DoneSource::Source => ListedBy::Source,
                DoneSource::Widget => ListedBy::Widget,
            },
            ready: list.ready,
            source_kind: Some(list.source_kind),
        }
    }
}

impl From<&DoneEntry> for DoneItem {
    fn from(entry: &DoneEntry) -> DoneItem {
        DoneItem {
            key: entry.key.clone(),
            id: entry.id.clone(),
            content: entry.content.clone(),
            project_id: entry.project_id.clone(),
            completed_at: entry.completed_at,
            repeats: entry.repeats,
        }
    }
}

/// 1 to `MAX_ID` characters, none of them a control character.
fn fits(text: &str) -> bool {
    (1..=MAX_ID).contains(&text.chars().count()) && !text.chars().any(char::is_control)
}

/// One trimmed line of at most `MAX_CONTENT` characters.
fn tidy_content(text: &str) -> String {
    let line: String = text.chars().map(|character| if character.is_control() { ' ' } else { character }).collect();
    line.trim().chars().take(MAX_CONTENT).collect::<String>().trim_end().to_string()
}

impl HistoryEntry {
    fn of(item: &DoneItem, source: SourceKind) -> Option<HistoryEntry> {
        (fits(&item.key) && fits(&item.id) && item.completed_at > 0).then(|| HistoryEntry {
            source,
            key: item.key.clone(),
            id: item.id.clone(),
            content: tidy_content(&item.content),
            project_id: item.project_id.clone().filter(|project| fits(project)),
            completed_at: item.completed_at,
        })
    }

    /// As one from the file is kept: usable ids, a tidy name.
    fn tidied(self) -> Option<HistoryEntry> {
        (fits(&self.key) && fits(&self.id) && self.completed_at > 0).then(|| HistoryEntry {
            content: tidy_content(&self.content),
            project_id: self.project_id.filter(|project| fits(project)),
            ..self
        })
    }
}

// ---------------------------------------------------------------------------
// The fold

/// Folds one Done today list of `source` into the history, `today` being the
/// PC's local date and `day_of` the local date of a moment (both as days from
/// 1970-01-01). `active`: `source` is the one in use, and its own list may
/// take back what it no longer holds. Whether anything changed.
fn fold(file: &mut HistoryFile, list: &DoneList, source: SourceKind, active: bool, today: i64, day_of: &dyn Fn(u64) -> i64) -> bool {
    if !list.ready {
        return false;
    }
    let before = file.clone();
    if list.source == ListedBy::Source && active {
        // Taken back, here or elsewhere: today's completions the source no longer lists.
        // This takes the source's list of today as complete: one cut short by
        // a source's paging would take back what it left out. Todoist's is
        // read up to 5 pages of 200 over the last 36 hours, more than any
        // day's completions. First of all, so that a completion listed with the
        // time noted here until now does not keep out the same one with the
        // source's time, a moment earlier.
        let held: HashSet<&str> = list.items.iter().map(|item| item.key.as_str()).collect();
        file.entries.retain(|kept| kept.source != source || day_of(kept.completed_at) != today || held.contains(kept.key.as_str()));
    }
    let mut items: Vec<&DoneItem> = list.items.iter().collect();
    // Newest first, so that of a task that does not repeat the latest completion wins.
    items.sort_by(|a, b| b.completed_at.cmp(&a.completed_at).then_with(|| a.key.cmp(&b.key)));
    for item in items {
        let Some(entry) = HistoryEntry::of(item, source) else {
            continue;
        };
        // Too old to be kept one by one (a clock set wrong): counting it could count it twice.
        if day_of(entry.completed_at) < today - ENTRY_DAYS {
            continue;
        }
        if let Some(kept) = file.entries.iter_mut().find(|kept| kept.source == source && kept.key == entry.key) {
            // Renamed or moved since: the latest name.
            kept.content = entry.content;
            kept.project_id = entry.project_id;
            continue;
        }
        if !item.repeats {
            let same_task = |kept: &HistoryEntry| kept.source == source && kept.id == entry.id;
            if file.entries.iter().any(|kept| same_task(kept) && kept.completed_at >= entry.completed_at) {
                continue;
            }
            file.entries.retain(|kept| !same_task(kept));
        }
        file.entries.push(entry);
    }
    compact(file, today, day_of);
    *file != before
}

/// Completions more than 14 local days old become counts, the oldest beyond
/// 5,000 too, and counts more than 730 days old go. Leaves the completions newest first.
fn compact(file: &mut HistoryFile, today: i64, day_of: &dyn Fn(u64) -> i64) {
    file.entries.sort_by(|a, b| b.completed_at.cmp(&a.completed_at).then_with(|| a.key.cmp(&b.key)));
    let count = |counts: &mut BTreeMap<String, u32>, day: i64| {
        let total = counts.entry(format_day(day)).or_default();
        *total = total.saturating_add(1);
    };
    let mut kept = Vec::with_capacity(file.entries.len());
    for entry in std::mem::take(&mut file.entries) {
        let day = day_of(entry.completed_at);
        if day < today - ENTRY_DAYS {
            count(&mut file.counts, day);
        } else {
            kept.push(entry);
        }
    }
    if kept.len() > MAX_ENTRIES {
        for entry in kept.split_off(MAX_ENTRIES) {
            let day = day_of(entry.completed_at);
            if day < today - LISTED_DAYS {
                count(&mut file.counts, day);
            }
        }
    }
    file.entries = kept;
    file.counts.retain(|day, total| *total > 0 && parse_day(day).is_some_and(|day| day >= today - COUNT_DAYS));
}

/// What the pages get.
fn view_of(file: &HistoryFile) -> DoneHistory {
    DoneHistory {
        entries: file.entries.clone(),
        // A BTreeMap of "YYYY-MM-DD" keys is in the order of the days.
        counts: file.counts.iter().map(|(day, count)| DayCount { day: day.clone(), count: *count }).collect(),
    }
}

// ---------------------------------------------------------------------------
// The file

/// Read one field at a time: a completion that cannot be read (of a source a
/// later version added, say) is left out, and the rest stays.
#[derive(Deserialize)]
struct RawFile {
    version: u32,
    #[serde(default)]
    entries: Vec<Value>,
    #[serde(default)]
    counts: BTreeMap<String, Value>,
}

/// The history in `done-history.json`. No file is none yet; a file that
/// cannot be read, or of another version, is kept aside under another name
/// (`done-history.unreadable.json`, as the settings file is), and the history
/// starts afresh.
fn load(path: &Path) -> HistoryFile {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return HistoryFile::empty(),
        Err(error) => return set_aside(path, &format!("could not be read ({})", error.kind())),
    };
    let raw = match serde_json::from_str::<RawFile>(text.trim_start_matches('\u{feff}')) {
        Ok(raw) if raw.version == FILE_VERSION => raw,
        Ok(raw) => return set_aside(path, &format!("is of version {}", raw.version)),
        Err(_) => return set_aside(path, "is not valid"),
    };
    let mut entries: Vec<HistoryEntry> = Vec::new();
    for value in raw.entries {
        let Some(entry) = serde_json::from_value::<HistoryEntry>(value).ok().and_then(HistoryEntry::tidied) else {
            continue;
        };
        if !entries.iter().any(|kept| kept.source == entry.source && kept.key == entry.key) {
            entries.push(entry);
        }
    }
    entries.sort_by(|a, b| b.completed_at.cmp(&a.completed_at).then_with(|| a.key.cmp(&b.key)));
    let counts = raw
        .counts
        .into_iter()
        .filter(|(day, _)| parse_day(day).is_some())
        .filter_map(|(day, count)| count.as_u64().filter(|count| *count > 0).map(|count| (day, u32::try_from(count).unwrap_or(u32::MAX))))
        .collect();
    HistoryFile { version: FILE_VERSION, entries, counts }
}

fn set_aside(path: &Path, why: &str) -> HistoryFile {
    match settings::keep_aside(path) {
        Ok(kept) => {
            let name = kept.file_name().unwrap_or_default().to_string_lossy();
            eprintln!("history: {} {why}; kept as {}", path.display(), kept.display());
            diagnostics::warn("history", &format!("done-history.json {why}; kept as {name}, starting a new history"));
        }
        Err(error) => {
            eprintln!("history: {} {why}, and could not be kept aside: {error}", path.display());
            diagnostics::warn("history", &format!("done-history.json {why}, and could not be kept aside ({error}); starting a new history"));
        }
    }
    HistoryFile::empty()
}

/// Written to a file beside it first and then put in its place, so that a
/// crash or a shutdown halfway leaves the history before, not half a file.
fn save(path: &Path, file: &HistoryFile) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string(file).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

// ---------------------------------------------------------------------------
// The history, as the rest of the app sees it

struct Inner {
    file: HistoryFile,
    path: PathBuf,
}

pub struct History {
    inner: Mutex<Inner>,
}

impl History {
    /// Reads `done-history.json` and has the engine hand over what Done
    /// today lists from now on.
    pub fn start(app: &AppHandle, path: PathBuf) -> History {
        let file = load(&path);
        diagnostics::info("history", &format!("{} completions and {} counted days kept", file.entries.len(), file.counts.len()));
        let handle = app.clone();
        app.state::<SyncEngine>().on_done_today(move |list| take_list(&handle, list));
        History { inner: Mutex::new(Inner { file, path }) }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn view(&self) -> DoneHistory {
        view_of(&self.lock().file)
    }

    /// Folds a Done today list of `source` in at `now` (`active`: the source
    /// in use); when that changed anything, the file is written and the pages
    /// told. Under the lock throughout, so that the file and the pages get the
    /// changes in order.
    fn take(&self, app: &AppHandle, list: &DoneList, source: SourceKind, active: bool, now: u64) {
        let clock = local_clock();
        let day_of = |ms: u64| clock.day(ms);
        let today = day_of(now);
        let mut inner = self.lock();
        if !fold(&mut inner.file, list, source, active, today, &day_of) {
            return;
        }
        if let Err(error) = save(&inner.path, &inner.file) {
            eprintln!("history: could not save {}: {error}", inner.path.display());
            diagnostics::warn("history", &format!("done-history.json could not be saved ({})", error.kind()));
        }
        tell(app, view_of(&inner.file));
    }

    /// Forgets the whole history: in memory and on disk. The pages are told.
    pub fn clear(&self, app: &AppHandle) {
        let mut inner = self.lock();
        inner.file = HistoryFile::empty();
        for path in [inner.path.clone(), inner.path.with_extension("json.tmp")] {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    eprintln!("history: could not remove {}: {error}", path.display());
                    diagnostics::warn("history", &format!("the history file could not be removed ({})", error.kind()));
                }
            }
        }
        diagnostics::info("history", "cleared");
        tell(app, view_of(&inner.file));
    }
}

/// A Done today list, as the pages were sent it: folded in for the source it was read for.
fn take_list(app: &AppHandle, list: &DoneToday) {
    if !list.ready {
        return;
    }
    let (Some(history), Some(engine)) = (app.try_state::<History>(), app.try_state::<SyncEngine>()) else {
        return;
    };
    let list = DoneList::from(list);
    let (source, active) = filed_under(list.source_kind, engine.default_kind(), &engine.shown());
    history.take(app, &list, source, active, now_ms());
}

/// The source a list is filed under, and whether that one is shown: the
/// list's own, or, for a list that does not say (an older build's), the
/// default source.
fn filed_under(listed_for: Option<SourceKind>, default: SourceKind, shown: &[SourceKind]) -> (SourceKind, bool) {
    let source = listed_for.unwrap_or(default);
    (source, shown.contains(&source))
}

fn tell(app: &AppHandle, history: DoneHistory) {
    if let Err(error) = app.emit(HISTORY_EVENT, history) {
        eprintln!("could not send {HISTORY_EVENT} to the pages: {error}");
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// The commands

/// The done history: the completions of the last 14 days and the older days' counts.
#[tauri::command]
pub async fn get_done_history(app: AppHandle) -> DoneHistory {
    app.state::<History>().view()
}

/// Forgets the whole history on this PC.
#[tauri::command]
pub async fn clear_done_history(app: AppHandle) {
    app.state::<History>().clear(&app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{clock, testdir::TestDir};
    use crate::source::markdown::{Folders, MarkdownOptions, MarkdownSource};
    use crate::source::Source;
    use serde_json::json;

    const DAY: u64 = 86_400_000;
    const HOUR: u64 = 3_600_000;
    /// 2026-11-15 00:00 UTC, as days and as Unix ms; the tests' days are UTC days.
    fn today() -> i64 {
        parse_day("2026-11-15").unwrap()
    }
    fn midnight() -> u64 {
        today() as u64 * DAY
    }
    fn utc_day(ms: u64) -> i64 {
        (ms / DAY) as i64
    }

    fn item(id: &str, at: u64, repeats: bool) -> Value {
        json!({ "key": format!("{id}@{at}"), "id": id, "content": format!("Task {id}"), "projectId": "home", "completedAt": at, "repeats": repeats, "noRestore": null })
    }

    fn list(items: Vec<Value>, source: &str, ready: bool) -> DoneList {
        serde_json::from_value(json!({ "items": items, "source": source, "problem": null, "staleSince": null, "ready": ready })).unwrap()
    }

    fn fold_in(file: &mut HistoryFile, list: &DoneList, source: SourceKind) -> bool {
        fold(file, list, source, true, today(), &utc_day)
    }

    fn keys(file: &HistoryFile) -> Vec<&str> {
        file.entries.iter().map(|entry| entry.key.as_str()).collect()
    }

    fn entry(source: SourceKind, id: &str, at: u64) -> HistoryEntry {
        HistoryEntry { source, key: format!("{id}@{at}"), id: id.into(), content: format!("Task {id}"), project_id: None, completed_at: at }
    }

    #[test]
    fn a_list_that_is_not_ready_changes_nothing() {
        let mut file = HistoryFile::empty();
        assert!(!fold_in(&mut file, &list(vec![item("a", midnight() + HOUR, false)], "source", false), SourceKind::Todoist));
        assert!(file.entries.is_empty());
    }

    #[test]
    fn new_completions_are_added_newest_first_for_the_source_in_use_and_once_only() {
        let mut file = HistoryFile::empty();
        let done = list(vec![item("a", midnight() + HOUR, false), item("b", midnight() + 2 * HOUR, false)], "source", true);
        assert!(fold_in(&mut file, &done, SourceKind::Notion));
        assert_eq!(keys(&file), [format!("b@{}", midnight() + 2 * HOUR), format!("a@{}", midnight() + HOUR)]);
        assert!(file.entries.iter().all(|entry| entry.source == SourceKind::Notion && entry.project_id.as_deref() == Some("home")));
        // The same list again: nothing changes, and nothing is written.
        assert!(!fold_in(&mut file, &done, SourceKind::Notion));
        // A rename is taken.
        let mut renamed = item("a", midnight() + HOUR, false);
        renamed["content"] = json!("Task a, renamed");
        let again = list(vec![renamed, item("b", midnight() + 2 * HOUR, false)], "source", true);
        assert!(fold_in(&mut file, &again, SourceKind::Notion));
        assert_eq!(file.entries[1].content, "Task a, renamed");
    }

    #[test]
    fn a_newer_completion_of_a_task_that_does_not_repeat_replaces_the_older_one() {
        let mut file = HistoryFile::empty();
        // Completed yesterday, brought back, completed again today.
        file.entries.push(entry(SourceKind::Todoist, "a", midnight() - 3 * HOUR));
        let done = list(vec![item("a", midnight() + HOUR, false)], "source", true);
        assert!(fold_in(&mut file, &done, SourceKind::Todoist));
        assert_eq!(keys(&file), [format!("a@{}", midnight() + HOUR)]);
        // An older completion of it, in a list from before, does not come back.
        let older = list(vec![item("a", midnight() - 3 * HOUR, false)], "widget", true);
        assert!(!fold_in(&mut file, &older, SourceKind::Todoist));
        // Of the same id in another source, nothing is replaced.
        let other = list(vec![item("a", midnight() + 2 * HOUR, false)], "source", true);
        assert!(fold_in(&mut file, &other, SourceKind::Notion));
        assert_eq!(file.entries.len(), 2);
        // A repeating task keeps every completion.
        let mut file = HistoryFile::empty();
        let twice = list(vec![item("r", midnight() + HOUR, true), item("r", midnight() + 5 * HOUR, true)], "source", true);
        assert!(fold_in(&mut file, &twice, SourceKind::Todoist));
        assert_eq!(file.entries.len(), 2);
        // Of a task that does not repeat listed twice, the latest only.
        let mut file = HistoryFile::empty();
        let both = list(vec![item("n", midnight() + HOUR, false), item("n", midnight() + 5 * HOUR, false)], "source", true);
        assert!(fold_in(&mut file, &both, SourceKind::Todoist));
        assert_eq!(keys(&file), [format!("n@{}", midnight() + 5 * HOUR)]);
    }

    #[test]
    fn a_completion_listed_with_the_time_noted_here_stays_when_the_source_s_own_takes_its_place() {
        // Noted here a moment after the source had it, and listed so until the source's list is read.
        let at = midnight() + HOUR;
        for repeats in [false, true] {
            let mut file = HistoryFile::empty();
            for time in [at + 300, at] {
                assert!(fold_in(&mut file, &list(vec![item("a", time, repeats)], "source", true), SourceKind::Todoist));
                assert_eq!(keys(&file), [format!("a@{time}")], "repeats: {repeats}");
            }
        }
    }

    #[test]
    fn today_s_completions_the_source_s_list_no_longer_holds_were_taken_back_and_go() {
        let mut file = HistoryFile::empty();
        let (early, late, yesterday) = (midnight() + HOUR, midnight() + 2 * HOUR, midnight() - HOUR);
        let first = list(vec![item("a", early, false), item("b", late, false), item("y", yesterday, false)], "source", true);
        assert!(fold_in(&mut file, &first, SourceKind::Todoist));
        file.entries.push(entry(SourceKind::Notion, "n", early));
        // "a" was restored: the source's list leaves it out, and yesterday's "y" is gone from it too.
        let after = list(vec![item("b", late, false)], "source", true);
        assert!(fold_in(&mut file, &after, SourceKind::Todoist));
        let mut kept = keys(&file);
        kept.sort();
        // Yesterday's stays (the list may simply not reach it), and so does another source's.
        assert_eq!(kept, [format!("b@{late}"), format!("n@{early}"), format!("y@{yesterday}")]);
        // A list of only what was done here removes nothing.
        let widget = list(vec![], "widget", true);
        assert!(!fold_in(&mut file, &widget, SourceKind::Todoist));
        assert_eq!(file.entries.len(), 3);
    }

    /// A folder of notes, and the done history of what they list as done.
    struct Notes {
        dir: TestDir,
        source: MarkdownSource,
        file: HistoryFile,
    }

    impl Notes {
        fn new(name: &str) -> Notes {
            let dir = TestDir::new(name);
            let source = MarkdownSource::new(dir.path().join("cache"), MarkdownOptions::default(), Folders::open());
            Notes { dir, source, file: HistoryFile::empty() }
        }

        /// The notes as they are saved at `at` (one without a text is deleted): read, and what
        /// they list as done then folded in.
        fn save(&mut self, notes: &[(&str, String)], at: u64) {
            for (note, text) in notes {
                let path = self.dir.write(&format!("vault/{note}"), text);
                if text.is_empty() {
                    fs::remove_file(path).unwrap();
                } else {
                    let time = UNIX_EPOCH + std::time::Duration::from_millis(at);
                    fs::OpenOptions::new().write(true).open(path).unwrap().set_modified(time).unwrap();
                }
            }
            let folder = self.dir.path().join("vault").display().to_string();
            let done = tauri::async_runtime::block_on(async {
                self.source.sync(&folder, "*").await.unwrap();
                self.source.completed_between(&folder, at - 36 * HOUR, at + HOUR).await.unwrap()
            });
            let items = done.iter().map(|each| item(&each.task.id, each.completed_at.unwrap(), each.task.due.is_some())).collect();
            let day_of = |ms: u64| local_clock().day(ms);
            fold(&mut self.file, &list(items, "source", true), SourceKind::Markdown, true, day_of(at), &day_of);
        }

        /// How much counts for each of these days (from today, 0).
        fn counts<const N: usize>(&self, days: [i64; N]) -> [usize; N] {
            let day_of = |ms: u64| local_clock().day(ms);
            days.map(|day| self.file.entries.iter().filter(|entry| day_of(entry.completed_at) == day_of(midnight_of(day))).count())
        }
    }

    /// When a day begins on this PC (from today, 0).
    fn midnight_of(day: i64) -> u64 {
        clock::local_midnight(clock::today().add_days(day))
    }

    #[test]
    fn a_repeating_task_ticked_in_a_note_yesterday_and_again_today_counts_once_for_each_day() {
        let today = clock::today();
        let line = |tick: &str, due: i64, end: &str| format!("- [{tick}] Stretch 🔁 every day 📅 {}{end}\n", today.add_days(due));
        let yesterdays = line("x", -1, &format!(" ✅ {}", today.add_days(-1)));
        let mut notes = Notes::new("history-two-days");
        // Yesterday at three, and this morning.
        notes.save(&[("Log.md", line(" ", 0, "") + &yesterdays)], midnight_of(-1) + 15 * HOUR);
        assert_eq!(notes.counts([-1, 0]), [1, 0]);
        let ticked_again = line(" ", 1, "") + &line("x", 0, &format!(" ✅ {today}")) + &yesterdays;
        notes.save(&[("Log.md", ticked_again)], midnight_of(0) + 8 * HOUR);
        assert_eq!(notes.counts([-1, 0]), [1, 1]);
    }

    #[test]
    fn what_was_ticked_in_a_note_yesterday_counts_once_whatever_is_made_of_the_note_today() {
        let today = clock::today();
        let (yesterday, before) = (today.add_days(-1), today.add_days(-2));
        let next = format!("- [ ] Stretch 🔁 every day 📅 {today}\n");
        let done = format!("- [x] Stretch 🔁 every day 📅 {yesterday} ✅ {yesterday}\n");
        let older = format!("- [x] Stretch 🔁 every day 📅 {before} ✅ {before}\n");
        let called = format!("- [x] Call ✅ {yesterday}\n");
        let open = format!("- [ ] Stretch 🔁 every day 📅 {yesterday}\n{older}- [ ] Call\n");
        let ticked = format!("{next}{done}{older}{called}");
        let log = |text: String| vec![("Log.md", text)];
        let both = |text: &str, archive: &str| vec![("Log.md", text.to_string()), ("Archive.md", archive.to_string())];
        // Each edit as the notes are saved for it, one save after another.
        let edits = [
            ("nothing but another line", vec![log(format!("{ticked}\nSlept well.\n"))]),
            ("the open task renamed", vec![log(format!("- [ ] Stretch well 🔁 every day 📅 {today}\n{done}{older}{called}"))]),
            ("another rule", vec![log(format!("- [ ] Stretch 🔁 every week 📅 {today}\n{done}{older}{called}"))]),
            ("a subtask under it", vec![log(format!("{next}    - [ ] Warm up\n{done}{older}{called}"))]),
            ("a blank line under it", vec![log(format!("{next}\n{done}{older}{called}"))]),
            ("the open task deleted", vec![log(format!("{done}{older}{called}"))]),
            ("the done line put under a heading", vec![log(format!("{next}{older}{called}\n## Done\n{done}"))]),
            ("cut, and then pasted there", vec![log(format!("{next}{older}{called}\n## Done\n")), log(format!("{next}{older}{called}\n## Done\n{done}"))]),
            ("put in another note", vec![both(&format!("{next}{older}{called}"), &done)]),
            ("cut, and then pasted into another note", vec![log(format!("{next}{older}{called}")), both(&format!("{next}{older}{called}"), &done)]),
            ("cut, and then pasted under a bullet there", vec![log(format!("{next}{older}{called}")), both(&format!("{next}{older}{called}"), &format!("- Stretching\n\t{done}"))]),
            ("all that is done put in another note", vec![both(&next, &format!("{done}{older}{called}"))]),
            ("all of it put in another note", vec![vec![("Log.md", String::new()), ("Archive.md", format!("A year ago\n{ticked}"))]]),
            ("there, one after the other", vec![log(String::new()), vec![("Archive.md", format!("A year ago\n{ticked}"))]]),
            ("undone, and done again", vec![log(open.clone()), log(ticked.clone())]),
            ("the note gone, and back", vec![log(String::new()), log(ticked.clone())]),
        ];
        let mut wrong = Vec::new();
        for (what, saves) in &edits {
            for hour in [8, 16] {
                let mut notes = Notes::new("history-edits");
                notes.save(&[("Log.md", open.clone())], midnight_of(-1) + 9 * HOUR);
                notes.save(&[("Log.md", ticked.clone())], midnight_of(-1) + 15 * HOUR);
                assert_eq!(notes.counts([-1, 0]), [2, 0]);
                for save in saves {
                    notes.save(save, midnight_of(0) + hour * HOUR);
                }
                let counts = notes.counts([-1, 0]);
                if counts != [2, 0] {
                    wrong.push(format!("{what}, at {hour}: {counts:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_list_of_a_source_no_longer_in_use_is_filed_under_it_and_takes_nothing_back() {
        let mut file = HistoryFile::empty();
        let (early, late) = (midnight() + HOUR, midnight() + 2 * HOUR);
        // Notion's list, read while Notion was in use.
        assert!(fold_in(&mut file, &list(vec![item("a", early, false), item("b", late, false)], "source", true), SourceKind::Notion));
        // Then the user switched to Todoist, and a Notion list still on its way
        // arrives, without "a": filed under Notion, and "a" is not taken back.
        let late_list: DoneList = serde_json::from_value(json!({
            "items": [item("b", late, false), item("c", late + HOUR, false)], "source": "source", "problem": null, "staleSince": null, "ready": true, "sourceKind": "notion"
        }))
        .unwrap();
        let (source, active) = filed_under(late_list.source_kind, SourceKind::Todoist, &[SourceKind::Todoist]);
        assert_eq!((source, active), (SourceKind::Notion, false));
        assert!(fold(&mut file, &late_list, source, active, today(), &utc_day));
        let mut kept = keys(&file);
        kept.sort();
        assert_eq!(kept, [format!("a@{early}"), format!("b@{late}"), format!("c@{}", late + HOUR)]);
        assert!(file.entries.iter().all(|entry| entry.source == SourceKind::Notion));
        // Nothing of it is filed under the source in use.
        assert!(!file.entries.iter().any(|entry| entry.source == SourceKind::Todoist));
        // Back on Notion, its own list reconciles again.
        assert!(fold(&mut file, &late_list, SourceKind::Notion, true, today(), &utc_day));
        assert!(!keys(&file).contains(&format!("a@{early}").as_str()));
        // A list without a source kind (an older build's) is the source in use's, and reconciles.
        assert_eq!(filed_under(None, SourceKind::GoogleTasks, &[SourceKind::GoogleTasks]), (SourceKind::GoogleTasks, true));
        assert_eq!(filed_under(Some(SourceKind::Markdown), SourceKind::Markdown, &[SourceKind::Markdown]), (SourceKind::Markdown, true));
        let older: DoneList = serde_json::from_value(json!({ "items": [], "source": "source", "ready": true })).unwrap();
        assert_eq!(older.source_kind, None);
        let named: DoneList = serde_json::from_value(json!({ "items": [], "source": "widget", "ready": true, "sourceKind": "googletasks" })).unwrap();
        assert_eq!(named.source_kind, Some(SourceKind::GoogleTasks));
    }

    #[test]
    fn microsoft_to_do_s_completions_are_kept_under_their_own_source_with_their_long_ids() {
        // To Do's ids are "<listId>|<taskId>", each a Graph id of up to 512
        // characters; real ones are about 160 each, so a key passes 300.
        let list_id = format!("AQMkADAwATM0MDAAMS0yMDkyLWVjMzYtMDACLTAwCgAuAAAD{}AAAA==", "x".repeat(110));
        let task_id = format!("{list_id}|AQMkADAwATM0MDAAMS0yMDkyLWVjMzYtMDACLTAwCgBGAAAD{}AAAA==", "y".repeat(110));
        let longest = format!("{}|{}", "l".repeat(512), "t".repeat(512));
        let at = midnight() + HOUR;
        let to_do = |id: &str| json!({ "key": format!("{id}@{at}"), "id": id, "content": "Buy milk", "projectId": list_id, "completedAt": at, "repeats": false, "noRestore": null });
        let done: DoneList = serde_json::from_value(json!({
            "items": [to_do(&task_id), to_do(&longest)], "source": "source", "problem": null, "staleSince": null, "ready": true, "sourceKind": "microsofttodo"
        }))
        .unwrap();
        assert!(task_id.chars().count() > 300);
        let (source, active) = filed_under(done.source_kind, SourceKind::MicrosoftTodo, &[SourceKind::MicrosoftTodo]);
        assert_eq!((source, active), (SourceKind::MicrosoftTodo, true));
        let mut file = HistoryFile::empty();
        assert!(fold(&mut file, &done, source, active, today(), &utc_day));
        assert_eq!(file.entries.len(), 2);
        assert!(file.entries.iter().all(|entry| entry.source == SourceKind::MicrosoftTodo && entry.project_id.as_deref() == Some(list_id.as_str())));
        // Filed apart from another source's task of the same id, and kept while another source is in use.
        let todoist = list(vec![json!({ "key": format!("{task_id}@{at}"), "id": task_id, "content": "Other", "completedAt": at })], "source", true);
        assert!(fold(&mut file, &todoist, SourceKind::Todoist, false, today(), &utc_day));
        assert_eq!(file.entries.iter().filter(|entry| entry.id == task_id).count(), 2);
        assert_eq!(filed_under(done.source_kind, SourceKind::Todoist, &[SourceKind::Todoist]), (SourceKind::MicrosoftTodo, false));
        // Written as "microsofttodo" and read back as it was.
        let folder = std::env::temp_dir().join(format!("tickpane-history-microsoft-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("done-history.json");
        // In the order a read gives them.
        file.entries.sort_by(|a, b| b.completed_at.cmp(&a.completed_at).then_with(|| a.key.cmp(&b.key)));
        save(&path, &file).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains(r#""source":"microsofttodo""#));
        assert_eq!(load(&path), file);
        let _ = fs::remove_dir_all(&folder);
        // The pages get it under its source too.
        let view = serde_json::to_value(view_of(&file)).unwrap();
        assert!(view["entries"].as_array().unwrap().iter().any(|entry| entry["source"] == "microsofttodo"));
    }

    #[test]
    fn the_day_boundary_is_the_pc_s_local_midnight() {
        // At UTC+2: 23:30 UTC on the 14th is 01:30 on the 15th, today.
        let plus_two = |ms: u64| ((ms + 2 * HOUR) / DAY) as i64;
        let fold_local = |file: &mut HistoryFile, list: &DoneList| fold(file, list, SourceKind::Todoist, true, today(), &plus_two);
        let (late_utc, earlier) = (midnight() - 30 * 60_000, midnight() - 3 * HOUR);
        let mut file = HistoryFile::empty();
        assert!(fold_local(&mut file, &list(vec![item("night", late_utc, false), item("evening", earlier, false)], "source", true)));
        // The list no longer holds either: "night" was today's by the PC's clock and was
        // taken back; "evening" (23:00 on the 14th, local) was yesterday's and stays.
        assert!(fold_local(&mut file, &list(vec![], "source", true)));
        assert_eq!(keys(&file), [format!("evening@{earlier}")]);
        // Counting: 14 local days back stays one by one, 15 becomes that local day's count.
        let mut file = HistoryFile::empty();
        let fourteen = midnight() - 15 * DAY + 23 * HOUR; // 23:00 UTC = 01:00 local, 14 days before
        let fifteen = midnight() - 15 * DAY + 21 * HOUR; // 21:00 UTC = 23:00 local, 15 days before
        file.entries.push(entry(SourceKind::Todoist, "kept", fourteen));
        file.entries.push(entry(SourceKind::Todoist, "counted", fifteen));
        compact(&mut file, today(), &plus_two);
        assert_eq!(keys(&file), [format!("kept@{fourteen}")]);
        assert_eq!(file.counts.iter().map(|(day, count)| (day.as_str(), *count)).collect::<Vec<_>>(), [("2026-10-31", 1)]);
        // By UTC days both would have been counted.
        assert_eq!((utc_day(fourteen), utc_day(fifteen)), (today() - 15, today() - 15));
    }

    #[test]
    fn old_completions_become_counts_and_old_counts_go() {
        let mut file = HistoryFile::empty();
        // 14 days before today stays one by one; 15 days before becomes a count.
        file.entries.push(entry(SourceKind::Todoist, "keep", midnight() - 14 * DAY + HOUR));
        file.entries.push(entry(SourceKind::Todoist, "old1", midnight() - 15 * DAY + HOUR));
        file.entries.push(entry(SourceKind::Todoist, "old2", midnight() - 15 * DAY + 2 * HOUR));
        file.entries.push(entry(SourceKind::Notion, "older", midnight() - 40 * DAY));
        file.counts.insert("2024-11-15".into(), 3); // 730 days before: kept
        file.counts.insert("2024-11-14".into(), 9); // 731 days before: gone
        file.counts.insert("not a day".into(), 2);
        assert!(fold_in(&mut file, &list(vec![], "widget", true), SourceKind::Todoist));
        assert_eq!(keys(&file), [format!("keep@{}", midnight() - 14 * DAY + HOUR)]);
        let counts: Vec<(&str, u32)> = file.counts.iter().map(|(day, count)| (day.as_str(), *count)).collect();
        assert_eq!(counts, [("2024-11-15", 3), ("2026-10-06", 1), ("2026-10-31", 2)]);
        // The pages get the counts oldest first.
        let view = view_of(&file);
        assert_eq!(view.counts[0], DayCount { day: "2024-11-15".into(), count: 3 });
        assert_eq!(view.counts.last().unwrap().day, "2026-10-31");
        // A completion older than that coming in (a clock set wrong) is not counted.
        let stray = list(vec![item("stray", midnight() - 20 * DAY, false)], "widget", true);
        assert!(!fold_in(&mut file, &stray, SourceKind::Todoist));
    }

    #[test]
    fn at_most_5000_completions_are_kept_the_oldest_becoming_counts() {
        let mut file = HistoryFile::empty();
        // 5,000 today and yesterday, 10 older ones within the 14 days.
        for index in 0..5_000u64 {
            file.entries.push(entry(SourceKind::Todoist, &format!("t{index}"), midnight() - DAY + index * 30_000));
        }
        for index in 0..10u64 {
            file.entries.push(entry(SourceKind::Todoist, &format!("o{index}"), midnight() - 5 * DAY + index));
        }
        assert!(fold_in(&mut file, &list(vec![], "widget", true), SourceKind::Todoist));
        assert_eq!(file.entries.len(), 5_000);
        assert_eq!(file.counts.get("2026-11-10"), Some(&10));
        assert!(file.entries.iter().all(|entry| entry.id.starts_with('t')));
        // Beyond 5,000 within the days Done today still lists: left out, not counted.
        file.entries.push(entry(SourceKind::Todoist, "extra", midnight() - DAY));
        fold_in(&mut file, &list(vec![], "widget", true), SourceKind::Todoist);
        assert_eq!(file.entries.len(), 5_000);
        assert_eq!(file.counts.len(), 1);
    }

    #[test]
    fn what_the_list_holds_is_checked_and_trimmed() {
        let mut file = HistoryFile::empty();
        let at = midnight() + HOUR;
        let odd = vec![
            json!({ "key": "", "id": "x", "content": "no key", "completedAt": at }),
            json!({ "key": "k@1", "id": "bad\nid", "content": "control", "completedAt": at }),
            json!({ "key": "z@0", "id": "z", "content": "no time", "completedAt": 0 }),
            json!({ "key": "ok@1", "id": "ok", "content": "  Call\nthe bank  ", "projectId": "p\u{7}", "completedAt": at }),
        ];
        assert!(fold_in(&mut file, &list(odd, "widget", true), SourceKind::Markdown));
        assert_eq!(keys(&file), ["ok@1"]);
        assert_eq!(file.entries[0].content, "Call the bank");
        assert_eq!(file.entries[0].project_id, None);
        let long = json!({ "key": "l@1", "id": "l", "content": "n".repeat(900), "completedAt": at });
        fold_in(&mut file, &list(vec![long], "widget", true), SourceKind::Markdown);
        assert_eq!(file.entries.iter().find(|entry| entry.id == "l").unwrap().content.chars().count(), 500);
        // The payload Done today emits reads as a list.
        let emitted = serde_json::json!({ "items": [], "source": "widget", "problem": "Todoist did not give its list.", "staleSince": 5, "ready": true });
        assert!(serde_json::from_value::<DoneList>(emitted).unwrap().ready);
    }

    #[test]
    fn a_list_the_engine_hands_over_says_what_the_pages_are_sent() {
        let entry = DoneEntry {
            key: "r@5".into(),
            id: "r".into(),
            content: "Water the plants".into(),
            project_id: Some("home".into()),
            completed_at: 5,
            repeats: true,
            no_restore: Some("It repeats.".into()),
        };
        for (source, ready, source_kind) in [(DoneSource::Source, true, SourceKind::Notion), (DoneSource::Widget, true, SourceKind::Todoist), (DoneSource::Source, false, SourceKind::Markdown)] {
            let handed = DoneToday { items: vec![entry.clone()], source, problem: None, stale_since: None, ready, source_kind };
            let sent: DoneList = serde_json::from_value(serde_json::to_value(&handed).unwrap()).unwrap();
            assert_eq!(DoneList::from(&handed), sent);
        }
    }

    #[test]
    fn the_history_is_kept_on_disk_and_an_unreadable_file_is_kept_aside() {
        let folder = std::env::temp_dir().join(format!("tickpane-history-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("done-history.json");
        assert_eq!(load(&path), HistoryFile::empty());
        let mut file = HistoryFile::empty();
        file.entries.push(entry(SourceKind::Todoist, "a", 2_000));
        file.entries.push(entry(SourceKind::GoogleTasks, "b", 1_000));
        file.counts.insert("2026-10-01".into(), 4);
        save(&path, &file).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(r#"{"version":1,"entries":[{"source":"todoist","key":"a@2000","id":"a","content":"Task a","projectId":null,"completedAt":2000}"#), "{text}");
        assert!(text.ends_with(r#""counts":{"2026-10-01":4}}"#), "{text}");
        assert_eq!(load(&path), file);
        assert!(!folder.join("done-history.json.tmp").exists());

        // A completion of a source this version does not know, a broken one and an odd count are left out; the rest stays.
        let mixed = json!({
            "version": 1,
            "entries": [{ "source": "somethingnew", "key": "s@1", "id": "s", "content": "x", "completedAt": 1 }, { "key": "broken" }, file.entries[0]],
            "counts": { "2026-10-01": 4, "2026-10-02": "many", "2026-13-01": 2, "2026-10-03": 0 }
        });
        fs::write(&path, mixed.to_string()).unwrap();
        let read = load(&path);
        assert_eq!(read.entries, [file.entries[0].clone()]);
        assert_eq!(read.counts, BTreeMap::from([("2026-10-01".to_string(), 4)]));

        // Not JSON, or another version: kept aside, and a new history starts.
        fs::write(&path, "not json").unwrap();
        assert_eq!(load(&path), HistoryFile::empty());
        assert_eq!(fs::read_to_string(folder.join("done-history.unreadable.json")).unwrap(), "not json");
        fs::write(&path, r#"{"version":2,"entries":[]}"#).unwrap();
        assert_eq!(load(&path), HistoryFile::empty());
        assert!(folder.join("done-history.unreadable-2.json").exists());
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_pages_get_the_completions_newest_first_and_the_shape_they_expect() {
        let mut file = HistoryFile::empty();
        file.entries.push(entry(SourceKind::Todoist, "a", midnight() + HOUR));
        file.counts.insert("2026-10-01".into(), 2);
        let value = serde_json::to_value(view_of(&file)).unwrap();
        assert_eq!(
            value,
            json!({
                "entries": [{ "source": "todoist", "key": format!("a@{}", midnight() + HOUR), "id": "a", "content": "Task a", "projectId": null, "completedAt": midnight() + HOUR }],
                "counts": [{ "day": "2026-10-01", "count": 2 }]
            })
        );
    }
}
