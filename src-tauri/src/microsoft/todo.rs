//! Microsoft To Do's objects (Microsoft Graph) mapped onto the task model,
//! and the bodies of the changes. Lists are projects, a task's body is its
//! description, its steps (checklist items) are subtasks, importance "high"
//! is the top priority, and due dates are dates only.
//!
//! Ids: Graph's task ids belong to their list (an id changes when a task
//! moves), and every request names the list, so a task's id here is
//! `<listId>|<taskId>` and a step's `<listId>|<taskId>|<stepId>`; Graph's
//! ids never hold `|`.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::source::model::{parse_instant, Due, DueInput, Project, Task};

pub use crate::google::tasks::PALETTE;
/// What Tickpane lets a name and notes be, in characters.
pub const MAX_TITLE: usize = 255;
pub const MAX_NOTES: usize = 8192;
/// "Open in Microsoft To Do": the app's home on the web, for a personal and
/// for a work or school account (deep links to a task are not documented).
pub const PERSONAL_HOME: &str = "https://to-do.live.com/tasks/";
pub const WORK_HOME: &str = "https://to-do.office.com/tasks/";
const CURSOR_PREFIX: &str = "mstodo1:";
/// The separator of the parts of an id.
const SEPARATOR: char = '|';
/// The longest part of an id taken.
const MAX_ID_PART: usize = 512;
/// A task a lost add made is looked for from this long before the time asked.
pub const ADDED_CLOCK_MARGIN_MS: u64 = 2 * 60 * 1000;
/// A completion kept as a day only (midnight): the last change counts as
/// the moment of completion when it is this close to that midnight.
const AFTER_MIDNIGHT_MS: u64 = 38 * 3_600_000;
/// Half a day: a UTC due time is read as the local midnight nearest to it.
const HALF_DAY_MS: u64 = 12 * 3_600_000;
const BEFORE_MIDNIGHT_MS: u64 = 14 * 3_600_000;

/// What Graph calls a list's role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WellKnown {
    /// "Tasks", the list a task goes to when none is named.
    Default,
    /// "Flagged email", which Outlook fills.
    Flagged,
    Other,
}

/// A To Do list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoList {
    pub id: String,
    pub name: String,
    pub well_known: WellKnown,
}

/// A list from `me/todo/lists`.
pub fn list_of(value: &Value) -> Option<TodoList> {
    let id = value.get("id")?.as_str().filter(|id| plausible(id))?.to_string();
    let name = value.get("displayName").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let well_known = match value.get("wellknownListName").and_then(Value::as_str) {
        Some("defaultList") => WellKnown::Default,
        Some("flaggedEmails") => WellKnown::Flagged,
        _ => WellKnown::Other,
    };
    Some(TodoList { id, name: if name.is_empty() { "Untitled".to_string() } else { name }, well_known })
}

/// The lists in the order the widget shows them: the default list first,
/// then the others as Graph gave them, "Flagged email" last.
pub fn ordered(lists: Vec<TodoList>) -> Vec<TodoList> {
    let rank = |list: &TodoList| match list.well_known {
        WellKnown::Default => 0,
        WellKnown::Other => 1,
        WellKnown::Flagged => 2,
    };
    let mut lists = lists;
    // A stable sort keeps Graph's order within each rank.
    lists.sort_by_key(rank);
    lists
}

/// The lists, in their order, as projects; the default list is the inbox.
pub fn projects_of(lists: &[TodoList]) -> Vec<Project> {
    lists
        .iter()
        .enumerate()
        .map(|(index, list)| Project {
            id: list.id.clone(),
            name: list.name.clone(),
            color: PALETTE[index % PALETTE.len()].to_string(),
            parent_id: None,
            child_order: index as i64,
            inbox_project: list.well_known == WellKnown::Default,
            is_archived: false,
            is_deleted: false,
        })
        .collect()
}

/// The list to add to when none is named: the default one, else the first.
pub fn default_list(lists: &[TodoList]) -> Option<&TodoList> {
    lists.iter().find(|list| list.well_known == WellKnown::Default).or(lists.first())
}

// ------------------------------------------------------------------ ids

/// What an id of this source names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Task { list: String, task: String },
    Step { list: String, task: String, step: String },
}

pub fn task_id(list: &str, task: &str) -> String {
    format!("{list}{SEPARATOR}{task}")
}

pub fn step_id(list: &str, task: &str, step: &str) -> String {
    format!("{list}{SEPARATOR}{task}{SEPARATOR}{step}")
}

