//! One line of a Markdown note read as a task, the way the Obsidian Tasks
//! plugin reads it, and the smallest edits that change it.
//!
//! A task line is a list item with a checkbox: `- [ ] Buy milk 🔼 📅 2026-11-14`.
//! The plugin keeps a task's fields as emoji with values at the END of the
//! line and reads them from the end, one after another, until something is
//! not a field; what is left is the description. Tickpane reads them the same
//! way, so that a line means the same here as in Obsidian. It also reads the
//! plugin's other format, Dataview inline fields such as `[due:: 2026-11-14]`,
//! which may stand anywhere in the line.
//!
//! The note is the user's, so an edit changes only the bytes it must: a field
//! that is there gets its new value in place, a new one joins the fields, a
//! removed one takes one space with it, and every other character (spacing,
//! unknown emoji, variation selectors, trailing spaces) stays as it was. Each
//! edit is read back before it is returned, and one that would read as more
//! than the change it was asked for is refused instead of written.
//!
//! Positions are byte offsets into the line. They always fall on character
//! boundaries, because they come either from walking characters or from
//! ASCII bytes found by walking bytes, so slicing with them never panics.

use std::collections::HashSet;
use std::fmt;

use super::date::Date;

/// Some emoji are followed by this to ask for their colourful form. The
/// plugin accepts it after any field emoji, and so does Tickpane; an edit
/// leaves it where it is.
const VARIATION_SELECTOR: char = '\u{FE0F}';

const DUE: char = '\u{1F4C5}'; // 📅
const DUE_CALENDAR: char = '\u{1F4C6}'; // 📆, which the plugin reads as due too
const DUE_SPIRAL: char = '\u{1F5D3}'; // 🗓, likewise
const SCHEDULED: char = '\u{23F3}'; // ⏳
const SCHEDULED_HOURGLASS: char = '\u{231B}'; // ⌛, which the plugin reads as scheduled too
const START: char = '\u{1F6EB}'; // 🛫
const DONE: char = '\u{2705}'; // ✅
const CREATED: char = '\u{2795}'; // ➕
const CANCELLED: char = '\u{274C}'; // ❌
const RECURRENCE: char = '\u{1F501}'; // 🔁
const ID: char = '\u{1F194}'; // 🆔
const DEPENDS_ON: char = '\u{26D4}'; // ⛔
const ON_COMPLETION: char = '\u{1F3C1}'; // 🏁
const HIGHEST: char = '\u{1F53A}'; // 🔺
const HIGH: char = '\u{23EB}'; // ⏫
const MEDIUM: char = '\u{1F53C}'; // 🔼
const LOW: char = '\u{1F53D}'; // 🔽
const LOWEST: char = '\u{23EC}'; // ⏬

/// No one writes more fields than this on one line. The cap keeps a
/// pathological line (thousands of emoji) cheap to read; whatever lies
/// before the last field read counts as the description, as when the plugin
/// stops after its own fixed number of rounds.
const MAX_FIELDS: usize = 256;

/// Characters that end a tag: the plugin's list, plus whitespace, square
/// brackets and backticks, which Obsidian does not take into a tag either.
const NOT_IN_TAGS: &str = "!@#$%^&*(),.?\":{}|<>[]`";

/// Whether a task is still to do. The plugin knows many status characters
/// ("/" in progress, ">" forwarded and so on); every one that is not done
/// (`x`, `X`) or cancelled (`-`) counts as open, as in the plugin's default set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Open,
    Done,
    Cancelled,
}

impl Status {
    pub fn of(status_char: char) -> Status {
        match status_char {
            'x' | 'X' => Status::Done,
            '-' => Status::Cancelled,
            _ => Status::Open,
        }
    }
}

/// The plugin's six levels. A line without a priority emoji is `Normal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Priority {
    Highest,
    High,
    Medium,
    Normal,
    Low,
    Lowest,
}

impl Priority {
    /// The emoji the plugin writes for it; `Normal` has none.
    pub fn emoji(self) -> Option<char> {
        match self {
            Priority::Highest => Some(HIGHEST),
            Priority::High => Some(HIGH),
            Priority::Medium => Some(MEDIUM),
            Priority::Normal => None,
            Priority::Low => Some(LOW),
            Priority::Lowest => Some(LOWEST),
        }
    }

    fn from_emoji(emoji: char) -> Option<Priority> {
        match emoji {
            HIGHEST => Some(Priority::Highest),
            HIGH => Some(Priority::High),
            MEDIUM => Some(Priority::Medium),
            LOW => Some(Priority::Low),
            LOWEST => Some(Priority::Lowest),
            _ => None,
        }
    }

    /// The word the plugin's Dataview format writes, `[priority:: high]`.
    pub fn word(self) -> &'static str {
        match self {
            Priority::Highest => "highest",
            Priority::High => "high",
            Priority::Medium => "medium",
            Priority::Normal => "normal",
            Priority::Low => "low",
            Priority::Lowest => "lowest",
        }
    }

    fn from_word(word: &str) -> Option<Priority> {
        match word.trim().to_ascii_lowercase().as_str() {
            "highest" => Some(Priority::Highest),
            "high" => Some(Priority::High),
            "medium" => Some(Priority::Medium),
            "normal" | "none" => Some(Priority::Normal),
            "low" => Some(Priority::Low),
            "lowest" => Some(Priority::Lowest),
            _ => None,
        }
    }

    /// As `Task::priority`: 4 (shown as P1) for highest, 3 for high, 2 for
    /// medium and 1 for the rest, since the widget has no level below normal.
    pub fn level(self) -> u8 {
        match self {
            Priority::Highest => 4,
            Priority::High => 3,
            Priority::Medium => 2,
            Priority::Normal | Priority::Low | Priority::Lowest => 1,
        }
    }

    /// The priority to write for a `Task::priority` level, given the line's
    /// `current` one. Level 1 keeps a low or lowest priority as it is: those
    /// already read as level 1, and turning them into normal would throw away
    /// what the user chose in Obsidian.
    pub fn for_level(level: u8, current: Priority) -> Priority {
        match level {
            l if l >= 4 => Priority::Highest,
            3 => Priority::High,
            2 => Priority::Medium,
            _ if matches!(current, Priority::Low | Priority::Lowest) => current,
            _ => Priority::Normal,
        }
    }
}

/// The dates a task line can hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DateField {
    Due,
    Scheduled,
    Start,
    Done,
    Created,
    Cancelled,
}

impl DateField {
    pub const ALL: [DateField; 6] =
        [DateField::Due, DateField::Scheduled, DateField::Start, DateField::Done, DateField::Created, DateField::Cancelled];

    /// The emoji Tickpane writes for it (the plugin's first spelling).
    pub fn emoji(self) -> char {
        match self {
            DateField::Due => DUE,
            DateField::Scheduled => SCHEDULED,
            DateField::Start => START,
            DateField::Done => DONE,
            DateField::Created => CREATED,
            DateField::Cancelled => CANCELLED,
        }
    }

    fn from_emoji(emoji: char) -> Option<DateField> {
        match emoji {
            DUE | DUE_CALENDAR | DUE_SPIRAL => Some(DateField::Due),
            SCHEDULED | SCHEDULED_HOURGLASS => Some(DateField::Scheduled),
            START => Some(DateField::Start),
            DONE => Some(DateField::Done),
            CREATED => Some(DateField::Created),
            CANCELLED => Some(DateField::Cancelled),
            _ => None,
        }
    }

    /// The key of the plugin's Dataview format, `[due:: 2026-11-14]`.
    pub fn dataview_key(self) -> &'static str {
        match self {
            DateField::Due => "due",
            DateField::Scheduled => "scheduled",
            DateField::Start => "start",
            DateField::Done => "completion",
            DateField::Created => "created",
            DateField::Cancelled => "cancelled",
        }
    }
}

/// How a field is written: as an emoji with its value, or as a Dataview
/// inline field in square brackets or parentheses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
    Emoji,
    Dataview { open: char },
}

/// A date the line holds and the way it is written there, so that a new
/// value can be written the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FieldDate {
    pub date: Date,
    pub form: Form,
}

/// What a task line says. When the line names a field twice, the leftmost
/// one counts, as in the plugin (it reads from the end and the last one it
/// reads wins); an emoji field counts before a Dataview field of the same kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskLine {
    pub status: Status,
    /// The character in the checkbox, `' '` for `[ ]`.
    pub status_char: char,
    /// The column of the list marker: spaces and `>` count one, a tab moves on
    /// to the next multiple of four, as in Markdown.
    pub indent_width: usize,
    /// The description: what is left when the fields, the tags among them and
    /// the Dataview fields Tickpane reads are taken out; tags inside the
    /// sentence stay as written. Trimmed.
    pub content: String,
    /// Every `#tag` of the line without its `#`, in the order they stand, each
    /// once (case-blind, with its first spelling).
    pub tags: Vec<String>,
    pub due: Option<FieldDate>,
    pub scheduled: Option<FieldDate>,
    pub start: Option<FieldDate>,
    pub done: Option<FieldDate>,
    pub created: Option<FieldDate>,
    pub cancelled: Option<FieldDate>,
    pub priority: Priority,
    /// The rule after 🔁 (or in `[repeat:: …]`), trimmed, as written.
    pub recurrence: Option<String>,
    /// The value after 🆔 (or in `[id:: …]`).
    pub id_field: Option<String>,
    /// A block id at the very end, `^abc-1`, without the `^`.
    pub block_id: Option<String>,
    /// The ids after ⛔ (or in `[dependsOn:: …]`), as written.
    pub depends_on: Option<String>,
    /// The word after 🏁 (or in `[onCompletion:: …]`): "keep" or "delete".
    pub on_completion: Option<String>,
}

impl TaskLine {
    /// The date of one field.
    pub fn date(&self, field: DateField) -> Option<FieldDate> {
        match field {
            DateField::Due => self.due,
            DateField::Scheduled => self.scheduled,
            DateField::Start => self.start,
            DateField::Done => self.done,
            DateField::Created => self.created,
            DateField::Cancelled => self.cancelled,
        }
    }
}

/// One change to a task line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineEdit {
    /// Ticks the box (`x`) and sets the done date: ✅, or `[completion:: …]`
    /// on a line that writes its dates as Dataview fields. A line that is
    /// already done keeps its done date.
    Complete { on: Date },
    /// Clears the box and removes the done date (and the cancelled date of a
    /// cancelled task).
    Reopen,
    /// Replaces the description. Tags in it stay as the user typed them;
    /// the fields and the tags among them stay where they are.
    SetContent(String),
    /// Sets a date in place when the line has it, in the same form, or adds
    /// it; None removes it.
    SetDate { field: DateField, date: Option<Date> },
    SetPriority(Priority),
}

/// Why an edit was not made. `message` is a sentence for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    NotATask,
    EmptyContent,
    Unsupported(String),
}

impl EditError {
    pub fn message(&self) -> String {
        match self {
            EditError::NotATask => "This line is not a task.".to_string(),
            EditError::EmptyContent => "A task needs a name.".to_string(),
            EditError::Unsupported(sentence) => sentence.clone(),
        }
    }
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for EditError {}

/// Reads one line (without its line ending) as a task, or None when it is
/// not one. A task line is: optional indentation of spaces and tabs (also
/// inside a blockquote, `> `), a list marker (`-`, `*`, `+`, or digits and
/// `.` or `)`), a space, a checkbox with exactly one character, then a space
/// or the end of the line. Lines inside code blocks are tasks to this
/// function; the index skips them (`is_fence`).
pub fn parse_task_line(line: &str) -> Option<TaskLine> {
    parse(line).map(|parsed| parsed.task)
}

/// An ATX heading, `## Text`: its level (1 to 6) and its text, trimmed and
/// without the closing `#`s. Up to three spaces may come before it; four make
/// it code. Setext headings (underlined) are not read.
pub fn heading(line: &str) -> Option<(u8, String)> {
    let line = line.strip_prefix('\u{FEFF}').unwrap_or(line);
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < 3 && bytes.get(i) == Some(&b' ') {
        i += 1;
    }
    let hashes = i;
    while bytes.get(i) == Some(&b'#') {
        i += 1;
    }
    let level = i - hashes;
    if level == 0 || level > 6 || !matches!(bytes.get(i), None | Some(b' ' | b'\t')) {
        return None;
    }
    let mut text = line[i..].trim();
    let without_closing = text.trim_end_matches('#');
    if without_closing.len() != text.len() && (without_closing.is_empty() || without_closing.ends_with([' ', '\t'])) {
        text = without_closing.trim_end();
    }
    Some((level as u8, text.to_string()))
}

/// The indentation width of any list item, a task or not (`- `, `* `, `+ `,
/// `1. `, `1) `), as `TaskLine::indent_width` counts it; None when the line is
/// not a list item. A thematic break such as `* * *` is not one.
pub fn list_indent(line: &str) -> Option<usize> {
    let marker = list_marker(line)?;
    let bytes = line.as_bytes();
    if !matches!(bytes.get(marker.end), None | Some(b' ' | b'\t')) {
        return None;
    }
    let first = bytes[marker.start];
    if first == b'-' || first == b'*' {
        let rest = &line[marker.start..];
        let marks = rest.bytes().filter(|&b| b == first).count();
        if marks >= 3 && rest.bytes().all(|b| b == first || b == b' ' || b == b'\t') {
            return None;
        }
    }
    Some(marker.indent_width)
}

/// A list item's line without what depends on where in a list it stands: its
/// indentation, any blockquote marks and the list marker. Another line as it is.
pub fn after_marker(line: &str) -> &str {
    list_marker(line).map_or(line, |marker| &line[marker.end..])
}

/// A code fence: three or more backticks or tildes, after at most three
/// spaces. What is between an opening fence and its closing one is code, so
/// the index reads no tasks there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fence {
    pub marker: char,
    pub length: usize,
    /// Text after the marks (a language name). Only an opening fence may have it.
    pub info: bool,
}

