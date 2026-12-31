//! What Tickpane knows of a notes folder: each note's task lines with their
//! ids, read the way the Obsidian Tasks plugin reads them, and what the
//! engine was last told of them, so that a read can say what changed.
//!
//! - A note is read line by line: YAML front matter and fenced code blocks
//!   (at any indentation) hold no tasks; a heading starts a section; list
//!   items nest by their indentation, and a task's parent is the nearest
//!   task it is indented under. A heading, or a line of text at the left
//!   margin, ends the nesting. With a tag filter, a line without that tag is
//!   no task.
//! - Ids are made from the note's path, the task's identity (its 🆔, else its
//!   block id, else its text) and how many tasks of the note had that
//!   identity before it, and carry over when a note is read again: the same
//!   line, else the same identity and place among its namesakes, else the
//!   one task that went from the same line number. A note that moved keeps
//!   its tasks' ids, found by its size and time. Tickpane's own writes set
//!   the ids of the lines they change themselves.
//! - The engine is told everything at a full read, and after that only what
//!   differs from what it was last told, note by note.
//!
//! Ids, paths and texts stay in memory and in the index file of the cache
//! folder; nothing here logs them.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::clock;
use super::files::{self, ReadFailure, Stat, WalkError, MAX_NOTE_BYTES};
use super::glob::Ignore;
use super::line::{self, Fence, Status, TaskLine};
use crate::source::model::{ApiError, Due, Project, Section, SyncDelta, Task};

/// Colours of the notes as projects, by their path, so that one keeps its colour.
const PALETTE: [&str; 12] = ["charcoal", "blue", "green", "orange", "grape", "teal", "red", "yellow", "magenta", "sky_blue", "olive_green", "salmon"];
/// A note last written this close to a read (in file-time units, 100 ns) is
/// read again at the next read too: a second edit of the same size within the
/// file system's time granularity would otherwise go unseen.
const RECHECK_WINDOW: u64 = 2 * 10_000_000;
/// The ids of the changes carried out lately, kept against a change sent twice.
const APPLIED_KEPT: usize = 1000;

// ---------------------------------------------------------------------------
// Lines

/// One line of a note: its text is `text[start..end]`, its line ending
/// `text[end..next]` ("\r\n", "\n" or nothing at the end of the note). A
/// byte-order mark at the start of the note is in no line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineSpan {
    pub start: usize,
    pub end: usize,
    pub next: usize,
}

impl LineSpan {
    pub fn ending<'a>(&self, text: &'a str) -> &'a str {
        &text[self.end..self.next]
    }
}

pub fn line_spans(text: &str) -> Vec<LineSpan> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut start = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut at = start;
    while at < bytes.len() {
        if bytes[at] == b'\n' {
            let end = if at > start && bytes[at - 1] == b'\r' { at - 1 } else { at };
            spans.push(LineSpan { start, end, next: at + 1 });
            start = at + 1;
        }
        at += 1;
    }
    if start < bytes.len() {
        spans.push(LineSpan { start, end: bytes.len(), next: bytes.len() });
    }
    spans
}

// ---------------------------------------------------------------------------
// Reading a note

#[derive(Clone, Debug, PartialEq)]
pub struct ScannedTask {
    /// Its line number, from 0.
    pub line: usize,
    /// The whole line as it is in the note, without its ending.
    pub text: String,
    pub task: TaskLine,
    /// The task it is indented under, by index.
    pub parent: Option<usize>,
    /// The heading it is under, by index.
    pub heading: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedHeading {
    pub line: usize,
    pub level: u8,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    pub tasks: Vec<ScannedTask>,
    pub headings: Vec<ScannedHeading>,
}

/// The task lines and headings of a note. `tag_filter` is a tag without `#`.
pub fn scan(text: &str, tag_filter: Option<&str>) -> Scan {
    let spans = line_spans(text);
    let mut scan = Scan::default();
    let mut blocks = Blocks::new();
    let mut stack: Vec<(usize, Option<usize>)> = Vec::new();
    let mut heading: Option<usize> = None;
    for (number, span) in spans.iter().enumerate().skip(front_matter_lines(text, &spans)) {
        let line = &text[span.start..span.end];
        if !blocks.content(line) {
            continue;
        }
        if let Some((level, title)) = line::heading(line) {
            scan.headings.push(ScannedHeading { line: number, level, text: title });
            heading = Some(scan.headings.len() - 1);
            stack.clear();
            continue;
        }
        if let Some(indent) = line::list_indent(line) {
            while stack.last().is_some_and(|(width, _)| *width >= indent) {
                stack.pop();
            }
            let task = if line.contains('[') { line::parse_task_line(line) } else { None };
            match task.filter(|task| has_tag(task, tag_filter)) {
                Some(task) => {
                    let parent = stack.iter().rev().find_map(|(_, task)| *task);
                    scan.tasks.push(ScannedTask { line: number, text: line.to_string(), task, parent, heading });
                    stack.push((indent, Some(scan.tasks.len() - 1)));
                }
                None => stack.push((indent, None)),
            }
            continue;
        }
        if !line.trim().is_empty() && !line.starts_with([' ', '\t']) {
            stack.clear();
        }
    }
    scan
}

/// Which lines of a note are content, line by line in order: Obsidian shows
/// no task in a fenced code block, an indented code block (4 spaces or a tab
/// after a blank line or a heading, not inside a list) or a `%% … %%` or
/// `<!-- … -->` comment, so neither does Tickpane, and it never writes there.
pub struct Blocks {
    fence: Option<Fence>,
    indented_code: bool,
    /// Inside `%% … %%`, or inside `<!-- … -->`.
    percent: bool,
    html: bool,
    /// The line before was blank or a heading, or there was none: an indented code block may start.
    may_start_code: bool,
    /// Lines of a list go on (an indented line after a blank one is still part of it).
    in_list: bool,
}

impl Blocks {
    pub fn new() -> Blocks {
        Blocks { fence: None, indented_code: false, percent: false, html: false, may_start_code: true, in_list: false }
    }

    /// Whether `line` (without its ending) is content; call once for each line, in order.
    pub fn content(&mut self, line: &str) -> bool {
        let trimmed = line.trim_start();
        let blank = trimmed.is_empty();
        if let Some(open) = &self.fence {
            if line::fence(trimmed).is_some_and(|closing| closing.closes(open)) {
                self.fence = None;
            }
            self.may_start_code = false;
            return false;
        }
        let indented = indent_width(line) >= 4;
        if self.indented_code {
            if blank || indented {
                return false;
            }
            self.indented_code = false;
        }
        if self.percent || self.html {
            // Inside a comment: hidden, though it may end on this line.
            self.comments(line);
            self.may_start_code = blank;
            return false;
        }
        if indented && !blank && self.may_start_code && !self.in_list {
            self.indented_code = true;
            return false;
        }
        if let Some(opening) = line::fence(trimmed) {
            self.fence = Some(opening);
            // A fence at the margin ends the list before it; one indented under an item is part of it.
            if !line.starts_with([' ', '\t']) {
                self.in_list = false;
            }
            return false;
        }
        // Content; a comment may start on it, for the lines after.
        self.comments(line);
        let heading = line::heading(line).is_some();
        if line::list_indent(line).is_some() {
            self.in_list = true;
        } else if heading || (!blank && !line.starts_with([' ', '\t'])) {
            self.in_list = false;
        }
        self.may_start_code = blank || heading;
        true
    }