/// A task's or a step's id read back; `None` for anything else.
pub fn target_of(id: &str) -> Option<Target> {
    let parts: Vec<&str> = id.split(SEPARATOR).collect();
    if !parts.iter().all(|part| plausible(part)) {
        return None;
    }
    match parts.as_slice() {
        [list, task] => Some(Target::Task { list: list.to_string(), task: task.to_string() }),
        [list, task, step] => Some(Target::Step { list: list.to_string(), task: task.to_string(), step: step.to_string() }),
        _ => None,
    }
}

/// An id Graph gave, as far as it can be one: not empty, not too long, nothing odd in it.
pub fn plausible(id: &str) -> bool {
    (1..=MAX_ID_PART).contains(&id.len()) && !id.chars().any(|character| character.is_whitespace() || character.is_control() || character == SEPARATOR)
}

// ------------------------------------------------------------------ reading

/// One page of a Graph collection: its items, the next page's link and,
/// at the end of a delta round, the link for the next round.
pub fn page_of(body: &Value) -> (Vec<Value>, Option<String>, Option<String>) {
    let items = body.get("value").and_then(Value::as_array).cloned().unwrap_or_default();
    let link = |name: &str| body.get(name).and_then(Value::as_str).filter(|link| !link.is_empty()).map(str::to_string);
    (items, link("@odata.nextLink"), link("@odata.deltaLink"))
}

/// A task as the model has it, with its steps when Graph sent them
/// (`$expand=checklistItems`); `None` for the steps when it did not.
pub struct Mapped {
    pub task: Task,
    pub steps: Option<Vec<Task>>,
}

/// A task of list `list` as the model has it.
pub fn task_of(value: &Value, list: &str) -> Option<Mapped> {
    let text = |name: &str| value.get(name).and_then(Value::as_str);
    let graph_id = text("id").filter(|id| plausible(id))?;
    let id = task_id(list, graph_id);
    let title = text("title").unwrap_or_default();
    let created = text("createdDateTime").and_then(utc_instant);
    let task = Task {
        id: id.clone(),
        content: if title.trim().is_empty() { "Untitled".to_string() } else { title.to_string() },
        description: value.get("body").map(notes_of).unwrap_or_default(),
        project_id: Some(list.to_string()),
        section_id: None,
        parent_id: None,
        // Newest first, as the To Do apps list them.
        child_order: created.map_or(0, |ms| -((ms / 1000) as i64)),
        day_order: 0,
        priority: priority_of(text("importance")),
        due: due_of(value),
        labels: Vec::new(),
        checked: text("status") == Some("completed"),
        is_deleted: false,
    };
    let steps = value.get("checklistItems").and_then(Value::as_array).map(|items| {
        items.iter().enumerate().filter_map(|(index, item)| step_of(item, list, graph_id, index)).collect()
    });
    Some(Mapped { task, steps })
}

/// A step (checklist item) of task `task` in list `list`, the `index`th.
pub fn step_of(value: &Value, list: &str, task: &str, index: usize) -> Option<Task> {
    let step = value.get("id").and_then(Value::as_str).filter(|id| plausible(id))?;
    let name = value.get("displayName").and_then(Value::as_str).unwrap_or_default();
    Some(Task {
        id: step_id(list, task, step),
        content: if name.trim().is_empty() { "Untitled".to_string() } else { name.to_string() },
        description: String::new(),
        project_id: Some(list.to_string()),
        section_id: None,
        parent_id: Some(task_id(list, task)),
        child_order: index as i64,
        day_order: 0,
        priority: 1,
        due: None,
        labels: Vec::new(),
        checked: value.get("isChecked").and_then(Value::as_bool).unwrap_or(false),
        is_deleted: false,
    })
}