impl Fence {
    /// Whether this fence ends a block that `opening` began: the same mark, at
    /// least as many of them, and nothing after them.
    pub fn closes(&self, opening: &Fence) -> bool {
        self.marker == opening.marker && self.length >= opening.length && !self.info
    }
}

pub fn fence(line: &str) -> Option<Fence> {
    let line = line.strip_prefix('\u{FEFF}').unwrap_or(line);
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < 3 && bytes.get(i) == Some(&b' ') {
        i += 1;
    }
    let marker = *bytes.get(i)?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let marks = i;
    while bytes.get(i) == Some(&marker) {
        i += 1;
    }
    let length = i - marks;
    let rest = &line[i..];
    // "```code```" in a sentence is inline code, not a fence.
    if length < 3 || (marker == b'`' && rest.contains('`')) {
        return None;
    }
    Some(Fence { marker: marker as char, length, info: !rest.trim().is_empty() })
}

/// Whether the line opens or closes a fenced code block.
pub fn is_fence(line: &str) -> bool {
    fence(line).is_some()
}

/// What tells one task from another in a note when the line changes: its 🆔,
/// else its block id, else its description lowercased with each run of
/// whitespace made one space.
pub fn identity_key(task: &TaskLine) -> String {
    if let Some(id) = &task.id_field {
        return id.clone();
    }
    if let Some(block) = &task.block_id {
        return block.clone();
    }
    task.content.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Makes each edit in turn and returns the new line. Each one is read back
/// and checked; one that would change anything but what it is for is refused
/// and nothing is returned.
pub fn edit_line(line: &str, edits: &[LineEdit]) -> Result<String, EditError> {
    let mut current = line.to_string();
    if parse(&current).is_none() {
        return Err(EditError::NotATask);
    }
    for edit in edits {
        let before = parse(&current).ok_or(EditError::NotATask)?;
        let next = apply_edit(&current, &before, edit)?;
        let after = parse(&next).ok_or_else(unsafe_edit)?;
        if !verified(edit, &before.task, &after.task) {
            return Err(unsafe_edit());
        }
        current = next;
    }
    Ok(current)
}

/// A new task line for a note: `- [ ] content #tag 🔼 📅 2026-11-14`.
/// Line breaks in `content` become spaces, since a task is one line. Tags are
/// written without spaces or the characters that would end them; one the
/// content already has, or one that would be only digits, is left out.
pub fn new_task_line(content: &str, due: Option<Date>, priority: Priority, tags: &[String]) -> String {
    let content = clean_content(content);
    let mut known = Tags::default();
    if let Some(task) = parse_task_line(&format!("- [ ] {content}")) {
        for tag in &task.tags {
            known.push(tag);
        }
    }
    let mut parts = Vec::new();
    if !content.is_empty() {
        parts.push(content.clone());
    }
    for tag in tags {
        let name = clean_tag(tag);
        if is_tag_name(&name) && known.push(&name) {
            parts.push(format!("#{name}"));
        }
    }
    if let Some(emoji) = priority.emoji() {
        parts.push(emoji.to_string());
    }
    if let Some(due) = due {
        parts.push(format!("{DUE} {}", due.format()));
    }
    if parts.is_empty() {
        "- [ ]".to_string()
    } else {
        format!("- [ ] {}", parts.join(" "))
    }
}

/// The new open line of a repeating task, made from the line being completed:
/// the box cleared; due, scheduled and start each moved by `shift_days`; a
/// created date set to `today` (the plugin dates a new occurrence the day it
/// is made); and the done and cancelled dates, the 🆔 and the block id gone,
/// since those belong to the completed line. Everything else stays. The
/// error is a sentence for the user.
pub(super) fn next_occurrence(line: &str, shift_days: i64, today: Date) -> Result<String, String> {
    let parsed = parse(line).ok_or_else(|| EditError::NotATask.message())?;
    let layout = &parsed.layout;
    let mut splices = Vec::new();
    if parsed.task.status_char != ' ' {
        splices.push(status_splice(layout, ' '));
    }
    let mut moved = Vec::new();
    for item in &layout.items {
        match item.kind {
            Kind::Date(field @ (DateField::Due | DateField::Scheduled | DateField::Start)) => {
                let date = item_date(line, item).ok_or_else(|| unreadable(line, item))?.date;
                let new = Date::from_days_checked(date.to_days().saturating_add(shift_days))
                    .ok_or_else(|| "Tickpane cannot move this task's dates that far.".to_string())?;
                moved.push((field, item.start, new));
                splices.push(replace_value(line, item, &new.format()));
            }
            Kind::Date(DateField::Created) => splices.push(replace_value(line, item, &today.format())),
            Kind::Date(DateField::Done | DateField::Cancelled) | Kind::Id | Kind::BlockId => {
                splices.push(removal(line, layout, item));
            }
            _ => {}
        }
    }
    let new_line = apply(line, splices);
    let check = parse(&new_line).ok_or_else(|| unsafe_edit().message())?.task;
    let before = &parsed.task;
    let had_created = layout.items.iter().any(|item| item.kind == Kind::Date(DateField::Created));
    let expected = |field: DateField| {
        let primary = primary(layout, Kind::Date(field))?;
        moved.iter().find(|(f, start, _)| *f == field && *start == primary.start).map(|(_, _, date)| *date)
    };
    let fine = check.status == Status::Open
        && check.content == before.content
        && check.tags == before.tags
        && check.priority == before.priority
        && check.recurrence == before.recurrence
        && check.depends_on == before.depends_on
        && check.on_completion == before.on_completion
        && check.done.is_none()
        && check.cancelled.is_none()
        && check.id_field.is_none()
        && check.block_id.is_none()
        && check.created.map(|f| f.date) == had_created.then_some(today)
        && [DateField::Due, DateField::Scheduled, DateField::Start]
            .into_iter()
            .all(|field| check.date(field).map(|f| f.date) == expected(field));
    if fine {
        Ok(new_line)
    } else {
        Err(unsafe_edit().message())
    }
}

/// The text of the first due, scheduled or start date of the line that is
/// written as a date but is not one (2026-02-30), if any. A repeating task
/// with such a date cannot be moved on.
pub(super) fn unreadable_date(line: &str) -> Option<String> {
    let parsed = parse(line)?;
    parsed
        .layout
        .items
        .iter()
        .filter(|item| matches!(item.kind, Kind::Date(DateField::Due | DateField::Scheduled | DateField::Start)))
        .find(|item| item_date(line, item).is_none())
        .map(|item| line[item.value_start..item.value_end].trim().to_string())
}

// ---------------------------------------------------------------------------
// Reading.

/// What a field of the line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Date(DateField),
    Priority,
    Recurrence,
    Id,
    DependsOn,
    OnCompletion,
    Tag,
    BlockId,
}

/// One field found in the line.
#[derive(Clone, Copy, Debug)]
struct Item {
    kind: Kind,
    form: Form,
    /// The whole field: emoji, variation selector and value, or `[key:: value]`.
    start: usize,
    end: usize,
    /// The part an edit replaces: the date (without a Dataview time after it),
    /// the priority emoji or word, the rule, the id, the tag's name.
    value_start: usize,
    value_end: usize,
    /// Among the fields at the end of the line, rather than a Dataview field
    /// inside the description.
    trailing: bool,
}

/// Where the parts of a task line are.
struct Layout {
    status_start: usize,
    status_end: usize,
    /// Just after the checkbox's `]`.
    body_start: usize,
    /// The description, without the whitespace around it.
    desc_start: usize,
    desc_end: usize,
    /// Where the whitespace at the end of the line begins.
    trail_start: usize,
    /// Every field, in line order.
    items: Vec<Item>,
}

struct Parsed {
    layout: Layout,
    task: TaskLine,
}

struct Marker {
    indent_width: usize,
    start: usize,
    end: usize,
}

/// The list marker after any indentation and blockquote marks. A byte order
/// mark counts as nothing, so that the first line of a file that has one
/// reads like the others.
fn list_marker(line: &str) -> Option<Marker> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut width = 0usize;
    loop {
        if line[i..].starts_with('\u{FEFF}') {
            i += '\u{FEFF}'.len_utf8();
            continue;
        }
        match bytes.get(i) {
            Some(b' ' | b'>') => width += 1,
            Some(b'\t') => width += 4 - width % 4,
            _ => break,
        }
        i += 1;
    }
    let start = i;
    match bytes.get(i) {
        Some(b'-' | b'*' | b'+') => i += 1,
        Some(b) if b.is_ascii_digit() => {
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if !matches!(bytes.get(i), Some(b'.' | b')')) {
                return None;
            }
            i += 1;
        }
        _ => return None,
    }
    Some(Marker { indent_width: width, start, end: i })
}

fn parse(line: &str) -> Option<Parsed> {
    let marker = list_marker(line)?;
    let bytes = line.as_bytes();
    // One or more spaces after the marker, as the plugin allows.
    let mut i = marker.end;
    if bytes.get(i) != Some(&b' ') {
        return None;
    }
    while bytes.get(i) == Some(&b' ') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'[') {
        return None;
    }
    let status_start = i + 1;
    let status_char = line[status_start..].chars().next()?;
    let status_end = status_start + status_char.len_utf8();
    if bytes.get(status_end) != Some(&b']') {
        return None;
    }
    let body_start = status_end + 1;
    if !matches!(bytes.get(body_start), None | Some(b' ' | b'\t')) {
        return None;
    }

    // The fields, read from the end as the plugin reads them. `floor` is as
    // far back as any of them may reach.
    let floor = body_start;
    let trail_start = floor.max(line.trim_end().len());
    let mut items = Vec::new();
    let mut end = trail_start;
    if let Some(item) = block_id_at(line, floor, end) {
        end = trim_back(line, floor, item.start);
        items.push(item);
    }
    let spans = dataview_fields(line, floor, end);
    let mut rounds = 0;
    while end > floor && rounds < MAX_FIELDS {
        rounds += 1;
        let Some(item) = field_at(line, floor, end, &spans) else { break };
        end = trim_back(line, floor, item.start);
        items.push(item);
    }
    let desc_end = end;
    let desc_start = skip_whitespace(line, floor, desc_end);
    items.extend(spans.iter().filter(|span| span.end <= desc_end).map(|span| Item { trailing: false, ..*span }));
    items.sort_by_key(|item| item.start);

    let layout = Layout { status_start, status_end, body_start, desc_start, desc_end, trail_start, items };
    let task = task_of(line, &layout, status_char, marker.indent_width);
    Some(Parsed { layout, task })
}