    /// Follows the comments that open and close on `line`.
    fn comments(&mut self, line: &str) {
        let mut rest = line;
        loop {
            let closing = if self.html {
                "-->"
            } else if self.percent {
                "%%"
            } else {
                match (rest.find("%%"), rest.find("<!--")) {
                    (Some(percent), Some(html)) if html < percent => {
                        self.html = true;
                        rest = &rest[html + 4..];
                    }
                    (Some(percent), _) => {
                        self.percent = true;
                        rest = &rest[percent + 2..];
                    }
                    (None, Some(html)) => {
                        self.html = true;
                        rest = &rest[html + 4..];
                    }
                    (None, None) => return,
                }
                continue;
            };
            let Some(at) = rest.find(closing) else { return };
            self.html = false;
            self.percent = false;
            rest = &rest[at + closing.len()..];
        }
    }
}

impl Default for Blocks {
    fn default() -> Self {
        Blocks::new()
    }
}

/// Columns of leading white space, a tab to the next multiple of 4.
fn indent_width(line: &str) -> usize {
    let mut width = 0;
    for c in line.chars() {
        match c {
            ' ' => width += 1,
            '\t' => width += 4 - width % 4,
            _ => break,
        }
    }
    width
}

/// How many lines YAML front matter takes at the start (`---` to `---` or `...`), if any.
pub fn front_matter_lines(text: &str, spans: &[LineSpan]) -> usize {
    let line = |span: &LineSpan| text[span.start..span.end].trim_end();
    match spans.first() {
        Some(first) if line(first) == "---" => spans.iter().skip(1).position(|span| matches!(line(span), "---" | "...")).map_or(0, |end| end + 2),
        _ => 0,
    }
}

/// With no filter, every task line; with one, a line with that tag (or one under it, `#task/home`).
pub fn has_tag(task: &TaskLine, filter: Option<&str>) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    task.tags.iter().any(|tag| {
        tag.eq_ignore_ascii_case(filter)
            || tag.len() > filter.len() && tag.as_bytes()[filter.len()] == b'/' && tag.get(..filter.len()).is_some_and(|head| head.eq_ignore_ascii_case(filter))
    })
}

// ---------------------------------------------------------------------------
// Ids

/// FNV-1a, 64 bits, over UTF-8.
pub fn fnv(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// What a note's path is known by: inside the notes folder, lower-case, with `/`.
pub fn path_key(relative: &str) -> String {
    relative.replace('\\', "/").trim_matches('/').to_lowercase()
}

pub fn project_id(path_key: &str) -> String {
    format!("mdp-{:016x}", fnv(path_key))
}

fn task_id(path_key: &str, key: &str, occurrence: usize) -> String {
    format!("md-{:016x}", fnv(&format!("{path_key}\n{key}\n{occurrence}")))
}

fn section_id(path_key: &str, heading: &str, occurrence: usize) -> String {
    format!("mds-{:016x}", fnv(&format!("{path_key}\n{heading}\n{occurrence}")))
}

/// An id for a line no earlier read knows (the done line of a repeating task
/// Tickpane completed), from `seed`, which the caller makes unique.
pub fn fresh_id(seed: &str) -> String {
    format!("md-{:016x}", fnv(&format!("fresh\n{seed}")))
}

#[derive(Clone, Debug, PartialEq)]
pub struct NoteTask {
    pub id: String,
    pub line: usize,
    pub text: String,
    pub task: TaskLine,
    pub parent: Option<usize>,
    pub heading: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteHeading {
    pub id: String,
    pub line: usize,
    pub text: String,
}

/// A note's tasks and headings, with their ids.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub tasks: Vec<NoteTask>,
    pub headings: Vec<NoteHeading>,
}

/// Gives the tasks of a note read again their ids. `old` is what the note
/// held before (or, for a note that moved, what it held where it was);
/// `pinned` gives the ids of lines Tickpane has just written, by line number;
/// `taken` says whether an id is that of another note's line, or of one that
/// is gone (`Vault::lost`).
pub fn assign(path_key: &str, scan: Scan, old: Option<&Note>, pinned: &HashMap<usize, String>, taken: &dyn Fn(&str) -> bool) -> Note {
    let keys: Vec<String> = scan.tasks.iter().map(|task| line::identity_key(&task.task)).collect();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let occurrences: Vec<usize> = keys
        .iter()
        .map(|key| {
            let count = seen.entry(key.as_str()).or_insert(0);
            *count += 1;
            *count - 1
        })
        .collect();

    let empty = Note::default();
    let old = old.unwrap_or(&empty);
    let mut ids: Vec<Option<String>> = scan.tasks.iter().map(|task| pinned.get(&task.line).cloned()).collect();
    let mut used: HashSet<String> = ids.iter().flatten().cloned().collect();
    let mut old_used: Vec<bool> = old.tasks.iter().map(|task| used.contains(&task.id)).collect();
    let usable = |id: &str, used: &HashSet<String>| !used.contains(id) && !taken(id);

    // 1. The same line, word for word.
    let mut by_text: HashMap<&str, VecDeque<usize>> = HashMap::new();
    for (index, task) in old.tasks.iter().enumerate() {
        by_text.entry(task.text.as_str()).or_default().push_back(index);
    }
    for (index, task) in scan.tasks.iter().enumerate() {
        if ids[index].is_some() {
            continue;
        }
        let Some(candidates) = by_text.get_mut(task.text.as_str()) else { continue };
        while let Some(found) = candidates.pop_front() {
            if !old_used[found] && usable(&old.tasks[found].id, &used) {
                old_used[found] = true;
                used.insert(old.tasks[found].id.clone());
                ids[index] = Some(old.tasks[found].id.clone());
                break;
            }
        }
    }
    // 2. The same identity, in the same place among its namesakes.
    let old_keys: Vec<String> = old.tasks.iter().map(|task| line::identity_key(&task.task)).collect();
    let mut old_seen: HashMap<&str, usize> = HashMap::new();
    let mut by_key: HashMap<(String, usize), usize> = HashMap::new();
    for (index, key) in old_keys.iter().enumerate() {
        let count = old_seen.entry(key.as_str()).or_insert(0);
        by_key.insert((key.clone(), *count), index);
        *count += 1;
    }
    for index in 0..scan.tasks.len() {
        if ids[index].is_some() {
            continue;
        }
        if let Some(&found) = by_key.get(&(keys[index].clone(), occurrences[index])) {
            if !old_used[found] && usable(&old.tasks[found].id, &used) {
                old_used[found] = true;
                used.insert(old.tasks[found].id.clone());
                ids[index] = Some(old.tasks[found].id.clone());
            }
        }
    }
    // 3. The one task left that stood on the same line.
    let by_line: HashMap<usize, usize> = old.tasks.iter().enumerate().map(|(index, task)| (task.line, index)).collect();
    for (index, task) in scan.tasks.iter().enumerate() {
        if ids[index].is_some() {
            continue;
        }
        if let Some(&found) = by_line.get(&task.line) {
            if !old_used[found] && usable(&old.tasks[found].id, &used) {
                old_used[found] = true;
                used.insert(old.tasks[found].id.clone());
                ids[index] = Some(old.tasks[found].id.clone());
            }
        }
    }
    // 4. Made from the note, the identity and the place.
    for index in 0..scan.tasks.len() {
        if ids[index].is_some() {
            continue;
        }
        let base = task_id(path_key, &keys[index], occurrences[index]);
        let mut id = base.clone();
        let mut salt = 0;
        while !usable(&id, &used) {
            salt += 1;
            id = format!("md-{:016x}", fnv(&format!("{base}#{salt}")));
        }
        used.insert(id.clone());
        ids[index] = Some(id);
    }

    let mut heading_seen: HashMap<String, usize> = HashMap::new();
    let headings = scan
        .headings
        .into_iter()
        .map(|heading| {
            let name = heading.text.to_lowercase();
            let count = heading_seen.entry(name.clone()).or_insert(0);
            let id = section_id(path_key, &name, *count);
            *count += 1;
            NoteHeading { id, line: heading.line, text: heading.text }
        })
        .collect();
    let tasks = scan
        .tasks
        .into_iter()
        .zip(ids)
        .map(|(task, id)| NoteTask { id: id.unwrap_or_default(), line: task.line, text: task.text, task: task.task, parent: task.parent, heading: task.heading })
        .collect();
    Note { tasks, headings }
}

// ---------------------------------------------------------------------------
// Tasks as the engine knows them

/// A task line's date for the widget: due, else scheduled, else, for a
/// repeating task, its start date. A repeat counts from that one, and the
/// engine knows a repeating task by its date (done today, restoring the
/// occurrence that was done); a start date alone is never shown otherwise.
pub fn due_of(task: &TaskLine) -> Option<Due> {
    let repeats = task.recurrence.as_deref().filter(|rule| !rule.is_empty());
    let date = task.due.or(task.scheduled).or(task.start.filter(|_| repeats.is_some()))?.date.format();
    Some(Due {
        string: repeats.map_or_else(|| date.clone(), str::to_string),
        date,
        datetime: None,
        timezone: None,
        lang: None,
        is_recurring: repeats.is_some(),
    })
}

pub fn is_open(task: &TaskLine) -> bool {
    task.status == Status::Open
}

impl Note {
    /// The nearest open task the task is indented under.
    fn open_parent(&self, index: usize) -> Option<&str> {
        let mut parent = self.tasks[index].parent;
        while let Some(at) = parent {
            if is_open(&self.tasks[at].task) {
                return Some(&self.tasks[at].id);
            }
            parent = self.tasks[at].parent;
        }
        None
    }

    /// One task as the engine knows it; a done or cancelled one is `checked`.
    pub fn task(&self, index: usize, project_id: &str) -> Task {
        let note_task = &self.tasks[index];
        let task = &note_task.task;
        Task {
            id: note_task.id.clone(),
            content: task.content.clone(),
            description: String::new(),
            project_id: Some(project_id.to_string()),
            section_id: note_task.heading.map(|heading| self.headings[heading].id.clone()),
            parent_id: self.open_parent(index).map(str::to_string),
            child_order: note_task.line as i64,
            day_order: 0,
            priority: task.priority.level(),
            due: due_of(task),
            labels: task.tags.clone(),
            checked: !is_open(task),
            is_deleted: false,
        }
    }

    pub fn open_tasks(&self, project_id: &str) -> Vec<Task> {
        (0..self.tasks.len()).filter(|index| is_open(&self.tasks[*index].task)).map(|index| self.task(index, project_id)).collect()
    }

    /// The headings with at least one open task under them, as sections.
    pub fn sections(&self, project_id: &str) -> Vec<Section> {
        let used: HashSet<usize> = self.tasks.iter().filter(|task| is_open(&task.task)).filter_map(|task| task.heading).collect();
        let mut used: Vec<usize> = used.into_iter().collect();
        used.sort_unstable();
        used.into_iter()
            .map(|index| {
                let heading = &self.headings[index];
                Section {
                    id: heading.id.clone(),
                    project_id: Some(project_id.to_string()),
                    name: heading.text.clone(),
                    section_order: heading.line as i64,
                    is_archived: false,
                    is_deleted: false,
                }
            })
            .collect()
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        self.tasks.iter().position(|task| task.id == id)
    }

    /// The open task of the repeating series a done line belongs to: the
    /// plugin puts each next occurrence above the one it completes, so the
    /// open one is right above the run of done lines with the same text and rule.
    /// `Vault::done_for` uses it for a line Tickpane does not remember completing.
    pub fn series_head(&self, index: usize) -> Option<usize> {
        let done = &self.tasks[index].task;
        done.recurrence.as_ref()?;
        let same = |other: &TaskLine| series_key(other) == series_key(done);
        let mut at = index;
        while at > 0 {
            let above = at - 1;
            let task = &self.tasks[above].task;
            // Each occurrence is the line right above the one it followed.
            if self.tasks[above].line + 1 != self.tasks[at].line || !same(task) {
                return None;
            }
            if is_open(task) {
                return Some(above);
            }
            at = above;
        }
        None
    }

    /// How many open lines are the task that `done` completed, due when it was.
    fn open_like(&self, done: &TaskLine) -> usize {
        let (series, due) = (series_key(done), due_of(done));
        self.tasks.iter().filter(|each| is_open(&each.task) && series_key(&each.task) == series && due_of(&each.task) == due).count()
    }
}

/// What tells the occurrences of one repeating task apart from other tasks:
/// the text and the rule, case-blind, spaces made one.
pub fn series_key(task: &TaskLine) -> String {
    let words = |text: &str| text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{}\n{}", words(&task.content), words(task.recurrence.as_deref().unwrap_or_default()))
}

/// A task the engine knew that is gone from the notes.
pub fn deleted(id: &str) -> Task {
    Task {
        id: id.to_string(),
        content: String::new(),
        description: String::new(),
        project_id: None,
        section_id: None,
        parent_id: None,
        child_order: 0,
        day_order: 0,
        priority: 1,
        due: None,
        labels: Vec::new(),
        checked: false,
        is_deleted: true,
    }
}

// ---------------------------------------------------------------------------
// The folder

/// What a read goes by, from the source's options.
#[derive(Clone, Debug, Default)]
pub struct ReadRules {
    pub ignore: Ignore,
    /// Without `#`.
    pub tag_filter: Option<String>,
    /// The inbox note's path inside the folder, with `/`.
    pub inbox: String,
}

impl ReadRules {
    pub fn inbox_key(&self) -> String {
        path_key(&self.inbox)
    }
}

/// One note as last read.
#[derive(Clone, Debug)]
pub struct NoteFile {
    /// Its path inside the folder, as on disk, with `/`.
    pub relative: String,
    pub size: u64,
    pub modified: u64,
    /// Read again at the next read (written within `RECHECK_WINDOW` of it).
    pub recheck: bool,
    /// Its tasks may not be what the rules make of it now (another tag filter): read it again.
    pub stale: bool,
    pub note: Note,
}

/// What the last reads found that the user should know, as counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadStats {
    pub notes: usize,
    pub online_only: usize,
    pub too_big: usize,
    pub not_utf8: usize,
    pub locked: usize,
    pub unlisted_folders: usize,
    /// Notes read (not only looked at) by the last read.
    pub read: usize,
    pub last_ms: Option<u64>,
    pub last_full: bool,
}