/// A task or step that is gone, to take it out of the snapshot.
pub fn gone(id: &str, list: &str) -> Task {
    Task {
        id: id.to_string(),
        content: String::new(),
        description: String::new(),
        project_id: Some(list.to_string()),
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

/// 4 (the top) for high importance, else 1.
pub fn priority_of(importance: Option<&str>) -> u8 {
    if importance == Some("high") {
        4
    } else {
        1
    }
}

/// A task's body (`itemBody`) as the description: HTML as plain text with
/// links as `[text](https://…)`, text as it is; at most `MAX_NOTES` characters.
pub fn notes_of(body: &Value) -> String {
    let content = body.get("content").and_then(Value::as_str).unwrap_or_default();
    let html = body.get("contentType").and_then(Value::as_str).is_some_and(|kind| kind.eq_ignore_ascii_case("html"));
    let text = if html { crate::google::calendar::plain_text(content).unwrap_or_default() } else { content.replace("\r\n", "\n").trim().to_string() };
    text.chars().take(MAX_NOTES).collect()
}

/// The due date of a task, a date only. A due date kept at midnight is that
/// day, whatever the zone; one at another time in UTC is the midnight of
/// some zone (a To Do app wrote midnight where its user is), so it is the
/// day of the local midnight nearest to it: right for any account zone
/// within about 12 hours of this PC's; any other is the day as written.
pub fn due_of(value: &Value) -> Option<Due> {
    let due = value.get("dueDateTime")?;
    let written = due.get("dateTime")?.as_str()?.trim();
    let zone = due.get("timeZone").and_then(Value::as_str).unwrap_or_default();
    let day = written.get(..10).filter(|day| is_date(day))?;
    let time = written.get(11..).unwrap_or_default();
    let date = if is_midnight(time) || !is_utc(zone) {
        day.to_string()
    } else {
        match utc_instant(written) {
            // The nearest local midnight's day: the local day of the time 12 hours later.
            Some(ms) => crate::markdown::clock::local_date(ms.saturating_add(HALF_DAY_MS)).to_string(),
            None => day.to_string(),
        }
    };
    Some(Due { date, datetime: None, timezone: None, string: String::new(), lang: None, is_recurring: false })
}

/// `00:00:00`, with any fraction of zeros (or nothing at all: a date alone).
fn is_midnight(time: &str) -> bool {
    let time = time.trim_end_matches(['Z', 'z']);
    let (clock, fraction) = time.split_once('.').unwrap_or((time, ""));
    (time.is_empty() || clock == "00:00:00" || clock == "00:00") && fraction.bytes().all(|byte| byte == b'0')
}

/// The names Graph uses for UTC (and none at all).
fn is_utc(zone: &str) -> bool {
    let zone = zone.trim().to_ascii_lowercase();
    matches!(zone.as_str(), "" | "utc" | "etc/utc" | "tzone://microsoft/utc" | "coordinated universal time")
}

/// A Graph date-time in UTC (`2026-11-12T09:00:00.1234567`, with or without
/// `Z`) as Unix milliseconds.
fn utc_instant(text: &str) -> Option<u64> {
    let text = text.trim().trim_end_matches(['Z', 'z']);
    parse_instant(&format!("{text}Z"))
}

/// A Graph `dateTimeTimeZone` as Unix milliseconds: UTC as it says; another
/// zone is taken to be this PC's (the To Do apps write the user's), read
/// with Windows' rules for it.
fn instant_in_zone(written: &str, zone: &str) -> Option<u64> {
    let utc = utc_instant(written)?;
    if is_utc(zone) {
        return Some(utc);
    }
    let wall = |at: usize, length: usize| written.get(at..at + length).and_then(|part| part.parse::<i64>().ok());
    let wall = crate::notion::dates::Wall {
        year: wall(0, 4)?,
        month: wall(5, 2)?,
        day: wall(8, 2)?,
        hour: wall(11, 2).unwrap_or(0),
        minute: wall(14, 2).unwrap_or(0),
        second: wall(17, 2).unwrap_or(0),
        millis: 0,
    };
    let offset_ms = i64::from(crate::notion::dates::local_offset_at(&wall).unwrap_or(0)) * 60_000;
    u64::try_from(utc as i64 - offset_ms).ok()
}

/// When a completed task was completed, as Unix milliseconds. To Do may keep
/// only the day (midnight): then its last change counts instead, when that
/// is within 38 hours after or 14 hours before that midnight.
pub fn completed_at(value: &Value) -> Option<u64> {
    let completed = value.get("completedDateTime")?;
    let written = completed.get("dateTime")?.as_str()?.trim();
    let zone = completed.get("timeZone").and_then(Value::as_str).unwrap_or_default();
    let at = instant_in_zone(written, zone)?;
    if !is_midnight(written.get(11..).unwrap_or_default()) {
        return Some(at);
    }
    let changed = value.get("lastModifiedDateTime").and_then(Value::as_str).and_then(utc_instant);
    Some(changed.filter(|changed| *changed <= at + AFTER_MIDNIGHT_MS && *changed + BEFORE_MIDNIGHT_MS >= at).unwrap_or(at))
}

/// When a task was made, as Unix milliseconds.
pub fn created_ms(value: &Value) -> Option<u64> {
    value.get("createdDateTime").and_then(Value::as_str).and_then(utc_instant)
}

fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
        && text.get(5..7).and_then(|month| month.parse::<u8>().ok()).is_some_and(|month| (1..=12).contains(&month))
        && text.get(8..10).and_then(|day| day.parse::<u8>().ok()).is_some_and(|day| (1..=31).contains(&day))
}

// ------------------------------------------------------------------ writing

/// This PC's time zone by the name Windows keeps it under (such as
/// "GTB Standard Time"), which Graph takes; "UTC" when Windows does not say.
pub fn zone_name() -> String {
    use windows_sys::Win32::System::Time::{GetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_ID_INVALID};
    // SAFETY: a plain structure Windows fills in; zeroed is a valid value for it.
    let mut zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `zone` is a valid, writable DYNAMIC_TIME_ZONE_INFORMATION that outlives the call.
    if unsafe { GetDynamicTimeZoneInformation(&mut zone) } == TIME_ZONE_ID_INVALID {
        return "UTC".to_string();
    }
    let name = &zone.TimeZoneKeyName;
    let length = name.iter().position(|unit| *unit == 0).unwrap_or(name.len());
    let name = String::from_utf16_lossy(&name[..length]).trim().to_string();
    if name.is_empty() || name.chars().any(char::is_control) {
        "UTC".to_string()
    } else {
        name
    }
}

/// A due date as Graph takes it: the day at midnight in `zone`. The error is a sentence.
pub fn due_value(due: &DueInput, zone: &str) -> Result<Value, String> {
    let day = due.date.get(..10).filter(|day| is_date(day)).ok_or("That date could not be read.")?;
    Ok(json!({ "dateTime": format!("{day}T00:00:00.0000000"), "timeZone": zone }))
}

pub fn check_title(title: &str) -> Result<(), String> {
    if title.trim().is_empty() {
        return Err("A task needs a name.".to_string());
    }
    if title.chars().count() > MAX_TITLE {
        return Err(format!("Microsoft To Do keeps names up to {MAX_TITLE} characters."));
    }
    Ok(())
}

fn importance(priority: u8) -> &'static str {
    if priority >= 2 {
        "high"
    } else {
        "normal"
    }
}