fn task_of(line: &str, layout: &Layout, status_char: char, indent_width: usize) -> TaskLine {
    let inner: Vec<&Item> = layout.items.iter().filter(|item| !item.trailing).collect();
    let content = content_of(line, layout.desc_start, layout.desc_end, &inner);
    let mut tags = Tags::default();
    inner_tags(line, layout.desc_start, layout.desc_end, &inner, &mut tags);
    for item in layout.items.iter().filter(|item| item.kind == Kind::Tag) {
        tags.push(&line[item.value_start..item.value_end]);
    }
    let date = |field| primary(layout, Kind::Date(field)).and_then(|item| item_date(line, item));
    let text = |kind| {
        primary(layout, kind)
            .map(|item| line[item.value_start..item.value_end].trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let priority = primary(layout, Kind::Priority)
        .and_then(|item| {
            let value = &line[item.value_start..item.value_end];
            match item.form {
                Form::Emoji => value.chars().next().and_then(Priority::from_emoji),
                Form::Dataview { .. } => Priority::from_word(value),
            }
        })
        .unwrap_or(Priority::Normal);
    TaskLine {
        status: Status::of(status_char),
        status_char,
        indent_width,
        content,
        tags: tags.names,
        due: date(DateField::Due),
        scheduled: date(DateField::Scheduled),
        start: date(DateField::Start),
        done: date(DateField::Done),
        created: date(DateField::Created),
        cancelled: date(DateField::Cancelled),
        priority,
        recurrence: text(Kind::Recurrence),
        id_field: text(Kind::Id),
        block_id: text(Kind::BlockId),
        depends_on: text(Kind::DependsOn),
        on_completion: text(Kind::OnCompletion),
    }
}

/// The field of a kind that counts: the leftmost emoji one, else the leftmost Dataview one.
fn primary(layout: &Layout, kind: Kind) -> Option<&Item> {
    let of_kind = || layout.items.iter().filter(move |item| item.kind == kind);
    of_kind().find(|item| item.form == Form::Emoji).or_else(|| of_kind().next())
}

fn item_date(line: &str, item: &Item) -> Option<FieldDate> {
    Date::parse(&line[item.value_start..item.value_end]).map(|date| FieldDate { date, form: item.form })
}

/// The field that ends at `end`, if any.
fn field_at(line: &str, floor: usize, end: usize, spans: &[Item]) -> Option<Item> {
    if let Ok(index) = spans.binary_search_by_key(&end, |span| span.end) {
        return Some(spans[index]);
    }
    priority_at(line, floor, end)
        .or_else(|| date_at(line, floor, end))
        .or_else(|| id_at(line, floor, end))
        .or_else(|| depends_on_at(line, floor, end))
        .or_else(|| on_completion_at(line, floor, end))
        .or_else(|| tag_at(line, floor, end))
        .or_else(|| recurrence_at(line, floor, end))
}

/// The character that ends at byte `end`, with where it starts.
fn char_before(line: &str, end: usize) -> Option<(usize, char)> {
    line[..end].chars().next_back().map(|c| (end - c.len_utf8(), c))
}

/// Where the run of characters that pass `test` and end at `end` begins, not
/// before `floor`.
fn run_back(line: &str, floor: usize, end: usize, test: impl Fn(char) -> bool) -> usize {
    let mut start = end;
    while start > floor {
        match char_before(line, start) {
            Some((at, c)) if at >= floor && test(c) => start = at,
            _ => break,
        }
    }
    start
}

/// Where the run of characters that pass `test` and start at `start` ends, not after `limit`.
fn run_forward(line: &str, start: usize, limit: usize, test: impl Fn(char) -> bool) -> usize {
    let mut end = start;
    for c in line[start..limit].chars() {
        if !test(c) {
            break;
        }
        end += c.len_utf8();
    }
    end
}

fn trim_back(line: &str, floor: usize, end: usize) -> usize {
    run_back(line, floor, end, char::is_whitespace)
}

fn skip_whitespace(line: &str, start: usize, limit: usize) -> usize {
    run_forward(line, start, limit, char::is_whitespace)
}

/// The emoji of a field whose value begins at `value_start`: going back over
/// spaces, then a variation selector if there is one, then the emoji.
fn emoji_before(line: &str, floor: usize, value_start: usize) -> Option<(usize, char)> {
    let mut at = run_back(line, floor, value_start, |c| c == ' ' || c == '\t');
    if let Some((selector, VARIATION_SELECTOR)) = char_before(line, at) {
        if selector >= floor {
            at = selector;
        }
    }
    char_before(line, at).filter(|(start, _)| *start >= floor)
}

fn emoji_item(kind: Kind, start: usize, end: usize, value_start: usize, value_end: usize) -> Item {
    Item { kind, form: Form::Emoji, start, end, value_start, value_end, trailing: true }
}

/// A priority emoji at the end, perhaps with a variation selector after it.
fn priority_at(line: &str, floor: usize, end: usize) -> Option<Item> {
    let (mut at, mut c) = char_before(line, end).filter(|(at, _)| *at >= floor)?;
    if c == VARIATION_SELECTOR {
        (at, c) = char_before(line, at).filter(|(at, _)| *at >= floor)?;
    }
    Priority::from_emoji(c)?;
    Some(emoji_item(Kind::Priority, at, end, at, at + c.len_utf8()))
}

/// A date field at the end: a date emoji, spaces, and `YYYY-MM-DD` (which
/// need not be a real date: the plugin takes 2026-02-30 as a field too, so
/// that it does not end up in the description).
fn date_at(line: &str, floor: usize, end: usize) -> Option<Item> {
    if end < floor + 10 || !line.is_char_boundary(end - 10) {
        return None;
    }
    let value_start = end - 10;
    if !looks_like_date(&line[value_start..end]) {
        return None;
    }
    let (start, emoji) = emoji_before(line, floor, value_start)?;
    let field = DateField::from_emoji(emoji)?;
    Some(emoji_item(Kind::Date(field), start, end, value_start, end))
}

fn looks_like_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() })
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// 🆔 and an id at the end.
fn id_at(line: &str, floor: usize, end: usize) -> Option<Item> {
    let value_start = run_back(line, floor, end, is_id_char);
    if value_start == end {
        return None;
    }
    let (start, emoji) = emoji_before(line, floor, value_start)?;
    (emoji == ID).then(|| emoji_item(Kind::Id, start, end, value_start, end))
}

/// ⛔ and one or more ids with commas between them at the end.
fn depends_on_at(line: &str, floor: usize, end: usize) -> Option<Item> {
    let run = run_back(line, floor, end, |c| is_id_char(c) || c == ',' || c == ' ' || c == '\t');
    let value_start = skip_whitespace(line, run, end);
    let value = &line[value_start..end];
    if value.is_empty() || !value.split(',').all(|id| !id.trim().is_empty() && id.trim().chars().all(is_id_char)) {
        return None;
    }
    let (start, emoji) = emoji_before(line, floor, value_start)?;
    (emoji == DEPENDS_ON).then(|| emoji_item(Kind::DependsOn, start, end, value_start, end))
}

/// 🏁 and a word at the end.
fn on_completion_at(line: &str, floor: usize, end: usize) -> Option<Item> {
    let value_start = run_back(line, floor, end, |c| c.is_ascii_alphabetic());
    if value_start == end {
        return None;
    }
    let (start, emoji) = emoji_before(line, floor, value_start)?;
    (emoji == ON_COMPLETION).then(|| emoji_item(Kind::OnCompletion, start, end, value_start, end))
}

/// 🔁 and a rule at the end. The rule may hold only what the plugin lets it
/// hold (letters, digits, spaces, commas and `!`), which is also what keeps a
/// tag or another field after it out of it.
fn recurrence_at(line: &str, floor: usize, end: usize) -> Option<Item> {
    let run = run_back(line, floor, end, |c| c.is_ascii_alphanumeric() || c == ',' || c == ' ' || c == '!');
    let value_start = skip_whitespace(line, run, end);
    if value_start == end {
        return None;
    }
    let (start, emoji) = emoji_before(line, floor, run)?;
    (emoji == RECURRENCE).then(|| emoji_item(Kind::Recurrence, start, end, value_start, end))
}

fn is_tag_char(c: char) -> bool {
    !c.is_whitespace() && !NOT_IN_TAGS.contains(c)
}

/// Obsidian does not take a name of digits only as a tag: "issue #123" is text.
fn is_tag_name(name: &str) -> bool {
    !name.is_empty() && !name.bytes().all(|b| b.is_ascii_digit())
}

/// A `#tag` at the end, after whitespace.
fn tag_at(line: &str, floor: usize, end: usize) -> Option<Item> {
    let value_start = run_back(line, floor, end, is_tag_char);
    if value_start == end || !is_tag_name(&line[value_start..end]) {
        return None;
    }
    let (hash, c) = char_before(line, value_start)?;
    if c != '#' || hash <= floor {
        return None;
    }
    let (_, before) = char_before(line, hash)?;
    before.is_whitespace().then(|| emoji_item(Kind::Tag, hash, end, value_start, end))
}

/// A block id at the very end, ` ^abc-1`, which Obsidian links to.
fn block_id_at(line: &str, floor: usize, end: usize) -> Option<Item> {
    let value_start = run_back(line, floor, end, |c| c.is_ascii_alphanumeric() || c == '-');
    if value_start == end {
        return None;
    }
    let (caret, c) = char_before(line, value_start)?;
    if c != '^' || caret <= floor {
        return None;
    }
    let (_, before) = char_before(line, caret)?;
    before.is_whitespace().then(|| emoji_item(Kind::BlockId, caret, end, value_start, end))
}

/// The key of a Dataview inline field that Tickpane reads, case-blind.
fn dataview_kind(key: &str) -> Option<Kind> {
    let kind = match key.to_ascii_lowercase().as_str() {
        "due" => Kind::Date(DateField::Due),
        "scheduled" => Kind::Date(DateField::Scheduled),
        "start" => Kind::Date(DateField::Start),
        "completion" => Kind::Date(DateField::Done),
        "created" => Kind::Date(DateField::Created),
        "cancelled" => Kind::Date(DateField::Cancelled),
        "priority" => Kind::Priority,
        "repeat" => Kind::Recurrence,
        "id" => Kind::Id,
        "dependson" => Kind::DependsOn,
        "oncompletion" => Kind::OnCompletion,
        _ => return None,
    };
    Some(kind)
}

/// Every Dataview inline field of a key Tickpane reads, `[key:: value]` or
/// `(key:: value)`, between `from` and `to`. Fields of other keys are left
/// in the description, as Dataview's own notes on the line. A value holding
/// a bracket is not read (Dataview allows links there; dates do not need
/// them), so the scan never goes back over what it has passed.
fn dataview_fields(line: &str, from: usize, to: usize) -> Vec<Item> {
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let mut i = from;
    while i < to {
        if matches!(bytes[i], b'[' | b'(') {
            if let Some(item) = dataview_at(line, i, to) {
                i = item.end;
                found.push(item);
                continue;
            }
        }
        i += 1;
    }
    found
}