/// Everything Tickpane knows of one notes folder.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub struct Vault {
    pub root: PathBuf,
    pub notes: BTreeMap<String, NoteFile>,
    /// Task id → the path key of its note.
    ids: HashMap<String, String>,
    /// What the engine was last told: open tasks, projects, sections.
    told: HashMap<String, Task>,
    told_projects: HashMap<String, Project>,
    told_sections: HashMap<String, Section>,
    /// A full read has been told in this run, so incremental reads may follow.
    pub told_full: bool,
    /// Notes listed as projects in this run, which stay listed (path keys).
    listed: HashSet<String>,
    /// Notes whose tasks may differ from what the engine was told (path keys).
    dirty: HashSet<String>,
    /// The ids of changes carried out lately, oldest first.
    pub applied: VecDeque<String>,
    /// When a line was completed, by its id (Unix ms): when Tickpane did it,
    /// or, for one ticked elsewhere, the time it was given when it was first
    /// listed (`completed_between`), since its note says only which day.
    /// Forgotten once the line is not done any more, or its tick was undone.
    pub completed_at: HashMap<String, u64>,
    /// The id of the task such a line was completed for, by the line's id,
    /// when they are not the same: the done line of a repeating task has an
    /// id of its own, and its open line keeps the task's. For one ticked
    /// elsewhere, the task it was first listed under. Kept as long as the
    /// line's `completed_at`.
    pub completed_for: HashMap<String, String>,
    /// What such a line said that is gone from its note (`line::after_marker`),
    /// by the line's id, which no other line gets. The same line turning up
    /// again, there or in another note, was only put somewhere else (cut out,
    /// and pasted after the note was saved without it), and gets its id back.
    /// Kept as long as its `completed_at`, in this run.
    pub lost: BTreeMap<String, String>,
    pub stats: ReadStats,
    /// Something changed since the index file was last written.
    pub unsaved: bool,
    /// The tag filter (without `#`, empty for none) the notes held here were
    /// read with: set by each read (`refresh`), or by the index file's entry.
    /// What is saved with the notes, so that a folder read under other options
    /// is read again when it comes back. `None`: nothing read yet.
    pub read_tag: Option<String>,
}

