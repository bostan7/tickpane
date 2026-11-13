//! The Google Tasks API's objects mapped onto the task model, and the bodies
//! of the changes. Task lists are projects, notes are the description, the
//! due date is a date only, subtasks come through `parent`. Also the search
//! for a task an add made when its answer was lost.

use std::collections::HashSet;

use serde_json::{json, Map, Value};

use crate::source::model::{format_instant, parse_instant, Due, DueInput, Project, Task};

/// Project colours, by Todoist's palette names, given to the lists in turn.
pub const PALETTE: [&str; 12] = ["charcoal", "blue", "green", "orange", "grape", "teal", "red", "yellow", "magenta", "sky_blue", "olive_green", "salmon"];
/// What Google Tasks keeps of a name and of notes, in characters.
pub const MAX_TITLE: usize = 1024;
pub const MAX_NOTES: usize = 8192;
/// "Open in Google Tasks" when the task's own link cannot be used.
pub const TASKS_HOME: &str = "https://tasks.google.com/";
const TASKS_HOST: &str = "tasks.google.com";
const CURSOR_PREFIX: &str = "gtasks1";
/// A task a lost add made is looked for from this long before the time
/// asked: that time is the PC's, and `updated` is by Google's clock.
pub const ADDED_CLOCK_MARGIN_MS: u64 = 30_000;

/// A task list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskList {
    pub id: String,
    pub title: String,
}

/// A task list from `users/@me/lists`.
pub fn list_of(value: &Value) -> Option<TaskList> {
    let id = value.get("id")?.as_str().filter(|id| !id.is_empty())?.to_string();
    let title = value.get("title").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    Some(TaskList { id, title: if title.is_empty() { "Untitled".to_string() } else { title } })
}

/// The lists as projects, in Google's order; the first is Google's default list.
pub fn projects_of(lists: &[TaskList]) -> Vec<Project> {
    lists
        .iter()
        .enumerate()
        .map(|(index, list)| Project {
            id: list.id.clone(),
            name: list.title.clone(),
            color: PALETTE[index % PALETTE.len()].to_string(),
            parent_id: None,
            child_order: index as i64,
            inbox_project: index == 0,
            is_archived: false,
            is_deleted: false,
        })
        .collect()
}

/// The items of one page of a list answer, and the token of the next page.
pub fn page_of(body: &Value) -> (Vec<Value>, Option<String>) {
    let items = body.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    let next = body.get("nextPageToken").and_then(Value::as_str).filter(|token| !token.is_empty()).map(str::to_string);
    (items, next)
}

/// A task of list `list_id` as the model has it.
pub fn task_of(value: &Value, list_id: &str) -> Option<Task> {
    let text = |name: &str| value.get(name).and_then(Value::as_str);
    let flag = |name: &str| value.get(name).and_then(Value::as_bool).unwrap_or(false);
    let id = text("id").filter(|id| !id.is_empty())?.to_string();
    let title = text("title").unwrap_or_default();
    Some(Task {
        id,
        content: if title.trim().is_empty() { "Untitled".to_string() } else { title.to_string() },
        description: text("notes").unwrap_or_default().to_string(),
        project_id: Some(list_id.to_string()),
        section_id: None,
        parent_id: text("parent").filter(|parent| !parent.is_empty()).map(str::to_string),
        child_order: text("position").map_or(0, position),
        day_order: 0,
        priority: 1,
        due: text("due").and_then(due_of),
        labels: Vec::new(),
        checked: text("status") == Some("completed"),
        is_deleted: flag("deleted"),
    })
}

/// Google's `position`, 20 digits compared as text, as a number to sort by
/// that the pages hold exactly (below 2^53). Positions below 2^52 stay as they
/// are; larger ones are scaled down into the next 2^52, which keeps their order
/// except between positions closer together than 2^15, which then sort by id.
pub fn position(text: &str) -> i64 {
    const EXACT: u128 = 1 << 52;
    const LARGEST: u128 = 10u128.pow(20) - 1;
    let Ok(number) = text.trim().parse::<u128>() else { return 0 };
    let number = number.min(LARGEST);
    let order = if number < EXACT { number } else { EXACT + ((number - EXACT) >> 15) };
    order as i64
}

/// A due date as Google keeps it (`2026-11-12T00:00:00.000Z`): the date
/// alone. Google keeps the day at midnight UTC and no time of day, so the
/// date is taken as it is written, with no time-zone conversion.
pub fn due_of(text: &str) -> Option<Due> {
    let date = text.get(..10).filter(|date| is_date(date))?;
    Some(Due { date: date.to_string(), datetime: None, timezone: None, string: String::new(), lang: None, is_recurring: false })
}