fn dataview_at(line: &str, open_at: usize, to: usize) -> Option<Item> {
    let bytes = &line.as_bytes()[..to];
    let open = bytes[open_at];
    let close = if open == b'[' { b']' } else { b')' };
    let mut i = open_at + 1;
    while matches!(bytes.get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    let key_start = i;
    while bytes.get(i).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-') {
        i += 1;
    }
    let key_end = i;
    if key_end == key_start || key_end - key_start > 16 {
        return None;
    }
    while matches!(bytes.get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    if bytes.get(i) != Some(&b':') || bytes.get(i + 1) != Some(&b':') {
        return None;
    }
    let kind = dataview_kind(&line[key_start..key_end])?;
    i += 2;
    let value_area = i;
    while bytes.get(i).is_some_and(|b| !matches!(b, b'[' | b']' | b'(' | b')')) {
        i += 1;
    }
    if bytes.get(i) != Some(&close) {
        return None;
    }
    let raw = &line[value_area..i];
    let value_start = value_area + (raw.len() - raw.trim_start().len());
    let mut value_end = (value_area + raw.trim_end().len()).max(value_start);
    if let Kind::Date(_) = kind {
        // A time after the date ("2026-11-14T10:00") is read past: the date is the value.
        let value = &line[value_start..value_end];
        if value.len() > 10
            && value.is_char_boundary(10)
            && Date::parse(&value[..10]).is_some()
            && matches!(value.as_bytes()[10], b'T' | b' ')
        {
            value_end = value_start + 10;
        }
    }
    Some(Item {
        kind,
        form: Form::Dataview { open: open as char },
        start: open_at,
        end: i + 1,
        value_start,
        value_end,
        trailing: true,
    })
}

/// The description without the Dataview fields inside it. Where one is taken
/// out, the words on either side keep one space between them.
fn content_of(line: &str, start: usize, end: usize, inner: &[&Item]) -> String {
    fn join(out: &mut String, piece: &str) {
        if piece.is_empty() {
            return;
        }
        if out.is_empty() || out.ends_with(char::is_whitespace) {
            out.push_str(piece.trim_start());
        } else {
            if !piece.starts_with(char::is_whitespace) {
                out.push(' ');
            }
            out.push_str(piece);
        }
    }
    let mut out = String::new();
    let mut at = start;
    for item in inner {
        join(&mut out, &line[at..item.start]);
        at = item.end;
    }
    join(&mut out, &line[at..end]);
    out.trim().to_string()
}

/// Tags inside the description: `#` after whitespace, outside `code`, with a
/// name that is not only digits.
fn inner_tags(line: &str, start: usize, end: usize, inner: &[&Item], tags: &mut Tags) {
    let mut skip = inner.iter().peekable();
    let mut in_code = false;
    let mut previous = char_before(line, start).map(|(_, c)| c);
    let mut i = start;
    while i < end {
        if let Some(item) = skip.peek() {
            if i >= item.start {
                i = item.end.max(i);
                previous = Some(']');
                skip.next();
                continue;
            }
        }
        let Some(c) = line[i..].chars().next() else { break };
        if c == '`' {
            in_code = !in_code;
        } else if c == '#' && !in_code && previous.is_none_or(char::is_whitespace) {
            let name_start = i + 1;
            let name_end = run_forward(line, name_start, end, is_tag_char);
            let name = &line[name_start..name_end];
            if is_tag_name(name) {
                tags.push(name);
            }
        }
        previous = Some(c);
        i += c.len_utf8();
    }
}

/// Tag names in order, each once whatever its case.
#[derive(Default)]
struct Tags {
    names: Vec<String>,
    seen: HashSet<String>,
}

impl Tags {
    /// Adds a name it does not have yet; says whether it did.
    fn push(&mut self, name: &str) -> bool {
        let added = self.seen.insert(name.to_lowercase());
        if added {
            self.names.push(name.to_string());
        }
        added
    }
}

// ---------------------------------------------------------------------------
// Editing.

/// Kinds a new field goes before, besides the block id, which is always
/// last. The plugin writes the done date last and the cancelled date just
/// before it; the 🆔 and ⛔ of a line are best left where the user has them.
const BEFORE_DONE: &[Kind] = &[];
const BEFORE_CANCELLED: &[Kind] = &[Kind::Date(DateField::Done)];
const BEFORE_OTHERS: &[Kind] =
    &[Kind::Date(DateField::Done), Kind::Date(DateField::Cancelled), Kind::Id, Kind::DependsOn];

fn before_for(field: DateField) -> &'static [Kind] {
    match field {
        DateField::Done => BEFORE_DONE,
        DateField::Cancelled => BEFORE_CANCELLED,
        _ => BEFORE_OTHERS,
    }
}

/// Replace `start..end` with `text`.
struct Splice {
    start: usize,
    end: usize,
    text: String,
}

/// Makes the splices. Two removals that share a space (one takes the space
/// after it, the next the same space before it) are made as one.
fn apply(line: &str, mut splices: Vec<Splice>) -> String {
    splices.sort_by_key(|splice| (splice.start, splice.end));
    let mut out = String::with_capacity(line.len() + 32);
    let mut at = 0;
    for splice in splices {
        let start = splice.start.max(at);
        let end = splice.end.max(start);
        out.push_str(&line[at..start]);
        out.push_str(&splice.text);
        at = end;
    }
    out.push_str(&line[at..]);
    out
}

fn status_splice(layout: &Layout, status: char) -> Splice {
    Splice { start: layout.status_start, end: layout.status_end, text: status.to_string() }
}

/// A new value for a field, in place. An empty Dataview value (`[due::]`)
/// gets a space before the new one, as the plugin writes it.
fn replace_value(line: &str, item: &Item, value: &str) -> Splice {
    let mut text = value.to_string();
    let needs_space = item.value_start == item.value_end
        && matches!(item.form, Form::Dataview { .. })
        && char_before(line, item.value_start).is_some_and(|(_, c)| !c.is_whitespace());
    if needs_space {
        text.insert(0, ' ');
    }
    Splice { start: item.value_start, end: item.value_end, text }
}

/// Takes a field out with one space: the one before it, or the one after it
/// when the one before is the space after the checkbox (which the line needs)
/// or there is none. Between two words, the field goes and one space stays.
/// The whitespace at the end of the line is never taken.
fn removal(line: &str, layout: &Layout, item: &Item) -> Splice {
    let before = char_before(line, item.start);
    let after = line[item.end..].chars().next();
    let space_before = before.is_some_and(|(_, c)| c.is_whitespace());
    if after.is_some_and(|c| !c.is_whitespace()) {
        let text = if space_before { "" } else { " " };
        return Splice { start: item.start, end: item.end, text: text.to_string() };
    }
    match before {
        Some((at, c)) if c.is_whitespace() && at > layout.body_start => {
            Splice { start: at, end: item.end, text: String::new() }
        }
        _ => {
            let mut end = item.end;
            if let Some(c) = after {
                if c.is_whitespace() && end < layout.trail_start {
                    end += c.len_utf8();
                }
            }
            Splice { start: item.start, end, text: String::new() }
        }
    }
}

/// Where a new field goes: after the last field that is not one of
/// `before` (nor the block id); after the description when there is none.
fn insertion_point(layout: &Layout, before: &[Kind]) -> usize {
    layout
        .items
        .iter()
        .rev()
        .filter(|item| item.trailing)
        .find(|item| item.kind != Kind::BlockId && !before.contains(&item.kind))
        .map_or(layout.desc_end, |item| item.end)
}

fn insert(layout: &Layout, before: &[Kind], field: String) -> Splice {
    let at = insertion_point(layout, before);
    Splice { start: at, end: at, text: format!(" {field}") }
}

fn closing(open: char) -> char {
    if open == '(' {
        ')'
    } else {
        ']'
    }
}

fn date_text(field: DateField, date: Date, form: Form) -> String {
    match form {
        Form::Emoji => format!("{} {}", field.emoji(), date.format()),
        Form::Dataview { open } => format!("{open}{}:: {}{}", field.dataview_key(), date.format(), closing(open)),
    }
}

/// A new date is written as Dataview when the line writes its dates that way
/// (and none as emoji), in the same brackets as the first of them.
fn new_date_form(line: &str, layout: &Layout) -> Form {
    let dates = || layout.items.iter().filter(|item| matches!(item.kind, Kind::Date(_)));
    if dates().any(|item| item.form == Form::Emoji) {
        return Form::Emoji;
    }
    dates().next().map_or(Form::Emoji, |item| dataview_form(line, item))
}

/// A new priority is written as Dataview when the line has Dataview fields
/// and no emoji fields.
fn new_priority_form(line: &str, layout: &Layout) -> Form {
    let fields = || layout.items.iter().filter(|item| !matches!(item.kind, Kind::Tag | Kind::BlockId));
    if fields().any(|item| item.form == Form::Emoji) {
        return Form::Emoji;
    }
    fields().next().map_or(Form::Emoji, |item| dataview_form(line, item))
}

fn dataview_form(line: &str, item: &Item) -> Form {
    match line[item.start..].chars().next() {
        Some('(') => Form::Dataview { open: '(' },
        _ => Form::Dataview { open: '[' },
    }
}

fn apply_edit(line: &str, parsed: &Parsed, edit: &LineEdit) -> Result<String, EditError> {
    let layout = &parsed.layout;
    let task = &parsed.task;
    let mut splices = Vec::new();
    match edit {
        LineEdit::Complete { on } => {
            let was_done = task.status == Status::Done;
            if !was_done {
                splices.push(status_splice(layout, 'x'));
            }
            match primary(layout, Kind::Date(DateField::Done)) {
                Some(item) if was_done && item_date(line, item).is_some() => {}
                Some(item) => splices.push(replace_value(line, item, &on.format())),
                None => {
                    let field = date_text(DateField::Done, *on, new_date_form(line, layout));
                    splices.push(insert(layout, BEFORE_DONE, field));
                }
            }
        }
        LineEdit::Reopen => {
            if task.status != Status::Open {
                splices.push(status_splice(layout, ' '));
            }
            for item in &layout.items {
                let goes = match item.kind {
                    Kind::Date(DateField::Done) => true,
                    Kind::Date(DateField::Cancelled) => task.status == Status::Cancelled,
                    _ => false,
                };
                if goes {
                    splices.push(removal(line, layout, item));
                }
            }
        }
        LineEdit::SetContent(text) => {
            let content = clean_content(text);
            if content.is_empty() {
                return Err(EditError::EmptyContent);
            }
            if content == task.content {
                return Ok(line.to_string());
            }
            // Dataview fields inside the old description are kept, after the new one.
            let mut replacement = content;
            for item in layout.items.iter().filter(|item| !item.trailing) {
                replacement.push(' ');
                replacement.push_str(&line[item.start..item.end]);
            }
            if layout.desc_start < layout.desc_end {
                splices.push(Splice { start: layout.desc_start, end: layout.desc_end, text: replacement });
            } else {
                let at = layout.body_start;
                splices.push(Splice { start: at, end: at, text: format!(" {replacement}") });
            }
        }
        LineEdit::SetDate { field, date } => {
            let kind = Kind::Date(*field);
            match date {
                Some(date) => match primary(layout, kind) {
                    Some(item) => splices.push(replace_value(line, item, &date.format())),
                    None => {
                        let text = date_text(*field, *date, new_date_form(line, layout));
                        splices.push(insert(layout, before_for(*field), text));
                    }
                },
                None => {
                    for item in layout.items.iter().filter(|item| item.kind == kind) {
                        splices.push(removal(line, layout, item));
                    }
                }
            }
        }
        LineEdit::SetPriority(priority) => match (priority.emoji(), primary(layout, Kind::Priority)) {
            (None, _) => {
                for item in layout.items.iter().filter(|item| item.kind == Kind::Priority) {
                    splices.push(removal(line, layout, item));
                }
            }
            (Some(emoji), Some(item)) => {
                let value = match item.form {
                    Form::Emoji => emoji.to_string(),
                    Form::Dataview { .. } => priority.word().to_string(),
                };
                splices.push(replace_value(line, item, &value));
            }
            (Some(emoji), None) => {
                let text = match new_priority_form(line, layout) {
                    Form::Emoji => emoji.to_string(),
                    Form::Dataview { open } => format!("{open}priority:: {}{}", priority.word(), closing(open)),
                };
                splices.push(insert(layout, BEFORE_OTHERS, text));
            }
        },
    }
    Ok(apply(line, splices))
}

/// The parts of a task line an edit may change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Status,
    Content,
    Date(DateField),
    Priority,
}

/// Whether the line read back says what the edit meant and nothing else changed.
fn verified(edit: &LineEdit, before: &TaskLine, after: &TaskLine) -> bool {
    match edit {
        LineEdit::Complete { .. } => {
            after.status == Status::Done
                && after.done.is_some()
                && unchanged(before, after, &[Part::Status, Part::Date(DateField::Done)])
        }
        LineEdit::Reopen => {
            after.status == Status::Open
                && after.done.is_none()
                && (before.status != Status::Cancelled || after.cancelled.is_none())
                && unchanged(
                    before,
                    after,
                    &[Part::Status, Part::Date(DateField::Done), Part::Date(DateField::Cancelled)],
                )
        }
        // New text may bring new fields with it (the user typed them), but
        // every field the line had must read as before.
        LineEdit::SetContent(_) => {
            after.status_char == before.status_char
                && DateField::ALL.iter().all(|&field| before.date(field).is_none() || before.date(field) == after.date(field))
                && (before.priority == Priority::Normal || before.priority == after.priority)
                && kept(&before.recurrence, &after.recurrence)
                && kept(&before.id_field, &after.id_field)
                && kept(&before.block_id, &after.block_id)
                && kept(&before.depends_on, &after.depends_on)
                && kept(&before.on_completion, &after.on_completion)
        }
        LineEdit::SetDate { field, date } => {
            after.date(*field).map(|field_date| field_date.date) == *date
                && unchanged(before, after, &[Part::Date(*field)])
        }
        LineEdit::SetPriority(priority) => after.priority == *priority && unchanged(before, after, &[Part::Priority]),
    }
}

fn kept(before: &Option<String>, after: &Option<String>) -> bool {
    before.is_none() || before == after
}

fn unchanged(before: &TaskLine, after: &TaskLine, except: &[Part]) -> bool {
    let free = |part| except.contains(&part);
    (free(Part::Status) || after.status_char == before.status_char)
        && (free(Part::Content) || (after.content == before.content && after.tags == before.tags))
        && DateField::ALL.iter().all(|&field| free(Part::Date(field)) || after.date(field) == before.date(field))
        && (free(Part::Priority) || after.priority == before.priority)
        && after.indent_width == before.indent_width
        && after.recurrence == before.recurrence
        && after.id_field == before.id_field
        && after.block_id == before.block_id
        && after.depends_on == before.depends_on
        && after.on_completion == before.on_completion
}