/// What a delta told, to remember once it has been handed over.
#[derive(Debug, Default)]
pub struct Told {
    full: bool,
    tasks: Vec<(String, Option<Task>)>,
    /// The projects as told now; `None` when nothing changed that could change them.
    projects: Option<HashMap<String, Project>>,
    /// Sections told (`Some`) or told gone (`None`).
    sections: Vec<(String, Option<Section>)>,
    notes: Vec<String>,
}

impl Vault {
    pub fn new(root: PathBuf) -> Vault {
        Vault {
            root,
            notes: BTreeMap::new(),
            ids: HashMap::new(),
            told: HashMap::new(),
            told_projects: HashMap::new(),
            told_sections: HashMap::new(),
            told_full: false,
            listed: HashSet::new(),
            dirty: HashSet::new(),
            applied: VecDeque::new(),
            completed_at: HashMap::new(),
            completed_for: HashMap::new(),
            lost: BTreeMap::new(),
            stats: ReadStats::default(),
            unsaved: false,
            read_tag: None,
        }
    }

    /// Where a task is: its note's path key and its index there.
    pub fn locate(&self, id: &str) -> Option<(String, usize)> {
        let key = self.ids.get(id)?;
        let index = self.notes.get(key)?.note.position(id)?;
        Some((key.clone(), index))
    }

    /// The id of the task that the done line at `index` of `note` was done
    /// for, when that is not the line's own: the one remembered from when
    /// Tickpane completed or first listed it (`completed_for`), whatever
    /// became of the task's open line since, else that of the open line right
    /// above its run (`Note::series_head`).
    ///
    /// What is remembered counts only while the line itself repeats. With its
    /// rule or its dates taken out since, it is a task done for good, and the
    /// engine reopens such a one by the id it is listed under: with another
    /// line's id, that would reopen the other line.
    pub fn done_for<'a>(&'a self, note: &'a Note, index: usize) -> Option<&'a str> {
        let line = &note.tasks[index];
        let repeats = due_of(&line.task).is_some_and(|due| due.is_recurring);
        let remembered = self.completed_for.get(&line.id).filter(|_| repeats);
        remembered.or_else(|| note.series_head(index).map(|head| &note.tasks[head].id)).map(String::as_str)
    }

    pub fn note_of_project(&self, project_id: &str) -> Option<&NoteFile> {
        self.notes.iter().find(|(key, _)| self::project_id(key) == project_id).map(|(_, note)| note)
    }

    pub fn open_count(&self) -> usize {
        self.notes.values().map(|file| file.note.tasks.iter().filter(|task| is_open(&task.task)).count()).sum()
    }

    pub fn was_applied(&self, change_id: &str) -> bool {
        self.applied.iter().any(|id| id == change_id)
    }

    pub fn remember_applied(&mut self, change_id: &str) {
        if !self.was_applied(change_id) {
            self.applied.push_back(change_id.to_string());
            while self.applied.len() > APPLIED_KEPT {
                self.applied.pop_front();
            }
            self.unsaved = true;
        }
    }

    /// Every note must be read again (the rules that make tasks of lines changed).
    pub fn mark_all_stale(&mut self) {
        for file in self.notes.values_mut() {
            file.stale = true;
        }
    }

    fn put(&mut self, key: String, file: NoteFile) {
        if let Some(old) = self.notes.get(&key) {
            for task in &old.note.tasks {
                if self.ids.get(&task.id) == Some(&key) {
                    self.ids.remove(&task.id);
                }
            }
        }
        for task in &file.note.tasks {
            self.ids.insert(task.id.clone(), key.clone());
        }
        self.notes.insert(key.clone(), file);
        self.dirty.insert(key);
        self.unsaved = true;
    }

    fn drop_note(&mut self, key: &str) -> Option<NoteFile> {
        let file = self.notes.remove(key)?;
        for task in &file.note.tasks {
            if self.ids.get(&task.id).map(String::as_str) == Some(key) {
                self.ids.remove(&task.id);
                if self.completed_at.contains_key(&task.id) {
                    self.lose(task);
                }
            }
        }
        self.dirty.insert(key.to_string());
        self.unsaved = true;
        Some(file)
    }

    /// Forgets when the occurrence due on `date` was completed that stands right
    /// below the open line at `index` of the note: Tickpane has taken it back. Its
    /// next tick can write the same line again, and is another completion.
    pub fn taken_back(&mut self, key: &str, index: usize, date: &str) {
        let Some(tasks) = self.notes.get(key).map(|file| &file.note.tasks) else { return };
        let (Some(open), Some(done)) = (tasks.get(index), tasks.get(index + 1)) else { return };
        let due = due_of(&done.task).is_some_and(|due| due.date == date);
        if done.task.status == Status::Done && due && series_key(&done.task) == series_key(&open.task) {
            self.completed_at.remove(&done.id);
            self.completed_for.remove(&done.id);
        }
    }

    /// Keeps a line completed lately that is gone from its note, for `find_lost`.
    fn lose(&mut self, line: &NoteTask) {
        self.lost.insert(line.id.clone(), line::after_marker(&line.text).to_string());
    }

    /// Reads a note's text into the index, giving lines Tickpane wrote the
    /// ids in `pinned`. `old` stands for what the note held, when it held
    /// something somewhere else before (it moved).
    pub fn index_text(&mut self, relative: &str, text: &str, size: u64, modified: u64, now_filetime: u64, rules: &ReadRules, pinned: &HashMap<usize, String>, old: Option<Note>) {
        let scanned = scan(text, rules.tag_filter.as_deref());
        let new = self.index_scan(relative, scanned, size, modified, now_filetime, pinned, old);
        self.find_lost(new);
    }

    /// The same, for a note read already. Returns where the done lines are
    /// that are new to it, for `find_lost` once every note is read.
    fn index_scan(&mut self, relative: &str, scanned: Scan, size: u64, modified: u64, now_filetime: u64, pinned: &HashMap<usize, String>, old: Option<Note>) -> Vec<(String, usize)> {
        let key = path_key(relative);
        let previous = old.or_else(|| self.notes.get(&key).map(|file| file.note.clone())).unwrap_or_default();
        let (ids, lost) = (&self.ids, &self.lost);
        let taken = |id: &str| ids.get(id).is_some_and(|holder| *holder != key) || lost.contains_key(id);
        let note = assign(&key, scanned, Some(&previous), pinned, &taken);
        let before: HashSet<&str> = previous.tasks.iter().map(|task| task.id.as_str()).collect();
        let is_new = |task: &NoteTask| task.task.status == Status::Done && !before.contains(task.id.as_str());
        let new: Vec<(String, usize)> = (0..note.tasks.len()).filter(|&index| is_new(&note.tasks[index])).map(|index| (key.clone(), index)).collect();
        let day = clock::local_date(clock::filetime_to_ms(now_filetime));
        // The id of a line that was gone when Tickpane was started (`lost` is
        // of this run only) can come to a new one in its place. Of a line
        // done today, that says nothing of when the new one was.
        for (_, index) in &new {
            let id = &note.tasks[*index].id;
            if self.completed_at.get(id).is_some_and(|at| clock::local_date(*at) == day) {
                self.completed_at.remove(id);
                self.completed_for.remove(id);
            }
        }
        // A line that is not done (any more) was not completed: should it be
        // ticked later, that is when it was.
        for task in note.tasks.iter().filter(|task| task.task.status != Status::Done) {
            self.completed_at.remove(&task.id);
            self.completed_for.remove(&task.id);
        }
        let recheck = now_filetime.saturating_sub(modified) < RECHECK_WINDOW;
        self.put(key.clone(), NoteFile { relative: relative.to_string(), size, modified, recheck, stale: false, note });
        // Nor was one whose tick was undone in Obsidian: for a repeating task
        // that takes the done line out of the note and opens the occurrence
        // again, and the next tick writes the same line again (today's only:
        // the day is in it). Any other that is gone may have been put
        // somewhere else.
        for line in &previous.tasks {
            let Some(at) = self.completed_at.get(&line.id).copied().filter(|_| !self.ids.contains_key(&line.id)) else { continue };
            let today = clock::local_date(at) == day;
            if today && self.notes[&key].note.open_like(&line.task) > previous.open_like(&line.task) {
                self.completed_at.remove(&line.id);
                self.completed_for.remove(&line.id);
            } else {
                self.lose(line);
            }
        }
        new
    }