/// The body of the PATCH that changes a task; an empty object when nothing changes.
pub fn update_body(content: Option<&str>, notes: Option<&str>, priority: Option<u8>, due: Option<Option<&DueInput>>, zone: &str) -> Result<Value, String> {
    let mut body = Map::new();
    if let Some(content) = content {
        check_title(content)?;
        body.insert("title".into(), json!(content));
    }
    if let Some(notes) = notes {
        if notes.chars().count() > MAX_NOTES {
            return Err(format!("Microsoft To Do keeps notes up to {MAX_NOTES} characters here."));
        }
        body.insert("body".into(), json!({ "content": notes, "contentType": "text" }));
    }
    if let Some(priority) = priority {
        body.insert("importance".into(), json!(importance(priority)));
    }
    match due {
        Some(Some(due)) => {
            body.insert("dueDateTime".into(), due_value(due, zone)?);
        }
        Some(None) => {
            body.insert("dueDateTime".into(), Value::Null);
        }
        None => {}
    }
    Ok(Value::Object(body))
}

/// The body of the POST that adds a task.
pub fn insert_body(title: &str, due: Option<&DueInput>, priority: Option<u8>, zone: &str) -> Result<Value, String> {
    check_title(title)?;
    let mut body = json!({ "title": title });
    if let Some(due) = due {
        body["dueDateTime"] = due_value(due, zone)?;
    }
    if priority.is_some_and(|priority| priority >= 2) {
        body["importance"] = json!("high");
    }
    Ok(body)
}

/// Of the open tasks of `list`, the one a lost add made: named `title`
/// exactly (as the add sends it), due on the add's day when it gave one, made
/// from two minutes before `since_ms` on, none of the `known` tasks; the newest.
pub fn added_task(items: &[Value], list: &str, title: &str, due: Option<&DueInput>, since_ms: u64, known: &HashSet<String>) -> Option<Task> {
    let from = since_ms.saturating_sub(ADDED_CLOCK_MARGIN_MS);
    let day = due.and_then(|due| due.date.get(..10));
    items
        .iter()
        .filter_map(|item| {
            let created = created_ms(item)?;
            let task = task_of(item, list)?.task;
            let fits = created >= from
                && !known.contains(&task.id)
                && item.get("title").and_then(Value::as_str) == Some(title)
                && day.is_none_or(|day| task.due.as_ref().is_some_and(|due| due.date == day));
            fits.then_some((created, task))
        })
        .max_by_key(|(created, _)| *created)
        .map(|(_, task)| task)
}

// ------------------------------------------------------------------ the cursor

/// Where each list's reading stands, kept as the source's cursor:
/// `mstodo1:{"full":<ms>,"lists":{"<listId>":{"delta":<link>|null,"next":<link>|null}}}`.
/// The links are Graph's state, not secrets, but they are never logged.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// When the last full read was, Unix milliseconds.
    pub full: u64,
    #[serde(default)]
    pub lists: BTreeMap<String, ListCursor>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListCursor {
    /// The link of the next delta round.
    #[serde(default)]
    pub delta: Option<String>,
    /// The next page of a round that is not finished.
    #[serde(default)]
    pub next: Option<String>,
}