fn unsafe_edit() -> EditError {
    EditError::Unsupported(
        "Tickpane cannot make this change without changing more of the line than the change needs.".to_string(),
    )
}

fn unreadable(line: &str, item: &Item) -> String {
    let text = line[item.value_start..item.value_end].trim();
    format!("Tickpane cannot read the date “{text}” of this task.")
}

/// A task is one line: line breaks and the like become spaces.
fn clean_content(text: &str) -> String {
    text.chars()
        .map(|c| if matches!(c, '\r' | '\n' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}') { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

/// A label as a tag name: without `#` in front, spaces as dashes, and
/// without the characters that would end the tag.
fn clean_tag(label: &str) -> String {
    let label = label.trim().trim_start_matches('#');
    let mut name = String::new();
    for word in label.split_whitespace() {
        if !name.is_empty() {
            name.push('-');
        }
        name.extend(word.chars().filter(|&c| is_tag_char(c)));
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Date {
        Date::parse(text).unwrap_or_else(|| panic!("{text} is a date"))
    }

    fn task(line: &str) -> TaskLine {
        parse_task_line(line).unwrap_or_else(|| panic!("{line:?} is a task"))
    }

    fn emoji(text: &str) -> Option<FieldDate> {
        Some(FieldDate { date: d(text), form: Form::Emoji })
    }

    fn dataview(text: &str, open: char) -> Option<FieldDate> {
        Some(FieldDate { date: d(text), form: Form::Dataview { open } })
    }

    fn edit(line: &str, edits: &[LineEdit]) -> String {
        edit_line(line, edits).unwrap_or_else(|error| panic!("{line:?}: {error}"))
    }

    fn complete(line: &str) -> String {
        edit(line, &[LineEdit::Complete { on: d("2026-11-13") }])
    }

    fn set_date(line: &str, field: DateField, date: Option<&str>) -> String {
        edit(line, &[LineEdit::SetDate { field, date: date.map(d) }])
    }

    fn set_due(line: &str, date: Option<&str>) -> String {
        set_date(line, DateField::Due, date)
    }

    fn names(tags: &[&str]) -> Vec<String> {
        tags.iter().map(|tag| tag.to_string()).collect()
    }

    // --- Reading the checkbox and the list item ---------------------------

    #[test]
    fn reads_a_plain_task() {
        let task = task("- [ ] Buy milk");
        assert_eq!(task.status, Status::Open);
        assert_eq!(task.status_char, ' ');
        assert_eq!(task.indent_width, 0);
        assert_eq!(task.content, "Buy milk");
        assert!(task.tags.is_empty());
        assert_eq!(task.priority, Priority::Normal);
        for field in DateField::ALL {
            assert_eq!(task.date(field), None);
        }
        assert_eq!((task.recurrence, task.id_field, task.block_id), (None, None, None));
        assert_eq!((task.depends_on, task.on_completion), (None, None));
    }

    #[test]
    fn reads_every_status_character() {
        for (c, status) in [
            (' ', Status::Open),
            ('x', Status::Done),
            ('X', Status::Done),
            ('-', Status::Cancelled),
            ('/', Status::Open),
            ('>', Status::Open),
            ('!', Status::Open),
            ('?', Status::Open),
            ('✓', Status::Open),
            ('ă', Status::Open),
            ('🔥', Status::Open),
        ] {
            let task = task(&format!("- [{c}] Task"));
            assert_eq!((task.status, task.status_char, task.content.as_str()), (status, c, "Task"), "{c:?}");
        }
    }

    #[test]
    fn reads_every_list_marker() {
        for line in ["- [ ] Task", "* [ ] Task", "+ [ ] Task", "1. [ ] Task", "12) [ ] Task", "007. [ ] Task", "-  [ ] Task"] {
            assert_eq!(task(line).content, "Task", "{line:?}");
        }
    }

    #[test]
    fn knows_what_is_not_a_task() {
        for line in [
            "",
            "Buy milk",
            "-",
            "- ",
            "- [",
            "- [ ",
            "-[ ] x",
            "- [] x",
            "- []",
            "- [ab] x",
            "- [ ]x",
            "- [x]x",
            "[ ] x",
            "1 [ ] x",
            "1.[ ] x",
            "a. [ ] x",
            "- ( ) x",
            "-\t[ ] x",
            "# - [ ] x",
            "\\- [ ] x",
            "- [❤\u{FE0F}] two code points",
            "- [ ]\u{A0}no-break space",
            "> quote",
            "    ",
            "\u{FEFF}",
        ] {
            assert_eq!(parse_task_line(line), None, "{line:?}");
        }
    }

    #[test]
    fn a_checkbox_alone_is_a_task_without_a_name() {
        for line in ["- [ ]", "- [ ] ", "- [ ]   ", "- [ ]\t", "- [x]"] {
            assert_eq!(task(line).content, "", "{line:?}");
        }
        assert_eq!(task("- [x]").status, Status::Done);
    }

    #[test]
    fn counts_indentation_as_markdown_does() {
        for (line, width) in [
            ("- [ ] a", 0),
            ("  - [ ] a", 2),
            ("    - [ ] a", 4),
            ("\t- [ ] a", 4),
            ("\t\t- [ ] a", 8),
            (" \t- [ ] a", 4),
            ("   \t- [ ] a", 4),
            ("    \t- [ ] a", 8),
            ("> - [ ] a", 2),
            (">> - [ ] a", 3),
            ("> > - [ ] a", 4),
            (">\t- [ ] a", 4),
            ("> >   - [ ] a", 6),
            ("\u{FEFF}- [ ] a", 0),
            ("\u{FEFF}  - [ ] a", 2),
        ] {
            let task = task(line);
            assert_eq!((task.indent_width, task.content.as_str()), (width, "a"), "{line:?}");
            assert_eq!(list_indent(line), Some(width), "{line:?}");
            assert_eq!(after_marker(line), " [ ] a", "{line:?}");
        }
        assert_eq!((after_marker("\t12) [ ] a - b"), after_marker("  a - b")), (" [ ] a - b", "  a - b"));
    }

    // --- Reading the fields ------------------------------------------------

    #[test]
    fn reads_each_date_field_and_its_other_spellings() {
        for (field_text, field) in [
            ("📅 2026-11-14", DateField::Due),
            ("📆 2026-11-14", DateField::Due),
            ("🗓 2026-11-14", DateField::Due),
            ("⏳ 2026-11-14", DateField::Scheduled),
            ("⌛ 2026-11-14", DateField::Scheduled),
            ("🛫 2026-11-14", DateField::Start),
            ("✅ 2026-11-14", DateField::Done),
            ("➕ 2026-11-14", DateField::Created),
            ("❌ 2026-11-14", DateField::Cancelled),
        ] {
            let task = task(&format!("- [ ] a {field_text}"));
            assert_eq!(task.content, "a", "{field_text}");
            for other in DateField::ALL {
                let expected = if other == field { emoji("2026-11-14") } else { None };
                assert_eq!(task.date(other), expected, "{field_text} {other:?}");
            }
        }
    }

    #[test]
    fn reads_every_field_in_the_plugins_order() {
        let task = task(
            "- [ ] Do it 🆔 abc123 ⛔ def456,ghi 🔺 🔁 every day when done 🏁 delete ➕ 2026-11-01 \
             🛫 2026-11-10 ⏳ 2026-11-12 📅 2026-11-14 ❌ 2026-11-15 ✅ 2026-11-16 ^blk-1",
        );
        assert_eq!(task.content, "Do it");
        assert_eq!(task.id_field.as_deref(), Some("abc123"));
        assert_eq!(task.depends_on.as_deref(), Some("def456,ghi"));
        assert_eq!(task.priority, Priority::Highest);
        assert_eq!(task.recurrence.as_deref(), Some("every day when done"));
        assert_eq!(task.on_completion.as_deref(), Some("delete"));
        assert_eq!(task.created, emoji("2026-11-01"));
        assert_eq!(task.start, emoji("2026-11-10"));
        assert_eq!(task.scheduled, emoji("2026-11-12"));
        assert_eq!(task.due, emoji("2026-11-14"));
        assert_eq!(task.cancelled, emoji("2026-11-15"));
        assert_eq!(task.done, emoji("2026-11-16"));
        assert_eq!(task.block_id.as_deref(), Some("blk-1"));
    }

    #[test]
    fn reads_fields_in_any_order_and_without_spaces() {
        let one = task("- [ ] Buy milk📅2026-11-14⏫");
        assert_eq!((one.content.as_str(), one.due, one.priority), ("Buy milk", emoji("2026-11-14"), Priority::High));
        let two = task("- [ ] Buy milk ✅ 2026-11-13 🔽 ⏳ 2026-11-12");
        assert_eq!((two.done, two.scheduled, two.priority), (emoji("2026-11-13"), emoji("2026-11-12"), Priority::Low));
        assert_eq!(task("- [ ] Buy milk 📅   2026-11-14").due, emoji("2026-11-14"));
        assert_eq!(task("- [ ] a ⏬").priority, Priority::Lowest);
        assert_eq!(task("- [ ] a 🔼").priority, Priority::Medium);
    }

    #[test]
    fn reads_emoji_with_a_variation_selector() {
        let one = task("- [ ] a 📅\u{FE0F} 2026-11-14 ⏫\u{FE0F} ✅\u{FE0F} 2026-11-13");
        assert_eq!((one.content.as_str(), one.due, one.priority), ("a", emoji("2026-11-14"), Priority::High));
        assert_eq!(one.done, emoji("2026-11-13"));
        assert_eq!(task("- [ ] a 🔁\u{FE0F} every day").recurrence.as_deref(), Some("every day"));
        assert_eq!(task("- [ ] a 🆔\u{FE0F} x1").id_field.as_deref(), Some("x1"));
    }

    #[test]
    fn a_field_with_text_after_it_is_part_of_the_description() {
        let one = task("- [ ] Buy 📅 2026-11-14 milk");
        assert_eq!((one.content.as_str(), one.due), ("Buy 📅 2026-11-14 milk", None));
        let two = task("- [ ] Call 🔼 Ana");
        assert_eq!((two.content.as_str(), two.priority), ("Call 🔼 Ana", Priority::Normal));
    }

    #[test]
    fn an_impossible_date_is_a_field_without_a_date() {
        let one = task("- [ ] Pay 📅 2026-02-30");
        assert_eq!((one.content.as_str(), one.due), ("Pay", None));
        assert_eq!(task("- [ ] Pay 📅 tomorrow").content, "Pay 📅 tomorrow");
        assert_eq!(task("- [ ] Pay 📅 2026-1-5").content, "Pay 📅 2026-1-5");
    }

    #[test]
    fn the_leftmost_of_two_fields_counts_as_in_the_plugin() {
        assert_eq!(task("- [ ] a 📅 2026-11-14 📅 2026-12-01").due, emoji("2026-11-14"));
        assert_eq!(task("- [ ] a 🔼 ⏫").priority, Priority::Medium);
        // An emoji field counts before a Dataview one.
        assert_eq!(task("- [ ] a [due:: 2026-11-20] 📅 2026-11-14").due, emoji("2026-11-14"));
    }

    #[test]
    fn tags_among_the_fields_leave_the_description_and_tags_inside_it_stay() {
        let cases: [(&str, &str, &[&str]); 6] = [
            ("- [ ] Buy milk #shop", "Buy milk", &["shop"]),
            ("- [ ] Buy #milk now", "Buy #milk now", &["milk"]),
            ("- [ ] #task Buy milk #shop 📅 2026-11-14 #home", "#task Buy milk", &["task", "shop", "home"]),
            ("- [ ] Buy #milk #shop", "Buy", &["milk", "shop"]),
            ("- [ ] #shop", "", &["shop"]),
            ("- [ ] #Shop and #shop #SHOP", "#Shop and", &["Shop"]),
        ];
        for (line, content, tags) in cases {
            let task = task(line);
            assert_eq!(task.content, content, "{line:?}");
            assert_eq!(task.tags, tags, "{line:?}");
        }
    }

    #[test]
    fn reads_tags_as_obsidian_does() {
        let cases: [(&str, &[&str]); 12] = [
            ("- [ ] Learn C# today", &[]),
            ("- [ ] Mail a@b.com", &[]),
            ("- [ ] Fix issue #123", &[]),
            ("- [ ] Buy #milk.", &["milk"]),
            ("- [ ] (#milk) x", &[]),
            ("- [ ] Plan #area/home and #a-b_c #ăîș", &["area/home", "a-b_c", "ăîș"]),
            ("- [ ] Use `#notatag` here #real", &["real"]),
            ("- [ ] Use ` #code` and #y", &["y"]),
            ("- [ ] Word#notatag", &[]),
            ("- [ ] #tag🔥", &["tag🔥"]),
            ("- [ ] ## not a tag", &[]),
            ("- [ ] #y2026 #2026", &["y2026"]),
        ];
        for (line, tags) in cases {
            assert_eq!(task(line).tags, tags, "{line:?}");
        }
        assert_eq!(task("- [ ] Fix #123 📅 2026-11-14").content, "Fix #123");
        assert_eq!(task("- [ ] Plan #area/home and #a-b_c #ăîș").content, "Plan #area/home and");
        assert_eq!(task("- [ ] #y2026 #2026").content, "#y2026 #2026");
    }

    #[test]
    fn reads_dataview_fields_anywhere() {
        let cases = [
            ("- [ ] Buy milk [due:: 2026-11-14]", "Buy milk", dataview("2026-11-14", '[')),
            ("- [ ] Buy milk (due:: 2026-11-14)", "Buy milk", dataview("2026-11-14", '(')),
            ("- [ ] Buy [Due:: 2026-11-14] milk", "Buy milk", dataview("2026-11-14", '[')),
            ("- [ ] Buy [due::2026-11-14]", "Buy", dataview("2026-11-14", '[')),
            ("- [ ] Buy [ due :: 2026-11-14 ]", "Buy", dataview("2026-11-14", '[')),
            ("- [ ] Buy [due:: 2026-11-14T10:00]", "Buy", dataview("2026-11-14", '[')),
            ("- [ ] Buy [due:: 2026-11-14 10:00]", "Buy", dataview("2026-11-14", '[')),
            ("- [ ] Buy [due:: not-a-date]", "Buy", None),
            ("- [ ] Buy [due::]", "Buy", None),
            ("- [ ] Buy [foo:: bar]", "Buy [foo:: bar]", None),
            ("- [ ] Buy [due:: 2026-11-14", "Buy [due:: 2026-11-14", None),
            ("- [ ] Buy (due:: 2026-11-14]", "Buy (due:: 2026-11-14]", None),
            ("- [ ] Buy [due:: [[2026-11-14]]]", "Buy [due:: [[2026-11-14]]]", None),
            ("- [ ] Call[due:: 2026-11-14]Ana", "Call Ana", dataview("2026-11-14", '[')),
            ("- [ ] [due:: 2026-11-14] Call", "Call", dataview("2026-11-14", '[')),
        ];
        for (line, content, due) in cases {
            let task = task(line);
            assert_eq!((task.content.as_str(), task.due), (content, due), "{line:?}");
        }
        let all = task(
            "- [ ] a [scheduled:: 2026-11-01] [start:: 2026-11-02] [completion:: 2026-11-03] \
             [created:: 2026-11-04] [cancelled:: 2026-11-05] [priority:: high] [repeat:: every week] \
             [id:: abc] [dependsOn:: x1] [onCompletion:: keep]",
        );
        assert_eq!(all.content, "a");
        assert_eq!(all.scheduled, dataview("2026-11-01", '['));
        assert_eq!(all.start, dataview("2026-11-02", '['));
        assert_eq!(all.done, dataview("2026-11-03", '['));
        assert_eq!(all.created, dataview("2026-11-04", '['));
        assert_eq!(all.cancelled, dataview("2026-11-05", '['));
        assert_eq!(all.priority, Priority::High);
        assert_eq!(all.recurrence.as_deref(), Some("every week"));
        assert_eq!(all.id_field.as_deref(), Some("abc"));
        assert_eq!(all.depends_on.as_deref(), Some("x1"));
        assert_eq!(all.on_completion.as_deref(), Some("keep"));
        assert_eq!(task("- [ ] a [priority:: nonsense]").priority, Priority::Normal);
    }

    #[test]
    fn reads_a_block_id_only_at_the_very_end() {
        let one = task("- [ ] Do it ^abc-1");
        assert_eq!((one.content.as_str(), one.block_id.as_deref()), ("Do it", Some("abc-1")));
        let two = task("- [ ] Do it 📅 2026-11-14 ^abc  ");
        assert_eq!((two.due, two.block_id.as_deref()), (emoji("2026-11-14"), Some("abc")));
        let three = task("- [ ] Do it ^abc 📅 2026-11-14");
        assert_eq!((three.content.as_str(), three.block_id, three.due), ("Do it ^abc", None, emoji("2026-11-14")));
        assert_eq!(task("- [ ] Do it^abc").block_id, None);
        assert_eq!(task("- [ ] Do it ^ab_c").content, "Do it ^ab_c");
        let four = task("- [ ] ^abc");
        assert_eq!((four.content.as_str(), four.block_id.as_deref()), ("", Some("abc")));
    }

    #[test]
    fn reads_the_rule_after_the_repeat_emoji() {
        let one = task("- [ ] Water plants 🔁 every week on Monday when done 📅 2026-11-16");
        assert_eq!(one.recurrence.as_deref(), Some("every week on Monday when done"));
        assert_eq!(one.content, "Water plants");
        assert_eq!(task("- [ ] x 🔁every day").recurrence.as_deref(), Some("every day"));
        let two = task("- [ ] x 🔁 every day #garden");
        assert_eq!((two.recurrence.as_deref(), two.tags), (Some("every day"), names(&["garden"])));
        let three = task("- [ ] x 🔁 în fiecare zi");
        assert_eq!((three.recurrence, three.content.as_str()), (None, "x 🔁 în fiecare zi"));
        assert_eq!(task("- [ ] x 🔁").recurrence, None);
    }

    #[test]
    fn keys_tell_tasks_apart() {
        assert_eq!(identity_key(&task("- [ ] Buy 🆔 abc ^blk")), "abc");
        assert_eq!(identity_key(&task("- [ ] Buy ^blk")), "blk");
        assert_eq!(identity_key(&task("- [ ]   Buy   Milk\tNOW  #shop")), "buy milk now");
        assert_eq!(identity_key(&task("- [x] Plătește CHIRIA 📅 2026-11-30")), "plătește chiria");
        assert_eq!(identity_key(&task("- [ ]")), "");
    }

    // --- Headings, list items and fences -----------------------------------

    #[test]
    fn reads_atx_headings() {
        for (line, expected) in [
            ("# Title", Some((1, "Title"))),
            ("###### Six", Some((6, "Six"))),
            ("## Tasks ##", Some((2, "Tasks"))),
            ("## Tasks #", Some((2, "Tasks"))),
            ("## C#", Some((2, "C#"))),
            ("## #", Some((2, ""))),
            ("#", Some((1, ""))),
            ("##", Some((2, ""))),
            ("   ## Indented", Some((2, "Indented"))),
            ("##\tTab", Some((2, "Tab"))),
            ("## Zile de lucru ăîș 🗓", Some((2, "Zile de lucru ăîș 🗓"))),
            ("\u{FEFF}# First line", Some((1, "First line"))),
            ("####### Seven", None),
            ("#tag", None),
            ("    ## Code", None),
            ("\t## Code", None),
            ("- # Not a heading", None),
            ("Text # not", None),
            ("", None),
        ] {
            let expected = expected.map(|(level, text): (u8, &str)| (level, text.to_string()));
            assert_eq!(heading(line), expected, "{line:?}");
        }
    }

    #[test]
    fn reads_list_items_that_are_not_tasks() {
        for (line, expected) in [
            ("- item", Some(0)),
            ("* item", Some(0)),
            ("+ item", Some(0)),
            ("1. item", Some(0)),
            ("10) item", Some(0)),
            ("  - item", Some(2)),
            ("\t- item", Some(4)),
            ("> - item", Some(2)),
            ("-", Some(0)),
            ("- ", Some(0)),
            ("-\titem", Some(0)),
            ("- [ ] task", Some(0)),
            ("    - [x] task", Some(4)),
            ("---", None),
            ("- - -", None),
            ("* * *", None),
            ("***", None),
            ("-item", None),
            ("1.item", None),
            ("Text", None),
            ("", None),
            ("#", None),
        ] {
            assert_eq!(list_indent(line), expected, "{line:?}");
        }
    }

    #[test]
    fn reads_code_fences() {
        for (line, expected) in [
            ("```", Some(('`', 3, false))),
            ("````", Some(('`', 4, false))),
            ("```rust", Some(('`', 3, true))),
            ("~~~", Some(('~', 3, false))),
            ("~~~ text ` here", Some(('~', 3, true))),
            ("   ```", Some(('`', 3, false))),
            ("```   ", Some(('`', 3, false))),
            ("\u{FEFF}```", Some(('`', 3, false))),
            ("    ```", None),
            ("``", None),
            ("```inline``` code", None),
            ("text ```", None),
            ("", None),
        ] {
            let expected = expected.map(|(marker, length, info)| Fence { marker, length, info });
            assert_eq!(fence(line), expected, "{line:?}");
            assert_eq!(is_fence(line), expected.is_some(), "{line:?}");
        }
        let open = fence("````js").unwrap();
        assert!(fence("````").unwrap().closes(&open));
        assert!(fence("`````").unwrap().closes(&open));
        assert!(!fence("```").unwrap().closes(&open));
        assert!(!fence("~~~~").unwrap().closes(&open));
        assert!(!fence("````js").unwrap().closes(&open));
    }

    // --- Completing and reopening -------------------------------------------

    #[test]
    fn completing_ticks_the_box_and_adds_the_done_date() {
        for (line, expected) in [
            ("- [ ] Buy milk", "- [x] Buy milk ✅ 2026-11-13"),
            (
                "- [ ] Buy milk #shop 🔼 📅 2026-11-14 ^abc",
                "- [x] Buy milk #shop 🔼 📅 2026-11-14 ✅ 2026-11-13 ^abc",
            ),
            ("- [ ] Buy milk 📅 2026-11-14  \t", "- [x] Buy milk 📅 2026-11-14 ✅ 2026-11-13  \t"),
            ("- [ ] Buy #shop", "- [x] Buy #shop ✅ 2026-11-13"),
            ("- [ ] Fix #123", "- [x] Fix #123 ✅ 2026-11-13"),
            ("- [ ] Water 🔁 every day", "- [x] Water 🔁 every day ✅ 2026-11-13"),
            ("- [ ] Pay 🆔 p1 ⛔ q2", "- [x] Pay 🆔 p1 ⛔ q2 ✅ 2026-11-13"),
            ("\t> 3) [ ] Pay rent 📅 2026-11-30", "\t> 3) [x] Pay rent 📅 2026-11-30 ✅ 2026-11-13"),
            ("-   [ ]   Spaced   out   ", "-   [x]   Spaced   out ✅ 2026-11-13   "),
            ("- [ ]", "- [x] ✅ 2026-11-13"),
            ("- [ ] ", "- [x] ✅ 2026-11-13 "),
            ("- [/] In progress", "- [x] In progress ✅ 2026-11-13"),
            ("- [✓] Odd status", "- [x] Odd status ✅ 2026-11-13"),
            ("- [-] Was cancelled ❌ 2026-11-10", "- [x] Was cancelled ❌ 2026-11-10 ✅ 2026-11-13"),
            ("- [ ] Stale ✅ 2026-11-01", "- [x] Stale ✅ 2026-11-13"),
            ("- [X] Done without a date", "- [X] Done without a date ✅ 2026-11-13"),
            ("- [ ] Plătește chiria 🏠 ⏫", "- [x] Plătește chiria 🏠 ⏫ ✅ 2026-11-13"),
            ("- [ ] e\u{301}cole 🔼\u{FE0F}", "- [x] e\u{301}cole 🔼\u{FE0F} ✅ 2026-11-13"),
        ] {
            assert_eq!(complete(line), expected, "{line:?}");
        }
    }

    #[test]
    fn completing_a_done_task_changes_nothing() {
        for line in ["- [x] Buy ✅ 2026-11-01", "- [X] Buy [completion:: 2026-11-01]"] {
            assert_eq!(complete(line), line);
        }
    }

    #[test]
    fn completing_a_dataview_line_writes_a_dataview_date() {
        for (line, expected) in [
            ("- [ ] Buy [due:: 2026-11-14]", "- [x] Buy [due:: 2026-11-14] [completion:: 2026-11-13]"),
            ("- [ ] Buy (due:: 2026-11-14)", "- [x] Buy (due:: 2026-11-14) (completion:: 2026-11-13)"),
            ("- [ ] Call [due:: 2026-11-14] Ana", "- [x] Call [due:: 2026-11-14] Ana [completion:: 2026-11-13]"),
            ("- [ ] Buy [completion:: 2026-11-01]", "- [x] Buy [completion:: 2026-11-13]"),
            // Emoji dates on the line: the done date is an emoji too.
            ("- [ ] x [due:: 2026-11-14] ⏳ 2026-11-12", "- [x] x [due:: 2026-11-14] ⏳ 2026-11-12 ✅ 2026-11-13"),
            // No Dataview dates: an emoji.
            ("- [ ] x [priority:: high]", "- [x] x [priority:: high] ✅ 2026-11-13"),
        ] {
            assert_eq!(complete(line), expected, "{line:?}");
        }
    }

    #[test]
    fn reopening_clears_the_box_and_the_done_date() {
        for (line, expected) in [
            ("- [x] Buy milk 📅 2026-11-14 ✅ 2026-11-13", "- [ ] Buy milk 📅 2026-11-14"),
            ("- [x] Buy ✅ 2026-11-13 ^abc", "- [ ] Buy ^abc"),
            ("- [x] Buy [completion:: 2026-11-13]", "- [ ] Buy"),
            ("- [x] Buy (completion:: 2026-11-13) more", "- [ ] Buy more"),
            ("- [-] Buy ❌ 2026-11-13", "- [ ] Buy"),
            ("- [x] Buy ❌ 2026-11-12 ✅ 2026-11-13", "- [ ] Buy ❌ 2026-11-12"),
            ("- [x] Buy ✅ 2026-11-13  ", "- [ ] Buy  "),
            ("- [X] Buy ✅\u{FE0F} 2026-11-13 #shop", "- [ ] Buy #shop"),
            ("- [x] ✅ 2026-11-13", "- [ ] "),
            ("- [x] ✅ 2026-11-13 ✅ 2026-11-14", "- [ ] "),
            ("- [x] Buy", "- [ ] Buy"),
            ("- [ ] Buy", "- [ ] Buy"),
            ("- [/] Buy", "- [/] Buy"),
        ] {
            assert_eq!(edit(line, &[LineEdit::Reopen]), expected, "{line:?}");
        }
    }

    // --- Changing the description -------------------------------------------

    #[test]
    fn new_text_replaces_only_the_description() {
        let set = |line: &str, text: &str| edit(line, &[LineEdit::SetContent(text.to_string())]);
        for (line, text, expected) in [
            ("- [ ] Buy milk #shop 🔼 📅 2026-11-14", "Buy oat milk", "- [ ] Buy oat milk #shop 🔼 📅 2026-11-14"),
            ("- [ ] Buy milk #shop 🔼 📅 2026-11-14", "Buy #oat milk", "- [ ] Buy #oat milk #shop 🔼 📅 2026-11-14"),
            ("- [ ] Plătește chiria 📅 2026-11-30", "Plătește întreținerea 🏠", "- [ ] Plătește întreținerea 🏠 📅 2026-11-30"),
            ("-   [ ]   Buy milk   📅 2026-11-14  ", "  Oats  ", "-   [ ]   Oats   📅 2026-11-14  "),
            ("- [ ] Old", "Line one\nline two\r\n", "- [ ] Line one line two"),
            ("- [ ] 📅 2026-11-14", "Pay", "- [ ] Pay 📅 2026-11-14"),
            ("- [ ]", "Pay", "- [ ] Pay"),
            ("- [ ]   ", "Pay", "- [ ] Pay   "),
            ("- [ ] ^abc", "Pay", "- [ ] Pay ^abc"),
            ("- [ ] Call [due:: 2026-11-14] Ana", "Call Maria", "- [ ] Call Maria [due:: 2026-11-14]"),
            ("- [ ] Buy", "Buy 🔼", "- [ ] Buy 🔼"),
            ("- [ ] Buy milk #shop", "Buy oat milk #urgent", "- [ ] Buy oat milk #urgent #shop"),
            ("> - [x] Done thing ✅ 2026-11-13", "Done other thing", "> - [x] Done other thing ✅ 2026-11-13"),
        ] {
            assert_eq!(set(line, text), expected, "{line:?} {text:?}");
        }
        // The same text, however it is spaced in the note, changes nothing.
        assert_eq!(set("- [ ]  Buy milk  📅 2026-11-14", "Buy milk"), "- [ ]  Buy milk  📅 2026-11-14");
    }

    #[test]
    fn new_text_must_have_a_name_and_must_not_change_the_fields() {
        let set = |line: &str, text: &str| edit_line(line, &[LineEdit::SetContent(text.to_string())]);
        for text in ["", "   ", "\n", "\r\n\t"] {
            assert_eq!(set("- [ ] Buy", text), Err(EditError::EmptyContent), "{text:?}");
        }
        assert!(matches!(set("- [ ] Buy 📅 2026-11-14", "Buy 📅 2026-12-01"), Err(EditError::Unsupported(_))));
        assert!(matches!(set("- [ ] Buy 🔼", "Buy ⏫"), Err(EditError::Unsupported(_))));
        assert_eq!(set("Buy milk", "x"), Err(EditError::NotATask));
    }

    // --- Dates ------------------------------------------------------------------

    #[test]
    fn a_date_is_changed_in_place_in_its_own_form() {
        for (line, expected) in [
            ("- [ ] Buy 📅 2026-11-14 🔼", "- [ ] Buy 📅 2026-11-20 🔼"),
            ("- [ ] Buy 📆 2026-11-14", "- [ ] Buy 📆 2026-11-20"),
            ("- [ ] Buy 🗓\u{FE0F} 2026-11-14", "- [ ] Buy 🗓\u{FE0F} 2026-11-20"),
            ("- [ ] Buy 📅\u{FE0F} 2026-11-14", "- [ ] Buy 📅\u{FE0F} 2026-11-20"),
            ("- [ ] Buy📅2026-11-14", "- [ ] Buy📅2026-11-20"),
            ("- [ ] Buy 📅    2026-11-14", "- [ ] Buy 📅    2026-11-20"),
            ("- [ ] Pay 📅 2026-02-30", "- [ ] Pay 📅 2026-11-20"),
            ("- [ ] a 📅 2026-11-14 📅 2026-12-01", "- [ ] a 📅 2026-11-20 📅 2026-12-01"),
            ("- [ ] Buy [due:: 2026-11-14]", "- [ ] Buy [due:: 2026-11-20]"),
            ("- [ ] Buy (due:: 2026-11-14T10:00)", "- [ ] Buy (due:: 2026-11-20T10:00)"),
            ("- [ ] Buy [due:: not-a-date]", "- [ ] Buy [due:: 2026-11-20]"),
            ("- [ ] Buy [due::]", "- [ ] Buy [due:: 2026-11-20]"),
            ("- [ ] Buy [due:: ]", "- [ ] Buy [due:: 2026-11-20]"),
            ("- [ ] Call [DUE:: 2026-11-14] Ana", "- [ ] Call [DUE:: 2026-11-20] Ana"),
        ] {
            assert_eq!(set_due(line, Some("2026-11-20")), expected, "{line:?}");
        }
    }

    #[test]
    fn a_new_date_joins_the_fields_before_the_done_ones() {
        for (line, field, expected) in [
            ("- [ ] Buy milk", DateField::Due, "- [ ] Buy milk 📅 2026-11-20"),
            ("- [ ] Buy #shop", DateField::Due, "- [ ] Buy #shop 📅 2026-11-20"),
            ("- [ ] Buy  ", DateField::Due, "- [ ] Buy 📅 2026-11-20  "),
            ("- [ ]", DateField::Due, "- [ ] 📅 2026-11-20"),
            ("- [ ] Buy 📅 2026-11-14", DateField::Scheduled, "- [ ] Buy 📅 2026-11-14 ⏳ 2026-11-20"),
            (
                "- [ ] Buy 🔼 🆔 a1 ⛔ b2 ❌ 2026-11-12 ✅ 2026-11-13 ^blk",
                DateField::Scheduled,
                "- [ ] Buy 🔼 ⏳ 2026-11-20 🆔 a1 ⛔ b2 ❌ 2026-11-12 ✅ 2026-11-13 ^blk",
            ),
            ("- [ ] Buy ^blk", DateField::Start, "- [ ] Buy 🛫 2026-11-20 ^blk"),
            ("- [x] Buy ❌ 2026-11-12 ^blk", DateField::Done, "- [x] Buy ❌ 2026-11-12 ✅ 2026-11-20 ^blk"),
            (
                "- [-] Buy 📅 2026-11-14 ✅ 2026-11-13",
                DateField::Cancelled,
                "- [-] Buy 📅 2026-11-14 ❌ 2026-11-20 ✅ 2026-11-13",
            ),
            ("- [ ] Buy [scheduled:: 2026-11-14]", DateField::Due, "- [ ] Buy [scheduled:: 2026-11-14] [due:: 2026-11-20]"),
            ("- [ ] Buy (start:: 2026-11-14)", DateField::Created, "- [ ] Buy (start:: 2026-11-14) (created:: 2026-11-20)"),
            (
                "- [ ] Mixed [due:: 2026-11-14] ⏳ 2026-11-12",
                DateField::Start,
                "- [ ] Mixed [due:: 2026-11-14] ⏳ 2026-11-12 🛫 2026-11-20",
            ),
        ] {
            assert_eq!(set_date(line, field, Some("2026-11-20")), expected, "{line:?}");
        }
    }

    #[test]
    fn removing_a_date_takes_one_space_with_it() {
        for (line, expected) in [
            ("- [ ] Buy 📅 2026-11-14 🔼", "- [ ] Buy 🔼"),
            ("- [ ] Buy 🔼 📅 2026-11-14", "- [ ] Buy 🔼"),
            ("- [ ] Buy 📅 2026-11-14  ", "- [ ] Buy  "),
            ("- [ ] Buy📅2026-11-14🔼", "- [ ] Buy 🔼"),
            ("- [ ] Buy 📅2026-11-14🔼", "- [ ] Buy 🔼"),
            ("- [ ] 📅 2026-11-14 🔼", "- [ ] 🔼"),
            ("- [ ] 📅 2026-11-14", "- [ ] "),
            ("- [ ] a 📅 2026-11-14 📅 2026-12-01", "- [ ] a"),
            ("- [ ] Pay 📅 2026-02-30", "- [ ] Pay"),
            ("- [ ] Buy [due:: 2026-11-14]", "- [ ] Buy"),
            ("- [ ] Call [due:: 2026-11-14] Ana", "- [ ] Call Ana"),
            ("- [ ] [due:: 2026-11-14] Call", "- [ ] Call"),
            ("- [ ] Call[due:: 2026-11-14]Ana", "- [ ] Call Ana"),
            ("- [ ] Buy 📅 2026-11-14 ^abc", "- [ ] Buy ^abc"),
            ("- [ ] Buy", "- [ ] Buy"),
        ] {
            assert_eq!(set_due(line, None), expected, "{line:?}");
        }
    }

    // --- Priorities -------------------------------------------------------------

    #[test]
    fn sets_the_priority_with_the_fewest_changes() {
        let set = |line: &str, priority| edit(line, &[LineEdit::SetPriority(priority)]);
        for (line, priority, expected) in [
            ("- [ ] Buy 📅 2026-11-14", Priority::High, "- [ ] Buy 📅 2026-11-14 ⏫"),
            ("- [ ] Buy", Priority::Medium, "- [ ] Buy 🔼"),
            ("- [ ] Buy ✅ 2026-11-13", Priority::Medium, "- [ ] Buy 🔼 ✅ 2026-11-13"),
            ("- [ ] Buy 🔼 📅 2026-11-14", Priority::Highest, "- [ ] Buy 🔺 📅 2026-11-14"),
            ("- [ ] Buy ⏫\u{FE0F}", Priority::Highest, "- [ ] Buy 🔺\u{FE0F}"),
            ("- [ ] Buy🔼", Priority::Low, "- [ ] Buy🔽"),
            ("- [ ] Buy 🔼 📅 2026-11-14", Priority::Normal, "- [ ] Buy 📅 2026-11-14"),
            ("- [ ] Buy 🔽", Priority::Normal, "- [ ] Buy"),
            ("- [ ] Buy 🔼 ⏫", Priority::Normal, "- [ ] Buy"),
            ("- [ ] Buy", Priority::Normal, "- [ ] Buy"),
            ("- [ ] Buy [priority:: low]", Priority::High, "- [ ] Buy [priority:: high]"),
            ("- [ ] Buy [due:: 2026-11-14]", Priority::High, "- [ ] Buy [due:: 2026-11-14] [priority:: high]"),
            ("- [ ] Buy (priority:: high) now", Priority::Normal, "- [ ] Buy now"),
        ] {
            assert_eq!(set(line, priority), expected, "{line:?} {priority:?}");
        }
    }

    #[test]
    fn maps_levels_as_the_widget_shows_them() {
        assert_eq!(Priority::Highest.level(), 4);
        assert_eq!(Priority::High.level(), 3);
        assert_eq!(Priority::Medium.level(), 2);
        for priority in [Priority::Normal, Priority::Low, Priority::Lowest] {
            assert_eq!(priority.level(), 1);
        }
        assert_eq!(Priority::for_level(4, Priority::Normal), Priority::Highest);
        assert_eq!(Priority::for_level(9, Priority::Normal), Priority::Highest);
        assert_eq!(Priority::for_level(3, Priority::Low), Priority::High);
        assert_eq!(Priority::for_level(2, Priority::Highest), Priority::Medium);
        assert_eq!(Priority::for_level(1, Priority::Highest), Priority::Normal);
        assert_eq!(Priority::for_level(1, Priority::Low), Priority::Low);
        assert_eq!(Priority::for_level(1, Priority::Lowest), Priority::Lowest);
        assert_eq!(Priority::for_level(0, Priority::Normal), Priority::Normal);
    }

    // --- Several edits, errors ---------------------------------------------------

    #[test]
    fn makes_several_edits_in_turn() {
        let line = "- [ ] Buy milk #shop";
        let edits = [
            LineEdit::SetContent("Buy oat milk".to_string()),
            LineEdit::SetDate { field: DateField::Due, date: Some(d("2026-11-20")) },
            LineEdit::SetPriority(Priority::Medium),
        ];
        assert_eq!(edit(line, &edits), "- [ ] Buy oat milk #shop 📅 2026-11-20 🔼");
        let done = edit(line, &[LineEdit::Complete { on: d("2026-11-13") }, LineEdit::Reopen]);
        assert_eq!(done, line);
        assert_eq!(edit(line, &[]), line);
    }

    #[test]
    fn says_what_went_wrong() {
        assert_eq!(edit_line("Buy milk", &[LineEdit::Reopen]), Err(EditError::NotATask));
        assert_eq!(edit_line("", &[]), Err(EditError::NotATask));
        assert_eq!(EditError::NotATask.to_string(), "This line is not a task.");
        assert_eq!(EditError::EmptyContent.to_string(), "A task needs a name.");
        assert_eq!(EditError::Unsupported("Why.".to_string()).to_string(), "Why.");
    }

    // --- New lines ----------------------------------------------------------------

    #[test]
    fn writes_new_task_lines() {
        for (content, due, priority, labels, expected) in [
            ("Buy milk", None, Priority::Normal, names(&[]), "- [ ] Buy milk"),
            ("Buy milk", Some("2026-11-14"), Priority::Medium, names(&["shop"]), "- [ ] Buy milk #shop 🔼 📅 2026-11-14"),
            ("Buy #milk", None, Priority::Highest, names(&["#Milk", "#home", "home", "  "]), "- [ ] Buy #milk #home 🔺"),
            ("Two\nlines", None, Priority::Lowest, names(&["two words", "a.b", "123"]), "- [ ] Two lines #two-words #ab ⏬"),
            (
                "  Plătește chiria  ",
                Some("2026-11-30"),
                Priority::High,
                names(&["casă"]),
                "- [ ] Plătește chiria #casă ⏫ 📅 2026-11-30",
            ),
            ("", None, Priority::Normal, names(&[]), "- [ ]"),
            ("", Some("2026-11-14"), Priority::Normal, names(&[]), "- [ ] 📅 2026-11-14"),
        ] {
            let line = new_task_line(content, due.map(d), priority, &labels);
            assert_eq!(line, expected, "{content:?}");
            let task = task(&line);
            assert_eq!(task.due.map(|field| field.date), due.map(d));
            assert_eq!(task.priority, priority);
        }
        let read = task(&new_task_line("Buy milk", Some(d("2026-11-14")), Priority::High, &names(&["shop", "home"])));
        assert_eq!(read.content, "Buy milk");
        assert_eq!(read.tags, names(&["shop", "home"]));
    }

    // --- Odd lines ---------------------------------------------------------------

    /// Every reading and editing function on `line`; none may panic, and an
    /// edit that is made keeps the line a task with the same start.
    fn exercise(line: &str) {
        let _ = heading(line);
        let _ = list_indent(line);
        let _ = fence(line);
        let _ = unreadable_date(line);
        let parsed = parse(line);
        if let Some(task) = parse_task_line(line) {
            let _ = identity_key(&task);
        }
        let _ = next_occurrence(line, 7, d("2026-11-13"));
        if let Ok((open, done)) = super::super::recur::complete_repeating(line, d("2026-11-13")) {
            let start = parsed.as_ref().expect("a completed line was a task").layout.status_start;
            for (new, status) in [(&open, Status::Open), (&done, Status::Done)] {
                assert_eq!(parse_task_line(new).map(|task| task.status), Some(status), "{line:?} gave {new:?}");
                assert_eq!(&new[..start], &line[..start], "{line:?} gave {new:?}");
            }
        }
        let edits = [
            LineEdit::Complete { on: d("2026-11-13") },
            LineEdit::Reopen,
            LineEdit::SetContent("New name".to_string()),
            LineEdit::SetContent("Nume nou ăîș 🔥 #tag".to_string()),
            LineEdit::SetDate { field: DateField::Due, date: Some(d("2026-11-20")) },
            LineEdit::SetDate { field: DateField::Due, date: None },
            LineEdit::SetDate { field: DateField::Scheduled, date: Some(d("2026-11-20")) },
            LineEdit::SetDate { field: DateField::Done, date: None },
            LineEdit::SetPriority(Priority::Highest),
            LineEdit::SetPriority(Priority::Normal),
        ];
        for edit in &edits {
            match edit_line(line, std::slice::from_ref(edit)) {
                Ok(new) => {
                    let parsed = parsed.as_ref().expect("an edited line was a task");
                    let new_parsed = parse(&new).unwrap_or_else(|| panic!("{line:?} {edit:?} gave {new:?}"));
                    let start = parsed.layout.status_start;
                    assert_eq!(&new[..start], &line[..start], "{line:?} {edit:?}");
                    assert_eq!(new_parsed.layout.status_start, start);
                }
                Err(EditError::NotATask) => assert!(parsed.is_none(), "{line:?}"),
                Err(_) => {}
            }
        }
    }

    #[test]
    fn odd_lines_never_panic() {
        let long_text = "a".repeat(100_000);
        let long_spaces = " ".repeat(100_000);
        let lines = [
            "📅".to_string(),
            "- [ ] 📅".to_string(),
            "- [ ] 📅 ".to_string(),
            "- [ ] 📅2026".to_string(),
            "- [ ] \u{FE0F}".to_string(),
            "- [ ] \u{FE0F}\u{FE0F}🔼".to_string(),
            "- [ ] ✅\u{FE0F}".to_string(),
            "- [ ] 🔁 ".to_string(),
            "- [ ] #".to_string(),
            "- [ ] # #".to_string(),
            "- [ ] ^".to_string(),
            "- [ ] ^ ^".to_string(),
            "- [ ] [".to_string(),
            "- [ ] ]".to_string(),
            "- [ ] (due::".to_string(),
            "- [ ] [due::".to_string(),
            "- [ ] [due:: 2026-11-14".to_string(),
            "- [ ] [due:: not-a-date]".to_string(),
            "- [ ] [::]".to_string(),
            "- [ ] [due::]]]]".to_string(),
            "- [ ] ((((due:: 2026-11-14))))".to_string(),
            "- [ ] [[[[[[".to_string(),
            "- [ ] e\u{301}\u{301}\u{301}".to_string(),
            "- [\u{301}] combining in the box".to_string(),
            "- [\u{FE0F}] selector in the box".to_string(),
            "📅 2026-11-14 - [ ] emoji first".to_string(),
            "🔼 - [ ] x".to_string(),
            "- [ ] 🔺🔺🔺🔺".to_string(),
            "- [ ] 🆔".to_string(),
            "- [ ] 🆔 ".to_string(),
            "- [ ] ⛔ ,".to_string(),
            "- [ ] ⛔ a,,b".to_string(),
            "- [ ] 🏁".to_string(),
            "- [ ] `".to_string(),
            "- [ ] ``#a``".to_string(),
            "- [ ] \u{2028}line separator".to_string(),
            "- [ ] tab\there\t".to_string(),
            "\t\t\t- [x]\t".to_string(),
            "> > > > - [ ] deep".to_string(),
            "99999999999999999999. [ ] big number".to_string(),
            format!("- [ ] {long_text}"),
            format!("- [ ] {long_text} 📅 2026-11-14"),
            format!("- [ ] {long_spaces}"),
            format!("{long_spaces}- [ ] far"),
            format!("- [ ] x{long_spaces}"),
            format!("- [ ] {}", "#a ".repeat(30_000)),
            format!("- [ ] {}", "🔼".repeat(30_000)),
            format!("- [ ] x {}", "📅 2026-11-14 ".repeat(5_000)),
            format!("- [ ] {}", "[due:: 2026-11-14]".repeat(5_000)),
            format!("- [ ] {}", "[due::".repeat(20_000)),
            format!("- [ ] 🔁 {}", "every ".repeat(20_000)),
            format!("- [ ] {}", "ă".repeat(50_000)),
            format!("- [ ] {}", "\u{FE0F}".repeat(50_000)),
        ];
        for line in &lines {
            exercise(line);
        }
    }

    #[test]
    fn long_lines_are_read_whole() {
        let text = "a".repeat(100_000);
        let read = task(&format!("- [ ] {text} #tag 🔼 📅 2026-11-14"));
        assert_eq!(read.content, text);
        assert_eq!((read.due, read.priority, read.tags), (emoji("2026-11-14"), Priority::Medium, names(&["tag"])));
        let line = format!("- [ ] {text} 📅 2026-11-14");
        assert_eq!(complete(&line), format!("- [x] {text} 📅 2026-11-14 ✅ 2026-11-13"));
        // Thousands of fields: as many as the cap are read, the rest is description.
        let many = task(&format!("- [ ] x {}", "🔼".repeat(1_000)));
        assert_eq!(many.priority, Priority::Medium);
        assert_eq!(many.content, format!("x {}", "🔼".repeat(1_000 - MAX_FIELDS)));
    }

    /// A small deterministic generator, so that the mixed-up lines are the
    /// same on every run.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, below: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) % below as u64) as usize
        }
    }

    #[test]
    fn mixed_up_lines_never_panic_and_edits_keep_the_line_a_task() {
        let pieces = [
            "- [ ] ", "- [x] ", "* [-] ", "1. [/] ", "> ", "\t", "  ", " ", "Buy", "milk", "ăîșț", "🔥", "e\u{301}", "#tag",
            "#", "#123", "📅", "📅 2026-11-14", "📆 2026-02-30", "⏳ 2026-11-12", "🛫 2026-11-10", "✅ 2026-11-13",
            "❌ 2026-11-13", "➕ 2026-11-01", "🔺", "⏫", "🔼", "🔽", "⏬", "\u{FE0F}", "🔁 every day", "🔁", "every",
            "🆔 abc", "🆔", "⛔ x,y", "🏁 keep", "^blk", "^", "[due:: 2026-11-14]", "(scheduled:: 2026-11-12)",
            "[completion:: 2026-11-13]", "[priority:: high]", "[repeat:: every week]", "[id:: q1]", "[due::", "]",
            "(", ")", "[", "`", "::", "2026-11-14", "-", "x", "\u{A0}", "\u{2028}",
        ];
        let mut random = Lcg(20_261_113);
        for _ in 0..4_000 {
            let count = 1 + random.next(9);
            let mut line = String::new();
            if random.next(3) > 0 {
                line.push_str(["- [ ] ", "- [x] ", "  * [ ] ", "> 2) [-] "][random.next(4)]);
            }
            for _ in 0..count {
                line.push_str(pieces[random.next(pieces.len())]);
                if random.next(2) == 0 {
                    line.push(' ');
                }
            }
            exercise(&line);
        }
    }
}