    /// Gives those of the lines new to their notes (`new`, as `index_scan`
    /// returns them) that were completed lately and are gone from where they
    /// were (`lost`) their ids back.
    fn find_lost(&mut self, new: Vec<(String, usize)>) {
        for (key, index) in new {
            if self.lost.is_empty() {
                return;
            }
            let Some(line) = self.notes.get_mut(&key).and_then(|file| file.note.tasks.get_mut(index)) else { continue };
            let text = line::after_marker(&line.text);
            let Some(own) = self.lost.iter().find(|(_, lost)| *lost == text).map(|(own, _)| own.clone()) else { continue };
            self.lost.remove(&own);
            self.ids.remove(&std::mem::replace(&mut line.id, own.clone()));
            self.ids.insert(own, key);
        }
    }

    /// Looks at every note of the folder and reads again those that changed
    /// since the last read, or that are new; forgets those that are gone. A
    /// note that cannot be read just now keeps what it held.
    pub fn refresh(&mut self, rules: &ReadRules, now_filetime: u64) -> Result<(), ApiError> {
        let walk = files::walk(&self.root, &rules.ignore).map_err(|error| match error {
            WalkError::Unreachable => ApiError::Network("the notes folder cannot be reached".to_string()),
            WalkError::TooMany => ApiError::Setup(format!(
                "The notes folder holds more than {} notes, so Tickpane does not read it. Choose the folder of one vault.",
                files::MAX_NOTES
            )),
        })?;
        let swept = files::remove_leftovers(&walk.leftovers);
        if swept > 0 {
            crate::diagnostics::info("markdown", &format!("{swept} hidden file(s) left beside notes by an earlier write were removed"));
        }
        let mut stats = ReadStats { unlisted_folders: walk.unlisted_folders, ..ReadStats::default() };
        let present: HashMap<String, &Stat> = walk.notes.iter().map(|stat| (path_key(&stat.relative), stat)).collect();
        // Gone since the last read; a new note of the same size and time may be one of them, moved.
        let mut gone: Vec<String> = self.notes.keys().filter(|key| !present.contains_key(*key)).cloned().collect();
        let mut to_read: Vec<(&Stat, String, bool)> = Vec::new();
        for stat in &walk.notes {
            let key = path_key(&stat.relative);
            let unchanged = self.notes.get(&key).is_some_and(|file| {
                file.size == stat.size && file.modified == stat.modified && !file.recheck && !file.stale && file.relative == stat.relative
            });
            let known = self.notes.contains_key(&key);
            if stat.online_only {
                stats.online_only += 1;
                continue;
            }
            if stat.size > MAX_NOTE_BYTES {
                stats.too_big += 1;
                if known {
                    self.drop_note(&key);
                }
                continue;
            }
            if unchanged {
                continue;
            }
            to_read.push((stat, key, known));
        }
        // Read and scanned side by side (opening a file is the slow part), then indexed in order.
        let tag_filter = rules.tag_filter.as_deref();
        let root = &self.root;
        let threads = std::thread::available_parallelism().map_or(4, |count| count.get()).clamp(1, 8);
        let chunk = to_read.len().div_ceil(threads).max(1);
        let read: Vec<Result<Scan, ReadFailure>> = std::thread::scope(|scope| {
            let workers: Vec<_> = to_read
                .chunks(chunk)
                .map(|part| {
                    scope.spawn(move || {
                        part.iter().map(|(stat, _, _)| files::read_note(&files::note_path(root, &stat.relative)).map(|text| scan(&text, tag_filter))).collect::<Vec<_>>()
                    })
                })
                .collect();
            // A worker that failed leaves its notes as they were, to be read next time.
            workers
                .into_iter()
                .zip(to_read.chunks(chunk))
                .flat_map(|(worker, part)| worker.join().unwrap_or_else(|_| vec![Err(ReadFailure::Locked); part.len()]))
                .collect()
        });
        let mut new = Vec::new();
        for ((stat, key, known), outcome) in to_read.into_iter().zip(read) {
            let moved_from = if known { None } else { moved(&gone, &self.notes, stat) };
            match outcome {
                Ok(scanned) => {
                    stats.read += 1;
                    let old = moved_from.and_then(|from| {
                        gone.retain(|each| *each != from);
                        let note = self.drop_note(&from)?.note;
                        // Its lines are not gone: they are here, in the same order.
                        for task in &note.tasks {
                            self.lost.remove(&task.id);
                        }
                        Some(note)
                    });
                    new.extend(self.index_scan(&stat.relative, scanned, stat.size, stat.modified, now_filetime, &HashMap::new(), old));
                }
                Err(ReadFailure::Locked) => stats.locked += 1,
                Err(ReadFailure::Gone) => {
                    if known {
                        self.drop_note(&key);
                    }
                }
                Err(ReadFailure::TooBig) => {
                    stats.too_big += 1;
                    if known {
                        self.drop_note(&key);
                    }
                }
                Err(ReadFailure::NotUtf8) => {
                    stats.not_utf8 += 1;
                    if known {
                        self.drop_note(&key);
                    }
                }
                // It keeps what it held, and is read again next time.
                Err(ReadFailure::Denied | ReadFailure::Unreachable | ReadFailure::Other(_)) => stats.locked += 1,
            }
        }
        for key in gone {
            self.drop_note(&key);
        }
        self.find_lost(new);
        // A note kept only online keeps what it held when it was last read here.
        stats.notes = self.notes.len();
        let skipped = (stats.too_big, stats.not_utf8, stats.online_only);
        if skipped != (self.stats.too_big, self.stats.not_utf8, self.stats.online_only) && skipped != (0, 0, 0) {
            crate::diagnostics::warn(
                "markdown",
                &format!("notes not read: {} larger than 8 MB, {} not UTF-8, {} kept only online", skipped.0, skipped.1, skipped.2),
            );
        }
        self.stats = ReadStats { last_ms: self.stats.last_ms, last_full: self.stats.last_full, ..stats };
        // Every note read again that had to be (marked stale when the filter changed): all are as the filter is now.
        self.read_tag = Some(rules.tag_filter.clone().unwrap_or_default());
        Ok(())
    }

    /// Reads one note again now, if it changed (or is new); returns whether it is there.
    pub fn refresh_one(&mut self, relative: &str, rules: &ReadRules, now_filetime: u64) -> Result<bool, ApiError> {
        let key = path_key(relative);
        let path = files::note_path(&self.root, relative);
        let Ok((size, modified)) = files::stat_note(&path) else {
            if self.notes.contains_key(&key) {
                self.drop_note(&key);
            }
            return Ok(false);
        };
        let unchanged = self.notes.get(&key).is_some_and(|file| file.size == size && file.modified == modified && !file.recheck && !file.stale);
        if unchanged {
            return Ok(true);
        }
        match files::read_note(&path) {
            Ok(text) => {
                let on_disk = self.notes.get(&key).map_or_else(|| relative.to_string(), |file| file.relative.clone());
                self.index_text(&on_disk, &text, size, modified, now_filetime, rules, &HashMap::new(), None);
                Ok(true)
            }
            Err(ReadFailure::Locked) => Err(ApiError::Server(in_use(relative))),
            Err(ReadFailure::Gone) => Ok(false),
            Err(_) => Ok(self.notes.contains_key(&key)),
        }
    }

    // -- What the engine is told