impl Cursor {
    pub fn text(&self) -> String {
        format!("{CURSOR_PREFIX}{}", serde_json::to_string(self).unwrap_or_default())
    }

    /// `None` for anything that is not one of these cursors.
    pub fn parse(text: &str) -> Option<Cursor> {
        serde_json::from_str(text.strip_prefix(CURSOR_PREFIX)?).ok()
    }

    /// Whether any list has a round to go on with.
    #[cfg(test)]
    pub fn has_links(&self) -> bool {
        self.lists.values().any(|list| list.delta.is_some() || list.next.is_some())
    }
}

/// An instant in UTC as Unix milliseconds, for tests that build them.
#[cfg(test)]
pub fn ms_of(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> u64 {
    ((crate::source::model::days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60) * 1000) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(id: &str, name: &str, known: Option<&str>) -> Value {
        let mut value = json!({ "id": id, "displayName": name, "isOwner": true, "isShared": false });
        if let Some(known) = known {
            value["wellknownListName"] = json!(known);
        }
        value
    }

    #[test]
    fn lists_are_projects_with_the_default_one_first_and_flagged_email_last() {
        let lists: Vec<TodoList> = [
            list("AAMk-flag=", "Flagged email", Some("flaggedEmails")),
            list("AAMk-work=", "Work", Some("none")),
            list("AAMk-tasks=", "Tasks", Some("defaultList")),
            list("AAMk-shop=", "  ", None),
            json!({ "displayName": "no id" }),
            list("bad id", "Odd", None),
        ]
        .iter()
        .filter_map(list_of)
        .collect();
        let lists = ordered(lists);
        let names: Vec<&str> = lists.iter().map(|list| list.name.as_str()).collect();
        assert_eq!(names, ["Tasks", "Work", "Untitled", "Flagged email"]);
        let projects = projects_of(&lists);
        let shown: Vec<(&str, &str, bool, i64)> = projects.iter().map(|p| (p.id.as_str(), p.color.as_str(), p.inbox_project, p.child_order)).collect();
        assert_eq!(shown, [("AAMk-tasks=", "charcoal", true, 0), ("AAMk-work=", "blue", false, 1), ("AAMk-shop=", "green", false, 2), ("AAMk-flag=", "orange", false, 3)]);
        assert_eq!(default_list(&lists).unwrap().id, "AAMk-tasks=");
        assert_eq!(default_list(&lists[1..]).unwrap().id, "AAMk-work=");
    }

    #[test]
    fn ids_name_the_list_and_the_task_and_the_step() {
        let id = task_id("AAMkAGI=", "AQMk+a/b=");
        assert_eq!(id, "AAMkAGI=|AQMk+a/b=");
        assert_eq!(target_of(&id), Some(Target::Task { list: "AAMkAGI=".into(), task: "AQMk+a/b=".into() }));
        let step = step_id("l", "t", "s");
        assert_eq!(step, "l|t|s");
        assert_eq!(target_of(&step), Some(Target::Step { list: "l".into(), task: "t".into(), step: "s".into() }));
        for odd in ["", "only", "l|", "|t", "l|t|s|x", "l| t", "l|t\n", &format!("l|{}", "a".repeat(600))] {
            assert_eq!(target_of(odd), None, "{odd:?}");
        }
    }

    #[test]
    fn a_task_maps_title_notes_importance_status_order_and_its_steps() {
        let value = json!({
            "id": "AAMkT1=", "title": "Pay the rent", "status": "notStarted", "importance": "high",
            "createdDateTime": "2026-11-12T09:00:00.1234567Z", "lastModifiedDateTime": "2026-11-12T09:05:00Z",
            "body": { "content": "Line one\r\nLine două", "contentType": "text" },
            "checklistItems": [
                { "id": "S1", "displayName": "Find the bill", "isChecked": true, "createdDateTime": "2026-11-12T09:00:00Z" },
                { "id": "S2", "displayName": "", "isChecked": false },
                { "displayName": "no id" }
            ]
        });
        let Mapped { task, steps } = task_of(&value, "L1").unwrap();
        assert_eq!(task.id, "L1|AAMkT1=");
        assert_eq!((task.content.as_str(), task.description.as_str()), ("Pay the rent", "Line one\nLine două"));
        assert_eq!((task.priority, task.checked, task.project_id.as_deref(), task.parent_id.as_deref()), (4, false, Some("L1"), None));
        assert_eq!(task.child_order, -((ms_of(2026, 11, 12, 9, 0) / 1000) as i64));
        assert!(task.labels.is_empty() && task.due.is_none());
        let steps = steps.unwrap();
        let shown: Vec<(&str, &str, bool, i64, Option<&str>)> = steps.iter().map(|s| (s.id.as_str(), s.content.as_str(), s.checked, s.child_order, s.parent_id.as_deref())).collect();
        assert_eq!(shown, [("L1|AAMkT1=|S1", "Find the bill", true, 0, Some("L1|AAMkT1=")), ("L1|AAMkT1=|S2", "Untitled", false, 1, Some("L1|AAMkT1="))]);
        assert!(steps.iter().all(|step| step.priority == 1 && step.due.is_none() && step.project_id.as_deref() == Some("L1")));
        // Without $expand there are no steps to say anything about; low importance is normal; completed is checked.
        let plain = task_of(&json!({ "id": "T2", "title": " ", "status": "completed", "importance": "low" }), "L1").unwrap();
        assert!(plain.steps.is_none());
        assert_eq!((plain.task.content.as_str(), plain.task.priority, plain.task.checked, plain.task.child_order), ("Untitled", 1, true, 0));
        assert!(task_of(&json!({ "title": "no id" }), "L1").is_none());
    }

    #[test]
    fn an_html_body_becomes_plain_text_with_its_links() {
        let body = json!({ "contentType": "html", "content": "<html><body><p>See <a href=\"https://example.com/plan\">the plan</a></p><p>Mulțumesc &amp; bye</p></body></html>" });
        assert_eq!(notes_of(&body), "See [the plan](https://example.com/plan)\nMulțumesc & bye");
        assert_eq!(notes_of(&json!({ "contentType": "text", "content": "x".repeat(9000) })).chars().count(), MAX_NOTES);
        assert_eq!(notes_of(&json!({})), "");
    }

    #[test]
    fn a_due_date_is_its_day_at_midnight_or_the_local_day_of_a_utc_time() {
        let due = |date_time: &str, zone: &str| due_of(&json!({ "dueDateTime": { "dateTime": date_time, "timeZone": zone } })).map(|due| due.date);
        assert_eq!(due("2026-11-15T00:00:00.0000000", "GTB Standard Time").as_deref(), Some("2026-11-15"));
        assert_eq!(due("2026-11-15T00:00:00.0000000", "UTC").as_deref(), Some("2026-11-15"));
        assert_eq!(due("2026-11-15T00:00:00", "").as_deref(), Some("2026-11-15"));
        assert_eq!(due("2026-11-15", "UTC").as_deref(), Some("2026-11-15"));
        // Another time in another zone: the day as written.
        assert_eq!(due("2026-11-15T23:00:00.0000000", "Pacific Standard Time").as_deref(), Some("2026-11-15"));
        // Another time in UTC: midnight of the 15th somewhere (22:00 UTC is
        // midnight in Bucharest, 05:00 UTC in New York), read as the 15th on
        // a PC anywhere from UTC−10 to UTC+12, whatever this PC's zone is.
        let instant = ms_of(2026, 11, 14, 22, 0);
        let here = crate::markdown::clock::local_date(instant + HALF_DAY_MS).to_string();
        assert_eq!(due("2026-11-14T22:00:00.0000000", "UTC").as_deref(), Some(here.as_str()));
        assert_eq!(due("2026-11-14T22:00:00.0000000", "tzone://Microsoft/Utc").as_deref(), Some(here.as_str()));
        let offset_hours = (crate::notion::dates::local_offset_at(&crate::notion::dates::Wall { year: 2026, month: 11, day: 14, hour: 22, minute: 0, second: 0, millis: 0 }).unwrap_or(0)) / 60;
        if (-10..=12).contains(&offset_hours) {
            assert_eq!(due("2026-11-14T22:00:00.0000000", "UTC").as_deref(), Some("2026-11-15"));
            assert_eq!(due("2026-11-15T05:00:00.0000000", "UTC").as_deref(), Some("2026-11-15"));
        }
        let full = due_of(&json!({ "dueDateTime": { "dateTime": "2026-11-15T00:00:00.0000000", "timeZone": "UTC" } })).unwrap();
        assert_eq!((full.datetime, full.timezone, full.string.as_str(), full.lang, full.is_recurring), (None, None, "", None, false));
        for odd in [json!({}), json!({ "dueDateTime": null }), json!({ "dueDateTime": { "dateTime": "soon" } }), json!({ "dueDateTime": { "dateTime": "2026-13-01T00:00:00" } })] {
            assert!(due_of(&odd).is_none(), "{odd}");
        }
        assert!(is_midnight("00:00:00.0000000") && is_midnight("00:00:00Z") && is_midnight("") && !is_midnight("00:00:00.0000001") && !is_midnight("09:00:00"));
    }

    #[test]
    fn a_due_date_is_written_as_midnight_in_this_pc_s_zone_and_cleared_with_null() {
        let day: DueInput = serde_json::from_value(json!({ "date": "2026-11-20" })).unwrap();
        assert_eq!(due_value(&day, "GTB Standard Time").unwrap(), json!({ "dateTime": "2026-11-20T00:00:00.0000000", "timeZone": "GTB Standard Time" }));
        let timed: DueInput = serde_json::from_value(json!({ "date": "2026-11-20T15:00:00" })).unwrap();
        assert_eq!(due_value(&timed, "UTC").unwrap()["dateTime"], "2026-11-20T00:00:00.0000000");
        let odd: DueInput = serde_json::from_value(json!({ "date": "tomorrow" })).unwrap();
        assert_eq!(due_value(&odd, "UTC").unwrap_err(), "That date could not be read.");
        let zone = zone_name();
        assert!(!zone.is_empty() && !zone.chars().any(char::is_control), "{zone:?}");

        assert_eq!(
            update_body(Some("New name"), Some("Notes"), Some(3), Some(Some(&day)), "W. Europe Standard Time").unwrap(),
            json!({
                "title": "New name", "body": { "content": "Notes", "contentType": "text" }, "importance": "high",
                "dueDateTime": { "dateTime": "2026-11-20T00:00:00.0000000", "timeZone": "W. Europe Standard Time" }
            })
        );
        assert_eq!(update_body(None, None, Some(1), Some(None), "UTC").unwrap(), json!({ "importance": "normal", "dueDateTime": null }));
        assert_eq!(update_body(None, None, None, None, "UTC").unwrap(), json!({}));
        assert_eq!(update_body(Some("  "), None, None, None, "UTC").unwrap_err(), "A task needs a name.");
        assert_eq!(update_body(Some(&"x".repeat(256)), None, None, None, "UTC").unwrap_err(), "Microsoft To Do keeps names up to 255 characters.");
        assert!(update_body(None, Some(&"x".repeat(9000)), None, None, "UTC").is_err());

        assert_eq!(insert_body("Buy milk", None, None, "UTC").unwrap(), json!({ "title": "Buy milk" }));
        assert_eq!(
            insert_body("Buy milk", Some(&day), Some(4), "GTB Standard Time").unwrap(),
            json!({ "title": "Buy milk", "dueDateTime": { "dateTime": "2026-11-20T00:00:00.0000000", "timeZone": "GTB Standard Time" }, "importance": "high" })
        );
        assert_eq!(insert_body("Buy milk", None, Some(1), "UTC").unwrap(), json!({ "title": "Buy milk" }));
    }

    #[test]
    fn a_completion_kept_as_a_day_takes_the_last_change_when_it_is_near() {
        let value = |completed: &str, zone: &str, changed: &str| {
            json!({ "completedDateTime": { "dateTime": completed, "timeZone": zone }, "lastModifiedDateTime": changed, "status": "completed" })
        };
        // With its time: that.
        assert_eq!(completed_at(&value("2026-11-15T10:30:00.0000000", "UTC", "2026-11-15T10:31:00Z")), Some(ms_of(2026, 11, 15, 10, 30)));
        // Midnight: the last change, within 38 hours after or 14 hours before.
        let midnight = ms_of(2026, 11, 15, 0, 0);
        assert_eq!(completed_at(&value("2026-11-15T00:00:00.0000000", "UTC", "2026-11-15T08:00:00.123Z")), Some(ms_of(2026, 11, 15, 8, 0) + 123));
        assert_eq!(completed_at(&value("2026-11-15T00:00:00.0000000", "UTC", "2026-11-14T22:30:00Z")), Some(ms_of(2026, 11, 14, 22, 30)));
        assert_eq!(completed_at(&value("2026-11-15T00:00:00.0000000", "UTC", "2026-11-16T13:59:00Z")), Some(ms_of(2026, 11, 16, 13, 59)));
        // Too far either way: the midnight.
        assert_eq!(completed_at(&value("2026-11-15T00:00:00.0000000", "UTC", "2026-11-16T14:01:00Z")), Some(midnight));
        assert_eq!(completed_at(&value("2026-11-15T00:00:00.0000000", "UTC", "2026-11-14T09:59:00Z")), Some(midnight));
        assert_eq!(completed_at(&json!({ "completedDateTime": { "dateTime": "2026-11-15T00:00:00", "timeZone": "UTC" } })), Some(midnight));
        // Another zone is this PC's.
        let offset = crate::notion::dates::local_offset_at(&crate::notion::dates::Wall { year: 2026, month: 11, day: 15, hour: 10, minute: 30, second: 0, millis: 0 }).unwrap_or(0);
        let expected = ms_of(2026, 11, 15, 10, 30) as i64 - i64::from(offset) * 60_000;
        assert_eq!(completed_at(&value("2026-11-15T10:30:00.0000000", "GTB Standard Time", "x")), Some(expected as u64));
        assert_eq!(completed_at(&json!({ "status": "completed" })), None);
    }

    #[test]
    fn a_lost_add_is_found_by_its_name_day_and_time_among_tasks_not_known() {
        let item = |id: &str, title: &str, created: &str, due: Option<&str>| {
            let mut value = json!({ "id": id, "title": title, "createdDateTime": created, "status": "notStarted" });
            if let Some(due) = due {
                value["dueDateTime"] = json!({ "dateTime": format!("{due}T00:00:00.0000000"), "timeZone": "UTC" });
            }
            value
        };
        let since = ms_of(2026, 11, 15, 9, 0);
        let items = [
            item("old", "Buy milk", "2026-11-15T08:57:00Z", None),
            item("t1", "Buy milk", "2026-11-15T08:59:00Z", None),
            item("t2", "Buy milk", "2026-11-15T09:00:30Z", Some("2026-11-16")),
            item("t3", "Buy milk", "2026-11-15T09:00:20Z", None),
            item("other", "Buy bread", "2026-11-15T09:01:00Z", None),
        ];
        let none = HashSet::new();
        assert_eq!(added_task(&items, "L", "Buy milk", None, since, &none).unwrap().id, "L|t2");
        let known: HashSet<String> = ["L|t2".to_string()].into();
        assert_eq!(added_task(&items, "L", "Buy milk", None, since, &known).unwrap().id, "L|t3");
        let day: DueInput = serde_json::from_value(json!({ "date": "2026-11-16" })).unwrap();
        assert_eq!(added_task(&items, "L", "Buy milk", Some(&day), since, &none).unwrap().id, "L|t2");
        assert!(added_task(&items, "L", "Buy milk", Some(&day), since, &known).is_none());
        assert!(added_task(&items, "L", "Buy cheese", None, since, &none).is_none());
        assert!(added_task(&items[..1], "L", "Buy milk", None, since, &none).is_none());
    }

    #[test]
    fn the_cursor_reads_back_as_it_was_written() {
        let mut cursor = Cursor { full: 1_794_000_000_000, lists: BTreeMap::new() };
        cursor.lists.insert("L1".into(), ListCursor { delta: Some("https://graph.microsoft.com/v1.0/me/todo/lists/L1/tasks/delta?$deltatoken=x".into()), next: None });
        cursor.lists.insert("L2".into(), ListCursor { delta: None, next: Some("https://graph.microsoft.com/v1.0/me/todo/lists/L2/tasks/delta?$skiptoken=y".into()) });
        cursor.lists.insert("L3".into(), ListCursor::default());
        let text = cursor.text();
        assert!(text.starts_with(r#"mstodo1:{"full":1794000000000,"lists":{"L1":{"delta":"https://"#), "{text}");
        assert!(text.contains(r#""L3":{"delta":null,"next":null}"#), "{text}");
        assert_eq!(Cursor::parse(&text), Some(cursor.clone()));
        assert!(cursor.has_links());
        assert!(!Cursor { full: 1, lists: BTreeMap::from([("L".to_string(), ListCursor::default())]) }.has_links());
        for odd in ["*", "", "gtasks1:{}", "mstodo1:", "mstodo1:{", "mstodo1:[]"] {
            assert_eq!(Cursor::parse(odd), None, "{odd}");
        }
        assert_eq!(Cursor::parse(r#"mstodo1:{"full":5}"#), Some(Cursor { full: 5, lists: BTreeMap::new() }));
    }

    #[test]
    fn a_page_gives_its_items_and_its_links() {
        let body = json!({ "value": [{ "id": "a" }], "@odata.nextLink": "https://graph.microsoft.com/v1.0/x?$skiptoken=1" });
        let (items, next, delta) = page_of(&body);
        assert_eq!((items.len(), next.as_deref(), delta), (1, Some("https://graph.microsoft.com/v1.0/x?$skiptoken=1"), None));
        let (items, next, delta) = page_of(&json!({ "value": [], "@odata.deltaLink": "https://graph.microsoft.com/v1.0/x?$deltatoken=2" }));
        assert_eq!((items.len(), next, delta.as_deref()), (0, None, Some("https://graph.microsoft.com/v1.0/x?$deltatoken=2")));
        assert_eq!(page_of(&json!(null)).0.len(), 0);
    }
}