/// A due date to give a task, as Google takes it. The error is a sentence.
pub fn due_value(due: &DueInput) -> Result<String, String> {
    let date = due.date.get(..10).filter(|date| is_date(date)).ok_or("That date could not be read.")?;
    Ok(format!("{date}T00:00:00.000Z"))
}

fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// The list a task is in, read from its `selfLink` (`…/lists/<list>/tasks/<task>`).
pub fn list_from_self_link(value: &Value) -> Option<String> {
    let link = value.get("selfLink")?.as_str()?;
    let after = link.split("/lists/").nth(1)?;
    let list = after.split('/').next()?;
    (!list.is_empty() && after[list.len()..].starts_with("/tasks/")).then(|| crate::google::http::decode(list))
}

/// The task's own page in Google Tasks, when Google gives one.
pub fn web_link(value: &Value) -> Option<String> {
    value.get("webViewLink").and_then(Value::as_str).filter(|link| !link.is_empty()).map(str::to_string)
}

/// Where "Open in Google Tasks" goes: the task's link when it is https on
/// tasks.google.com, else Google Tasks' start page.
pub fn link_to_open(link: Option<&str>) -> String {
    link.filter(|link| on_tasks_host(link)).map_or_else(|| TASKS_HOME.to_string(), str::to_string)
}

fn on_tasks_host(link: &str) -> bool {
    let Some((scheme, rest)) = link.trim().split_once("://") else {
        return false;
    };
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    scheme.eq_ignore_ascii_case("https") && authority.eq_ignore_ascii_case(TASKS_HOST)
}

/// The body of a PATCH that changes a task's name, notes or date. `due`:
/// `Some(None)` clears the date. The error is a sentence: the change cannot
/// be made.
pub fn update_body(content: Option<&str>, notes: Option<&str>, due: Option<Option<&DueInput>>) -> Result<Value, String> {
    let mut body = Map::new();
    if let Some(content) = content {
        check_title(content)?;
        body.insert("title".into(), json!(content));
    }
    if let Some(notes) = notes {
        if notes.chars().count() > MAX_NOTES {
            return Err(format!("Google Tasks keeps notes up to {MAX_NOTES} characters."));
        }
        body.insert("notes".into(), json!(notes));
    }
    match due {
        Some(Some(due)) => {
            body.insert("due".into(), json!(due_value(due)?));
        }
        Some(None) => {
            body.insert("due".into(), Value::Null);
        }
        None => {}
    }
    Ok(Value::Object(body))
}

/// The body of the POST that adds a task.
pub fn insert_body(title: &str, due: Option<&DueInput>) -> Result<Value, String> {
    check_title(title)?;
    let mut body = json!({ "title": title });
    if let Some(due) = due {
        body["due"] = json!(due_value(due)?);
    }
    Ok(body)
}

pub fn check_title(title: &str) -> Result<(), String> {
    if title.trim().is_empty() {
        return Err("A task needs a name.".to_string());
    }
    if title.chars().count() > MAX_TITLE {
        return Err(format!("Google Tasks keeps names up to {MAX_TITLE} characters."));
    }
    Ok(())
}

/// The query of the search for the task an add first tried at `since_ms`
/// or later may have made, in the list it was added to: every task updated
/// from half a minute before then (Google Tasks keeps no time of creation,
/// and a task is updated when it is made), completed and hidden ones too,
/// deleted ones not, a page of 100 at a time.
pub fn added_query(since_ms: u64) -> String {
    let from = since_ms.saturating_sub(ADDED_CLOCK_MARGIN_MS);
    format!("maxResults=100&showCompleted=true&showHidden=true&showDeleted=false&updatedMin={}", crate::google::http::query_value(&format_instant(from)))
}

/// Of the tasks that search listed, the one the add made: named `title`
/// exactly (as the add sends it), due on the add's date when it gave one, not
/// deleted, none of the `known` tasks; the one updated last, and of those
/// updated at the same moment the first listed (an added task goes to the
/// top). One completed by now counts: it was made, and must not be made again.
pub fn added_item<'a>(items: &'a [Value], title: &str, due: Option<&DueInput>, known: &HashSet<String>) -> Option<&'a Value> {
    // The date as the add sends it; one it cannot send means it made nothing.
    let date = match due {
        Some(due) => Some(due_value(due).ok()?),
        None => None,
    };
    fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
        value.get(name).and_then(Value::as_str)
    }
    items
        .iter()
        .filter(|item| text(item, "title") == Some(title))
        .filter(|item| date.as_deref().is_none_or(|date| text(item, "due").and_then(|due| due.get(..10)) == date.get(..10)))
        .filter(|item| !item.get("deleted").and_then(Value::as_bool).unwrap_or(false))
        .filter(|item| text(item, "id").is_some_and(|id| !id.is_empty() && !known.contains(id)))
        .rev()
        .max_by_key(|item| text(item, "updated").and_then(parse_instant).unwrap_or(0))
}