    /// The notes listed as projects: those with an open task, the inbox
    /// (whether or not it is there yet) and those listed before in this run.
    pub fn projects(&self, rules: &ReadRules) -> Vec<Project> {
        let inbox = rules.inbox_key();
        let mut listed: Vec<(String, String)> = Vec::new();
        for (key, file) in &self.notes {
            let open = file.note.tasks.iter().any(|task| is_open(&task.task));
            if open || self.listed.contains(key) || *key == inbox {
                listed.push((key.clone(), file.relative.clone()));
            }
        }
        if !self.notes.contains_key(&inbox) {
            listed.push((inbox.clone(), rules.inbox.clone()));
        }
        listed.sort_by(|(a, _), (b, _)| (*a != inbox).cmp(&(*b != inbox)).then_with(|| a.cmp(b)));
        let stem = |relative: &str| {
            let name = relative.rsplit('/').next().unwrap_or(relative);
            name.get(..name.len().saturating_sub(3)).unwrap_or(name).to_string()
        };
        let mut counts: HashMap<String, usize> = HashMap::new();
        for (_, relative) in &listed {
            *counts.entry(stem(relative).to_lowercase()).or_insert(0) += 1;
        }
        listed
            .iter()
            .enumerate()
            .map(|(order, (key, relative))| {
                let name = stem(relative);
                let folder = relative.rsplit_once('/').map(|(folder, _)| folder);
                let shared = counts.get(&name.to_lowercase()).copied().unwrap_or(0) > 1;
                let name = match folder {
                    Some(folder) if shared => format!("{name} ({folder})"),
                    _ => name,
                };
                Project {
                    id: project_id(key),
                    name,
                    color: PALETTE[(fnv(key) % PALETTE.len() as u64) as usize].to_string(),
                    parent_id: None,
                    child_order: order as i64,
                    inbox_project: *key == inbox,
                    is_archived: false,
                    is_deleted: false,
                }
            })
            .collect()
    }

    fn sections(&self) -> HashMap<String, Section> {
        let mut sections = HashMap::new();
        for (key, file) in &self.notes {
            for section in file.note.sections(&project_id(key)) {
                sections.insert(section.id.clone(), section);
            }
        }
        sections
    }

    /// The task as it is now in the notes, if it is open; else, when a done
    /// or cancelled line has its id, that line as a `checked` task.
    fn current(&self, id: &str) -> Result<Task, Option<Task>> {
        let Some((key, index)) = self.locate(id) else {
            return Err(None);
        };
        let task = self.notes[&key].note.task(index, &project_id(&key));
        if task.checked {
            Err(Some(task))
        } else {
            Ok(task)
        }
    }

    /// What to tell the engine: everything (`full`), else what differs from
    /// what it was last told in the notes that changed since. The answer to
    /// changes (`writes_only`) tells the written notes' tasks whole.
    pub fn delta(&self, full: bool, rules: &ReadRules, written: &[String]) -> (SyncDelta, Told) {
        let mut told = Told { full, ..Told::default() };
        let mut tasks: Vec<Task> = Vec::new();
        if full {
            let projects = self.projects(rules);
            let sections = self.sections();
            for (key, file) in &self.notes {
                for task in file.note.open_tasks(&project_id(key)) {
                    told.tasks.push((task.id.clone(), Some(task.clone())));
                    tasks.push(task);
                }
            }
            told.notes = self.dirty.iter().cloned().collect();
            told.projects = Some(projects.iter().map(|project| (project.id.clone(), project.clone())).collect());
            told.sections = sections.iter().map(|(id, section)| (id.clone(), Some(section.clone()))).collect();
            let delta = SyncDelta {
                full_sync: true,
                tasks,
                projects,
                sections: sections.into_values().collect(),
                ..SyncDelta::default()
            };
            return (delta, told);
        }

        let changed: HashSet<&str> = self.dirty.iter().map(String::as_str).chain(written.iter().map(String::as_str)).collect();
        if changed.is_empty() {
            // No note changed since the engine was told: nothing to tell.
            return (SyncDelta::default(), told);
        }
        let changed_projects: HashSet<String> = changed.iter().map(|key| project_id(key)).collect();
        let mut candidates: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for task in self.told.values().filter(|task| task.project_id.as_ref().is_some_and(|project| changed_projects.contains(project))) {
            if seen.insert(task.id.clone()) {
                candidates.push(task.id.clone());
            }
        }
        for key in &changed {
            if let Some(file) = self.notes.get(*key) {
                for task in &file.note.tasks {
                    if seen.insert(task.id.clone()) {
                        candidates.push(task.id.clone());
                    }
                }
            }
        }
        let whole: HashSet<String> = written.iter().map(|key| project_id(key)).collect();
        for id in candidates {
            let before = self.told.get(&id);
            match self.current(&id) {
                Ok(task) => {
                    let again = task.project_id.as_ref().is_some_and(|project| whole.contains(project));
                    if before != Some(&task) || again {
                        told.tasks.push((id, Some(task.clone())));
                        tasks.push(task);
                    }
                }
                Err(done) => {
                    if before.is_some() {
                        told.tasks.push((id.clone(), None));
                        tasks.push(done.unwrap_or_else(|| deleted(&id)));
                    }
                }
            }
        }
        let mut project_changes: Vec<Project> = Vec::new();
        let current: HashMap<String, Project> = self.projects(rules).into_iter().map(|project| (project.id.clone(), project)).collect();
        for (id, project) in &current {
            if self.told_projects.get(id) != Some(project) {
                project_changes.push(project.clone());
            }
        }
        for (id, project) in &self.told_projects {
            if !current.contains_key(id) {
                project_changes.push(Project { is_deleted: true, ..project.clone() });
            }
        }
        // The sections of the notes that changed, against what was told of them.
        let mut sections: HashMap<String, Section> = HashMap::new();
        for key in &changed {
            if let Some(file) = self.notes.get(*key) {
                for section in file.note.sections(&project_id(key)) {
                    sections.insert(section.id.clone(), section);
                }
            }
        }
        let mut section_changes: Vec<Section> = Vec::new();
        for (id, section) in &sections {
            if self.told_sections.get(id) != Some(section) {
                section_changes.push(section.clone());
                told.sections.push((id.clone(), Some(section.clone())));
            }
        }
        for (id, section) in &self.told_sections {
            let of_changed = section.project_id.as_ref().is_some_and(|project| changed_projects.contains(project));
            if of_changed && !sections.contains_key(id) {
                section_changes.push(Section { is_deleted: true, ..section.clone() });
                told.sections.push((id.clone(), None));
            }
        }
        project_changes.sort_by_key(|project| project.child_order);
        section_changes.sort_by(|a, b| a.id.cmp(&b.id));
        told.projects = Some(current);
        told.notes = changed.iter().map(|key| key.to_string()).collect();
        let delta = SyncDelta { full_sync: false, tasks, projects: project_changes, sections: section_changes, ..SyncDelta::default() };
        (delta, told)
    }

    /// The engine has what `delta` made.
    pub fn commit(&mut self, told: Told) {
        if told.full {
            self.told.clear();
            self.told_full = true;
        }
        for (id, task) in told.tasks {
            match task {
                Some(task) => self.told.insert(id, task),
                None => self.told.remove(&id),
            };
        }
        if let Some(projects) = told.projects {
            let by_project: HashMap<String, &String> = self.notes.keys().map(|key| (project_id(key), key)).collect();
            let listed: Vec<String> = projects.keys().filter_map(|id| by_project.get(id).map(|key| (*key).clone())).collect();
            self.listed.extend(listed);
            // A note that is gone is listed no more.
            self.listed.retain(|key| self.notes.contains_key(key));
            self.told_projects = projects;
        }
        if told.full {
            self.told_sections.clear();
        }
        for (id, section) in told.sections {
            match section {
                Some(section) => self.told_sections.insert(id, section),
                None => self.told_sections.remove(&id),
            };
        }
        for key in told.notes {
            self.dirty.remove(&key);
        }
    }

    // -- The index file

    pub fn saved(&self) -> SavedVault {
        SavedVault {
            notes: self
                .notes
                .values()
                .map(|file| SavedNote {
                    path: file.relative.clone(),
                    size: file.size,
                    modified: file.modified,
                    recheck: file.recheck,
                    tasks: file
                        .note
                        .tasks
                        .iter()
                        .map(|task| SavedTask { id: task.id.clone(), line: task.line, text: task.text.clone(), parent: task.parent, heading: task.heading })
                        .collect(),
                    headings: file.note.headings.iter().map(|heading| SavedHeading { id: heading.id.clone(), line: heading.line, text: heading.text.clone() }).collect(),
                })
                .collect(),
            applied: self.applied.iter().cloned().collect(),
            completed_at: self.completed_at.iter().map(|(id, at)| (id.clone(), *at)).collect(),
            completed_for: self.completed_for.iter().map(|(line, task)| (line.clone(), task.clone())).collect(),
        }
    }

    /// A vault as the index file kept it. A note whose lines no longer read
    /// as they did is read again at the next read.
    pub fn from_saved(root: PathBuf, saved: SavedVault) -> Vault {
        let mut vault = Vault::new(root);
        for saved_note in saved.notes {
            let key = path_key(&saved_note.path);
            let mut stale = false;
            let mut tasks = Vec::new();
            for task in saved_note.tasks {
                match line::parse_task_line(&task.text) {
                    Some(parsed) => tasks.push(NoteTask { id: task.id, line: task.line, text: task.text, task: parsed, parent: task.parent, heading: task.heading }),
                    None => stale = true,
                }
            }
            let headings: Vec<NoteHeading> = saved_note.headings.into_iter().map(|heading| NoteHeading { id: heading.id, line: heading.line, text: heading.text }).collect();
            let fits = tasks.iter().all(|task| task.parent.is_none_or(|parent| parent < tasks.len()) && task.heading.is_none_or(|heading| heading < headings.len()));
            if !fits {
                stale = true;
                for task in &mut tasks {
                    task.parent = None;
                    task.heading = None;
                }
            }
            let file = NoteFile { relative: saved_note.path, size: saved_note.size, modified: saved_note.modified, recheck: saved_note.recheck, stale, note: Note { tasks, headings } };
            for task in &file.note.tasks {
                vault.ids.insert(task.id.clone(), key.clone());
            }
            vault.notes.insert(key, file);
        }
        vault.applied = saved.applied.into_iter().collect();
        vault.completed_at = saved.completed_at.into_iter().collect();
        vault.completed_for = saved.completed_for.into_iter().collect();
        vault.unsaved = false;
        vault
    }
}

/// The note of `gone` that a new note is, moved: the same size and time (a
/// move keeps the time), the one with the same name first.
fn moved(gone: &[String], notes: &BTreeMap<String, NoteFile>, stat: &Stat) -> Option<String> {
    let name = |relative: &str| relative.rsplit('/').next().unwrap_or(relative).to_lowercase();
    let mut candidates: Vec<&String> = gone.iter().filter(|key| notes.get(*key).is_some_and(|file| file.size == stat.size && file.modified == stat.modified)).collect();
    candidates.sort_by_key(|key| name(key) != name(&stat.relative));
    candidates.first().map(|key| (*key).clone())
}

/// "“Daily.md” is in use by another program …", for a note that is held.
pub fn in_use(relative: &str) -> String {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    format!("“{name}” is in use by another program (Obsidian or OneDrive may be saving it). Tickpane tries again shortly.")
}