/// Where the reads of Google Tasks have got to; opaque to the core:
/// `gtasks1|full=<ms>|since=<RFC3339>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// When the last full read was, Unix ms.
    pub full_ms: u64,
    /// Changes from this moment on (Google's clock) are read next, Unix ms.
    pub since_ms: u64,
}

impl Cursor {
    pub fn text(self) -> String {
        format!("{CURSOR_PREFIX}|full={}|since={}", self.full_ms, format_instant(self.since_ms))
    }

    pub fn parse(text: &str) -> Option<Cursor> {
        let mut parts = text.split('|');
        if parts.next()? != CURSOR_PREFIX {
            return None;
        }
        let full_ms = parts.next()?.strip_prefix("full=")?.parse().ok()?;
        let since_ms = parse_instant(parts.next()?.strip_prefix("since=")?)?;
        parts.next().is_none().then_some(Cursor { full_ms, since_ms })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn google_task(value: Value) -> Task {
        task_of(&value, "list-1").unwrap()
    }

    #[test]
    fn a_google_task_becomes_a_task_with_its_list_notes_parent_and_date() {
        let task = google_task(json!({
            "kind": "tasks#task", "id": "t1", "title": "Buy milk", "notes": "2 litres\nhttps://example.com",
            "parent": "t0", "position": "00000000000000000003", "due": "2026-11-12T00:00:00.000Z",
            "status": "needsAction", "updated": "2026-11-11T09:00:00.000Z", "webViewLink": "https://tasks.google.com/task/t1"
        }));
        assert_eq!(task.id, "t1");
        assert_eq!(task.content, "Buy milk");
        assert_eq!(task.description, "2 litres\nhttps://example.com");
        assert_eq!(task.project_id.as_deref(), Some("list-1"));
        assert_eq!(task.parent_id.as_deref(), Some("t0"));
        assert_eq!(task.child_order, 3);
        assert_eq!((task.priority, task.day_order, task.section_id.clone(), task.labels.len()), (1, 0, None, 0));
        assert_eq!(task.due, Some(Due { date: "2026-11-12".into(), datetime: None, timezone: None, string: String::new(), lang: None, is_recurring: false }));
        assert!(!task.checked && !task.is_deleted);

        let done = google_task(json!({ "id": "t2", "title": "", "status": "completed", "completed": "2026-11-12T08:00:00.000Z", "deleted": true }));
        assert_eq!(done.content, "Untitled");
        assert_eq!(done.description, "");
        assert!(done.checked && done.is_deleted);
        assert_eq!((done.due, done.parent_id, done.child_order), (None, None, 0));
        assert!(task_of(&json!({ "title": "no id" }), "l").is_none());
    }

    #[test]
    fn the_date_is_taken_as_written_with_no_time_zone_shift() {
        // Google keeps the day at midnight UTC; a PC west of Greenwich must not show the day before.
        assert_eq!(due_of("2026-11-12T00:00:00.000Z").unwrap().date, "2026-11-12");
        assert_eq!(due_of("2026-01-01T00:00:00Z").unwrap().date, "2026-01-01");
        assert!(due_of("tomorrow").is_none() && due_of("2026-1-2").is_none());
        let day = |date: &str| DueInput { date: date.into(), timezone: None, string: None, lang: None, is_recurring: false };
        assert_eq!(due_value(&day("2026-11-12")).unwrap(), "2026-11-12T00:00:00.000Z");
        assert_eq!(due_value(&day("2026-11-12T09:30:00")).unwrap(), "2026-11-12T00:00:00.000Z");
        assert_eq!(due_value(&day("12/11/2026")).unwrap_err(), "That date could not be read.");
    }

    #[test]
    fn positions_keep_google_s_order_within_what_the_pages_hold_exactly() {
        const SAFE: i64 = 1 << 53;
        assert_eq!(position("00000000000000000001"), 1);
        assert_eq!(position("00000000002147483647"), 2_147_483_647);
        assert_eq!(position("abc"), 0);
        // Twenty digits can be far larger than an i64, and larger than the pages hold exactly.
        let texts = [
            "00000000000000000000",
            "00000000000000000002",
            "00004503599627370495",
            "00004503599627370496",
            "09223372036854775807",
            "09999999999999999999",
            "10000001000000000000",
            "10000001000001000000",
            "10000001000002000000",
            "99999999999999999999",
        ];
        let orders: Vec<i64> = texts.iter().map(|text| position(text)).collect();
        assert!(orders.windows(2).all(|pair| pair[0] < pair[1]), "{orders:?}");
        assert!(orders.iter().all(|order| (0..SAFE).contains(order)), "{orders:?}");
        assert_eq!(position("999999999999999999999999"), position("99999999999999999999"));
    }

    #[test]
    fn lists_are_projects_in_google_s_order_and_the_first_is_the_default() {
        let lists: Vec<TaskList> =
            [json!({ "id": "l1", "title": "My Tasks" }), json!({ "id": "l2", "title": " " }), json!({ "title": "no id" })].iter().filter_map(list_of).collect();
        assert_eq!(lists, [TaskList { id: "l1".into(), title: "My Tasks".into() }, TaskList { id: "l2".into(), title: "Untitled".into() }]);
        let projects = projects_of(&lists);
        assert_eq!((projects[0].inbox_project, projects[1].inbox_project), (true, false));
        assert_eq!((projects[0].child_order, projects[1].child_order), (0, 1));
        assert_eq!((projects[0].color.as_str(), projects[1].color.as_str()), ("charcoal", "blue"));
        let many: Vec<TaskList> = (0..13).map(|index| TaskList { id: format!("l{index}"), title: "x".into() }).collect();
        assert_eq!(projects_of(&many)[12].color, "charcoal");
    }

    #[test]
    fn changes_hold_only_what_changes_and_what_google_cannot_keep_is_refused() {
        let day = DueInput { date: "2026-11-13".into(), timezone: None, string: None, lang: None, is_recurring: false };
        assert_eq!(update_body(Some("Call"), None, None).unwrap(), json!({ "title": "Call" }));
        assert_eq!(update_body(None, Some(""), Some(None)).unwrap(), json!({ "notes": "", "due": null }));
        assert_eq!(update_body(None, None, Some(Some(&day))).unwrap(), json!({ "due": "2026-11-13T00:00:00.000Z" }));
        assert_eq!(update_body(Some(&"é".repeat(1_025)), None, None).unwrap_err(), "Google Tasks keeps names up to 1024 characters.");
        assert!(update_body(Some(&"é".repeat(1_024)), None, None).is_ok());
        assert_eq!(update_body(None, Some(&"x".repeat(8_193)), None).unwrap_err(), "Google Tasks keeps notes up to 8192 characters.");
        assert_eq!(insert_body("Buy milk", Some(&day)).unwrap(), json!({ "title": "Buy milk", "due": "2026-11-13T00:00:00.000Z" }));
        assert_eq!(insert_body("Buy milk", None).unwrap(), json!({ "title": "Buy milk" }));
        assert_eq!(insert_body("  ", None).unwrap_err(), "A task needs a name.");
    }

    #[test]
    fn a_task_opens_on_tasks_google_com_only() {
        assert_eq!(link_to_open(Some("https://tasks.google.com/task/abc?sa=6")), "https://tasks.google.com/task/abc?sa=6");
        assert_eq!(link_to_open(Some("HTTPS://Tasks.Google.com/task/abc")), "HTTPS://Tasks.Google.com/task/abc");
        for odd in [
            "http://tasks.google.com/task/abc",
            "https://tasks.google.com.example.com/x",
            "https://user@tasks.google.com/x",
            "https://tasks.google.com:444/x",
            "https://example.com/tasks.google.com",
            "javascript:alert(1)",
            "",
        ] {
            assert_eq!(link_to_open(Some(odd)), TASKS_HOME, "{odd}");
        }
        assert_eq!(link_to_open(None), TASKS_HOME);
    }

    #[test]
    fn the_list_of_a_new_task_is_read_from_its_self_link() {
        let value = json!({ "selfLink": "https://www.googleapis.com/tasks/v1/lists/MDk5NTAx/tasks/dGFzaw" });
        assert_eq!(list_from_self_link(&value).as_deref(), Some("MDk5NTAx"));
        assert_eq!(list_from_self_link(&json!({ "selfLink": "http://127.0.0.1:8789/tasks/v1/lists/a%40b/tasks/t" })).as_deref(), Some("a@b"));
        assert!(list_from_self_link(&json!({ "selfLink": "https://example.com/lists/" })).is_none());
        assert!(list_from_self_link(&json!({})).is_none());
    }

    #[test]
    fn a_lost_add_is_looked_for_among_the_tasks_updated_from_half_a_minute_before() {
        let since = parse_instant("2026-11-12T09:41:30Z").unwrap() + 500;
        assert_eq!(added_query(since), "maxResults=100&showCompleted=true&showHidden=true&showDeleted=false&updatedMin=2026-11-12T09%3A41%3A00Z");
        assert_eq!(added_query(10_000), "maxResults=100&showCompleted=true&showHidden=true&showDeleted=false&updatedMin=1970-01-01T00%3A00%3A00Z");
    }

    fn listed(id: &str, title: &str, due: Option<&str>, updated: &str) -> Value {
        let mut value = json!({ "id": id, "title": title, "status": "needsAction", "updated": updated });
        if let Some(due) = due {
            value["due"] = json!(due);
        }
        value
    }

    #[test]
    fn the_task_a_lost_add_made_is_the_last_updated_with_its_name_and_date_that_is_not_known() {
        let day = DueInput { date: "2026-12-05".into(), timezone: None, string: None, lang: None, is_recurring: false };
        let mut completed = listed("t-done", "Pick up the parcel", Some("2026-12-05T00:00:00.000Z"), "2026-11-12T09:42:10.250Z");
        completed["status"] = json!("completed");
        let mut deleted = listed("t-deleted", "Pick up the parcel", Some("2026-12-05T00:00:00.000Z"), "2026-11-12T09:50:00.000Z");
        deleted["deleted"] = json!(true);
        let items = vec![
            listed("t-known", "Pick up the parcel", Some("2026-12-05T00:00:00.000Z"), "2026-11-12T09:59:00.000Z"),
            listed("t-other-day", "Pick up the parcel", Some("2026-12-06T00:00:00.000Z"), "2026-11-12T09:58:00.000Z"),
            listed("t-other-name", "Pick up the parcel!", Some("2026-12-05T00:00:00.000Z"), "2026-11-12T09:57:00.000Z"),
            deleted,
            listed("t-older", "Pick up the parcel", Some("2026-12-05T00:00:00.000Z"), "2026-11-12T09:42:10.000Z"),
            completed,
            listed("t-undated", "Pick up the parcel", None, "2026-11-12T09:41:00.000Z"),
        ];
        let known: HashSet<String> = ["t-known".to_string()].into();
        // The newest by `updated`, to the millisecond; completed by now still counts.
        let found = added_item(&items, "Pick up the parcel", Some(&day), &known).unwrap();
        assert_eq!(found["id"], "t-done");
        // An add without a date takes a task whatever its date: one may have been given elsewhere.
        assert_eq!(added_item(&items, "Pick up the parcel", None, &known).unwrap()["id"], "t-other-day");
        assert_eq!(added_item(&items, "Pick up the parcel!", None, &known).unwrap()["id"], "t-other-name");
        assert!(added_item(&items, "Pick up the parcel", Some(&DueInput { date: "2026-12-07".into(), ..day.clone() }), &known).is_none());
        // A date the add cannot send: it made nothing.
        assert!(added_item(&items, "Pick up the parcel", Some(&DueInput { date: "soon".into(), ..day.clone() }), &known).is_none());
        // Updated at the same moment: the first listed, where an added task goes.
        let twins = [listed("t-top", "Same", None, "2026-11-12T09:42:00.000Z"), listed("t-below", "Same", None, "2026-11-12T09:42:00.000Z")];
        assert_eq!(added_item(&twins, "Same", None, &HashSet::new()).unwrap()["id"], "t-top");
        assert!(added_item(&[json!({ "title": "Same" })], "Same", None, &HashSet::new()).is_none());
        assert!(added_item(&[], "Same", None, &HashSet::new()).is_none());
    }

    #[test]
    fn the_cursor_reads_back_what_it_wrote() {
        let cursor = Cursor { full_ms: 1_762_900_000_000, since_ms: 1_762_900_100_000 };
        assert_eq!(cursor.text(), "gtasks1|full=1762900000000|since=2025-11-11T22:28:20Z");
        assert_eq!(Cursor::parse(&cursor.text()), Some(cursor));
        for odd in ["*", "", "notion1|full=1|since=2026-11-11T21:13:00Z", "gtasks1|full=x|since=2026-11-11T21:13:00Z", "gtasks1|full=1", "gtasks1|full=1|since=2026-11-11T21:13:00Z|more"] {
            assert_eq!(Cursor::parse(odd), None, "{odd}");
        }
    }
}