// ---------------------------------------------------------------------------
// The index file's shape

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedVault {
    #[serde(default)]
    pub notes: Vec<SavedNote>,
    #[serde(default)]
    pub applied: Vec<String>,
    #[serde(default)]
    pub completed_at: BTreeMap<String, u64>,
    /// New in 1.0.1. 1.0.0 passes over it, and a file of 1.0.0 has none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub completed_for: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedNote {
    pub path: String,
    pub size: u64,
    pub modified: u64,
    #[serde(default)]
    pub recheck: bool,
    #[serde(default)]
    pub tasks: Vec<SavedTask>,
    #[serde(default)]
    pub headings: Vec<SavedHeading>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedTask {
    pub id: String,
    pub line: usize,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedHeading {
    pub id: String,
    pub line: usize,
    pub text: String,
}

/// The folder a vault's entry in the index file is for: its path, lower-case, with `/`.
pub fn folder_key(root: &Path) -> String {
    format!("{:016x}", fnv(&root.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_lines_in_comments_and_indented_code_blocks_are_not_tasks_but_list_lines_after_a_blank_one_are() {
        let text = [
            "- [ ] one",
            "%%",
            "- [ ] in a percent comment",
            "%%",
            "<!--",
            "- [ ] in an html comment",
            "-->",
            "- [ ] two %% inline %%",
            "",
            "Text",
            "",
            "    - [ ] in an indented code block",
            "\t- [ ] still in it",
            "- [ ] three",
            "",
            "    - [ ] child of three",
            "<!-- - [ ] commented out -->",
            "- [ ] four <!-- opens",
            "- [ ] hidden by it",
            "-->",
            "# Heading",
            "    - [ ] code right after a heading",
            "",
        ]
        .join("\n");
        let scanned = scan(&text, None);
        let names: Vec<&str> = scanned.tasks.iter().map(|each| each.task.content.as_str()).collect();
        assert_eq!(names, ["one", "two %% inline %%", "three", "child of three", "four <!-- opens"]);
        assert_eq!(scanned.tasks[3].parent, Some(2));
        // A heading inside a comment is none.
        let commented = scan_headings("%%\n# Not a heading\n%%\n# A heading\n");
        assert_eq!(commented, ["A heading"]);
        // A fence at the margin ends the list before it: an indented line after it is code again.
        let after_fence = "- [ ] A\n\n~~~text\ncode\n~~~\n\n    - [ ] B\n";
        let names: Vec<String> = scan(after_fence, None).tasks.into_iter().map(|each| each.task.content).collect();
        assert_eq!(names, ["A"]);
        // A fence indented under an item is part of the list.
        let inside = "- [ ] A\n\n    ```\n    code\n    ```\n\n    - [ ] B\n";
        let names: Vec<String> = scan(inside, None).tasks.into_iter().map(|each| each.task.content).collect();
        assert_eq!(names, ["A", "B"]);
    }

    fn scan_headings(text: &str) -> Vec<String> {
        scan(text, None).headings.into_iter().map(|heading| heading.text).collect()
    }

    #[test]
    fn lines_keep_their_own_endings_and_the_byte_order_mark_is_in_none() {
        let text = "\u{feff}a\r\nb\nc\r\r\n\nlast";
        let spans = line_spans(text);
        let lines: Vec<(&str, &str)> = spans.iter().map(|span| (&text[span.start..span.end], span.ending(text))).collect();
        assert_eq!(lines, [("a", "\r\n"), ("b", "\n"), ("c\r", "\r\n"), ("", "\n"), ("last", "")]);
        assert!(line_spans("").is_empty());
        assert!(line_spans("\u{feff}").is_empty());
        assert_eq!(line_spans("x\n").len(), 1);
    }

    #[test]
    fn nesting_follows_indentation_and_ends_at_a_heading_or_text_at_the_margin() {
        let text = "- [ ] a\n\t- [ ] b\n    - [ ] c\n  - [ ] d\ntext\n  - [ ] e\n> - [ ] quoted\n>   - [ ] quoted child\n# H\n  - [ ] f\n1. [ ] numbered\n   2) [ ] numbered child\n";
        let scan = scan(text, None);
        let parent = |content: &str| {
            let task = scan.tasks.iter().find(|task| task.task.content == content).unwrap();
            task.parent.map(|at| scan.tasks[at].task.content.as_str())
        };
        assert_eq!(parent("a"), None);
        assert_eq!(parent("b"), Some("a"));
        // A tab and four spaces are the same width: c is b's sibling under a.
        assert_eq!(parent("c"), Some("a"));
        assert_eq!(parent("d"), Some("a"));
        assert_eq!(parent("e"), None, "text at the margin ended the list");
        assert_eq!(parent("quoted child"), Some("quoted"));
        assert_eq!(parent("f"), None, "a heading ended the list");
        assert_eq!(parent("numbered child"), Some("numbered"));
        assert_eq!(scan.headings, [ScannedHeading { line: 8, level: 1, text: "H".into() }]);
        assert_eq!(scan.tasks.iter().find(|task| task.task.content == "f").unwrap().heading, Some(0));
    }

    #[test]
    fn a_tag_filter_takes_the_tag_and_those_under_it_case_blind() {
        let task = |line: &str| line::parse_task_line(line).unwrap();
        assert!(has_tag(&task("- [ ] x #Task"), Some("task")));
        assert!(has_tag(&task("- [ ] x #task/home"), Some("task")));
        assert!(!has_tag(&task("- [ ] x #tasks"), Some("task")));
        assert!(!has_tag(&task("- [ ] x"), Some("task")));
        assert!(has_tag(&task("- [ ] x"), None));
    }

    #[test]
    fn the_done_line_of_a_repeating_task_belongs_to_the_open_line_right_above_its_run() {
        let text = "- [ ] Water 🔁 every day 📅 2026-11-15\n- [x] Water 🔁 every day 📅 2026-11-14 ✅ 2026-11-14\n- [x] Water 🔁 every day 📅 2026-11-13 ✅ 2026-11-13\n\n- [x] Water 🔁 every day 📅 2026-11-01 ✅ 2026-11-01\n- [x] Other 🔁 every day 📅 2026-11-01 ✅ 2026-11-01\n";
        let note = assign("n.md", scan(text, None), None, &HashMap::new(), &|_| false);
        assert_eq!(note.series_head(1), Some(0));
        assert_eq!(note.series_head(2), Some(0));
        assert_eq!(note.series_head(3), None, "not right below the run");
        assert_eq!(note.series_head(4), None, "another task");
        // Ids are unique and well formed.
        let ids: HashSet<&str> = note.tasks.iter().map(|task| task.id.as_str()).collect();
        assert_eq!(ids.len(), 5);
        assert!(note.tasks.iter().all(|task| crate::source::model::is_id(&task.id)));
    }

    #[test]
    fn the_same_text_twice_gets_two_ids_and_keeps_them_in_order() {
        let text = "- [ ] Same\n- [ ] Same\n";
        let first = assign("n.md", scan(text, None), None, &HashMap::new(), &|_| false);
        assert_ne!(first.tasks[0].id, first.tasks[1].id);
        let again = assign("n.md", scan(text, None), Some(&first), &HashMap::new(), &|_| false);
        assert_eq!(again, first);
        // An id another note holds is not taken.
        let held = first.tasks[0].id.clone();
        let other = assign("n.md", scan(text, None), None, &HashMap::new(), &|id| id == held);
        assert!(other.tasks.iter().all(|task| task.id != held));
    }

    #[test]
    fn a_line_completed_lately_gets_its_id_back_where_it_turns_up_again_and_no_other_line_does() {
        let rules = ReadRules { inbox: "Tickpane.md".into(), ..ReadRules::default() };
        let mut vault = Vault::new(PathBuf::from(r"D:\Vault"));
        // The ids of the note's tasks once it holds this.
        let put = |vault: &mut Vault, relative: &str, text: &str| -> Vec<String> {
            vault.index_text(relative, text, text.len() as u64, 0, 0, &rules, &HashMap::new(), None);
            vault.notes[&path_key(relative)].note.tasks.iter().map(|task| task.id.clone()).collect()
        };
        let (open, done) = ("- [ ] Call\n", "- [x] Call ✅ 2026-11-14\n");
        let called = put(&mut vault, "A.md", open);
        let other = put(&mut vault, "B.md", open);
        assert_eq!(put(&mut vault, "A.md", done), called);
        vault.completed_at.insert(called[0].clone(), 7);
        assert!(put(&mut vault, "A.md", "").is_empty());
        // Another note's own task, done in the same words, is still itself.
        assert_eq!(put(&mut vault, "B.md", done), other);
        // A line new to its note is the one that is gone, wherever in a list it stands now.
        assert_eq!(put(&mut vault, "C.md", &done.replace("- ", "> - Done\n>\t1. ")), called);
        assert_eq!(vault.locate(&called[0]), Some(("c.md".into(), 0)));
        // Gone again: a new task in the same words, where that one was at first, is one of its own,
        put(&mut vault, "C.md", "");
        let another = put(&mut vault, "A.md", open);
        assert_ne!(another, called);
        // and does not mean that that one was undone.
        let both = [another[0].clone(), called[0].clone()];
        for text in [format!("{open}{done}"), format!("{open}\n## Done\n{done}")] {
            assert_eq!(put(&mut vault, "A.md", &text), both);
            assert_eq!(put(&mut vault, "A.md", open), another);
        }
        assert_eq!(vault.completed_at.get(&called[0]), Some(&7));
    }

    #[test]
    fn a_saved_vault_reads_back_as_it_was() {
        let mut vault = Vault::new(PathBuf::from(r"D:\Vault"));
        let rules = ReadRules { inbox: "Tickpane.md".into(), ..ReadRules::default() };
        vault.index_text("Daily/A.md", "# H\n- [ ] a\n  - [ ] b\n", 22, 5, 0, &rules, &HashMap::new(), None);
        vault.remember_applied("change-1");
        vault.completed_at.insert("md-1".into(), 7);
        vault.completed_for.insert("md-1".into(), "md-2".into());
        let saved = serde_json::to_string(&vault.saved()).unwrap();
        let back = Vault::from_saved(PathBuf::from(r"D:\Vault"), serde_json::from_str(&saved).unwrap());
        assert_eq!(back.notes["daily/a.md"].note, vault.notes["daily/a.md"].note);
        assert_eq!((back.notes["daily/a.md"].size, back.notes["daily/a.md"].modified), (22, 5));
        assert!(back.was_applied("change-1"));
        assert_eq!(back.completed_at.get("md-1"), Some(&7));
        assert_eq!(back.completed_for.get("md-1").map(String::as_str), Some("md-2"));
        assert_eq!(back.locate(&vault.notes["daily/a.md"].note.tasks[1].id).map(|(_, at)| at), Some(1));
        assert_eq!(folder_key(Path::new(r"D:\Vault\")), folder_key(Path::new("d:/vault")));
    }

    #[test]
    fn what_1_0_0_saved_reads_as_it_did_and_1_0_0_can_read_what_is_saved_now() {
        /// `SavedVault` as 1.0.0 has it.
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Before {
            #[serde(default)]
            notes: Vec<SavedNote>,
            #[serde(default)]
            applied: Vec<String>,
            #[serde(default)]
            completed_at: BTreeMap<String, u64>,
        }
        let theirs = r#"{"notes":[{"path":"A.md","size":29,"modified":5,"recheck":false,"tasks":[{"id":"md-1","line":0,"text":"- [x] a ✅ 2026-11-14"}],"headings":[]}],"applied":["change-1"],"completedAt":{"md-1":7}}"#;
        let mut vault = Vault::from_saved(PathBuf::from(r"D:\Vault"), serde_json::from_str(theirs).unwrap());
        assert_eq!((vault.notes.len(), vault.was_applied("change-1"), vault.completed_at.get("md-1")), (1, true, Some(&7)));
        assert!(vault.completed_for.is_empty());
        // With nothing to add, what is saved is what 1.0.0 saved, to the byte.
        assert_eq!(serde_json::to_string(&vault.saved()).unwrap(), theirs);
        // With something, 1.0.0 passes over it and reads the rest.
        vault.completed_for.insert("md-1".into(), "md-2".into());
        let ours = serde_json::to_string(&vault.saved()).unwrap();
        assert!(ours.contains(r#""completedFor":{"md-1":"md-2"}"#), "{ours}");
        let read: Before = serde_json::from_str(&ours).unwrap();
        assert_eq!((read.notes.len(), read.applied.len(), read.completed_at.get("md-1")), (1, 1, Some(&7)));
    }
}
