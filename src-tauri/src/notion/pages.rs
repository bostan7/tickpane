//! Notion pages as tasks: reading a page through the mapping, the filters
//! that ask for open, changed and completed pages, the bodies that change or
//! add a page, the search for a page an add made when its answer was lost,
//! and the cursor the source hands the core.

use std::collections::HashSet;

use serde_json::{json, Map, Value};

use super::blocks::plain_of;
use super::dates::{self, NotionDate, Wall};
use super::mapping::{same_id, Schema};
use crate::source::model::{format_instant, parse_instant, Label, Project, Task};
use crate::source::notion::{DoneMapping, NotionMapping, ProjectKind};
use crate::source::{ChangeKind, NewTask};

/// A full read is made at least this often, for what an incremental one cannot see.
pub const FULL_EVERY_MS: u64 = 10 * 60 * 1000;
/// Notion rounds `last_edited_time` down to the minute; an incremental read
/// goes back this far before the last one.
pub const OVERLAP_MS: u64 = 2 * 60 * 1000;
/// Notion's limit for one piece of rich text, in UTF-16 code units.
const MAX_TITLE: usize = 2_000;
const PAGE_SIZE: u32 = 100;
/// The search for a page a lost add made asks for this many at a time:
/// the newest come first, and the page wanted is almost always the first.
pub const ADDED_PAGE_SIZE: u32 = 10;
/// Notion's `created_time` is to the minute, rounded down.
const MINUTE_MS: u64 = 60_000;

/// Where the reads have got to: when the last full read was made (by this
/// PC's clock) and from when changes are to be read (by Notion's).
/// `notion1|full=<ms>|since=<RFC3339>`; opaque to the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub full_ms: u64,
    pub since_ms: u64,
}

impl Cursor {
    pub fn parse(text: &str) -> Option<Cursor> {
        let mut parts = text.split('|');
        if parts.next()? != "notion1" {
            return None;
        }
        let (mut full_ms, mut since_ms) = (None, None);
        for part in parts {
            match part.split_once('=')? {
                ("full", value) => full_ms = Some(value.parse().ok()?),
                ("since", value) => since_ms = Some(parse_instant(value)?),
                _ => return None,
            }
        }
        Some(Cursor { full_ms: full_ms?, since_ms: since_ms? })
    }

    pub fn text(&self) -> String {
        format!("notion1|full={}|since={}", self.full_ms, format_instant(self.since_ms))
    }

    /// Whether the next read must be a full one, at `now_ms` by this PC's clock.
    pub fn full_due(&self, now_ms: u64) -> bool {
        now_ms < self.full_ms || now_ms - self.full_ms >= FULL_EVERY_MS
    }
}

/// A list Notion returns: its results, and the cursor for more when there are more.
pub struct List {
    pub results: Vec<Value>,
    pub next: Option<String>,
}

pub fn list_of(text: &str) -> Result<List, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| format!("its answer could not be read ({error})"))?;
    let results = value.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    let more = value.get("has_more").and_then(Value::as_bool).unwrap_or(false);
    let next = value.get("next_cursor").and_then(Value::as_str).filter(|next| more && !next.is_empty()).map(str::to_string);
    Ok(List { results, next })
}

/// A property's value in a page, found by the property's id.
fn value<'a>(page: &'a Value, id: &str) -> Option<&'a Value> {
    page.get("properties")?.as_object()?.values().find(|property| property.get("id").and_then(Value::as_str).is_some_and(|found| same_id(found, id)))
}

fn rich(value: Option<&Value>) -> String {
    value.and_then(Value::as_array).map(|items| items.iter().map(plain_of).collect()).unwrap_or_default()
}

/// A page with no name shows as Notion shows it, rather than as an empty row.
fn named(title: String) -> String {
    if title.trim().is_empty() {
        "Untitled".to_string()
    } else {
        title
    }
}

/// Whether a page holds every property the mapping reads, each of the type
/// it was mapped as, as every page of the mapped database does. One that does
/// not was read after the database changed (a mapped property deleted or
/// given another type), which only a fresh look at the schema can say.
pub fn has_mapped_properties(page: &Value, mapping: &NotionMapping) -> bool {
    let (done, done_type) = match &mapping.done {
        DoneMapping::Checkbox { property } => (property, "checkbox"),
        DoneMapping::Status { property, .. } => (property, "status"),
    };
    let mut wanted: Vec<(&str, &str)> = vec![(mapping.title.id.as_str(), "title"), (mapping.date.id.as_str(), "date"), (done.id.as_str(), done_type)];
    if let Some(priority) = &mapping.priority {
        wanted.push((priority.property.id.as_str(), "select"));
    }
    if let Some(project) = &mapping.project {
        wanted.push((project.property.id.as_str(), if project.kind == ProjectKind::Select { "select" } else { "relation" }));
    }
    if let Some(tags) = &mapping.tags {
        wanted.push((tags.property.id.as_str(), "multi_select"));
    }
    wanted.iter().all(|(id, kind)| {
        value(page, id).is_some_and(|property| property.get("type").and_then(Value::as_str).is_none_or(|found| found == *kind))
    })
}

/// The page's title, whatever the title property is called.
pub fn title_of(page: &Value) -> String {
    page.get("properties")
        .and_then(Value::as_object)
        .and_then(|properties| properties.values().find(|property| property.get("type").and_then(Value::as_str) == Some("title")))
        .map(|property| rich(property.get("title")))
        .unwrap_or_default()
}

/// A page as a task, with its date as Notion wrote it (for keeping an end
/// date when the date is changed). `None` for something that is no page.
pub fn task_of(page: &Value, mapping: &NotionMapping) -> Option<(Task, Option<NotionDate>)> {
    let id = page.get("id")?.as_str()?.to_string();
    let date: Option<NotionDate> = value(page, &mapping.date.id).and_then(|value| value.get("date")).and_then(|date| serde_json::from_value(date.clone()).ok());
    let done = match &mapping.done {
        DoneMapping::Checkbox { property } => value(page, &property.id).and_then(|value| value.get("checkbox")).and_then(Value::as_bool).unwrap_or(false),
        DoneMapping::Status { property, done_option_ids, .. } => value(page, &property.id)
            .and_then(|value| value.pointer("/status/id"))
            .and_then(Value::as_str)
            .is_some_and(|option| done_option_ids.iter().any(|done| done == option)),
    };
    let priority = mapping
        .priority
        .as_ref()
        .and_then(|priority| {
            let option = value(page, &priority.property.id)?.pointer("/select/id")?.as_str()?;
            priority.levels.iter().find(|level| level.option_id == option).map(|level| 5 - level.level.clamp(1, 4))
        })
        .unwrap_or(1);
    let project_id = mapping.project.as_ref().and_then(|project| {
        let value = value(page, &project.property.id)?;
        let id = match project.kind {
            ProjectKind::Select => value.pointer("/select/id"),
            ProjectKind::Relation => value.pointer("/relation/0/id"),
        };
        id.and_then(Value::as_str).map(str::to_string)
    });
    let labels = mapping
        .tags
        .as_ref()
        .and_then(|tags| value(page, &tags.property.id)?.get("multi_select")?.as_array().cloned())
        .map(|options| options.iter().filter_map(|option| option.get("name")?.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let flag = |name: &str| page.get(name).and_then(Value::as_bool).unwrap_or(false);
    // The order of the full read, which is by creation: kept the same when
    // the page comes again in an incremental read. Notion's created_time is
    // to the minute.
    let created = page.get("created_time").and_then(Value::as_str).and_then(parse_instant).map_or(0, |ms| (ms / 60_000) as i64);
    let task = Task {
        id,
        content: named(rich(value(page, &mapping.title.id).and_then(|value| value.get("title")))),
        description: String::new(),
        project_id,
        section_id: None,
        parent_id: None,
        child_order: created,
        day_order: 0,
        priority,
        due: date.as_ref().and_then(dates::due_of),
        labels,
        checked: done,
        is_deleted: flag("in_trash") || flag("archived"),
    };
    Some((task, date))
}

/// A Notion colour as the nearest name of the palette the page knows (Todoist's).
pub fn color_of(notion: &str) -> &'static str {
    match notion.trim_end_matches("_background") {
        "gray" => "grey",
        "brown" => "taupe",
        "orange" => "orange",
        "yellow" => "yellow",
        "green" => "green",
        "blue" => "blue",
        "purple" => "grape",
        "pink" => "magenta",
        "red" => "red",
        _ => "charcoal",
    }
}

fn project(id: &str, name: &str, color: &str, order: usize) -> Project {
    Project {
        id: id.to_string(),
        name: name.to_string(),
        color: color.to_string(),
        parent_id: None,
        child_order: order as i64,
        inbox_project: false,
        is_archived: false,
        is_deleted: false,
    }
}

/// The projects of a select property: its options.
pub fn select_projects(schema: &Schema, mapping: &NotionMapping) -> Vec<Project> {
    let Some(project) = mapping.project.as_ref().filter(|project| project.kind == ProjectKind::Select) else {
        return Vec::new();
    };
    let options = schema.property(&project.property.id).map(|property| property.options.as_slice()).unwrap_or_default();
    options.iter().enumerate().map(|(order, option)| self::project(&option.id, &option.name, color_of(&option.color), order)).collect()
}

/// The projects of a relation: the pages of the data source it points to.
pub fn related_projects(pages: &[Value]) -> Vec<Project> {
    pages
        .iter()
        .filter(|page| !page.get("in_trash").and_then(Value::as_bool).unwrap_or(false))
        .filter_map(|page| page.get("id")?.as_str().map(|id| (id, title_of(page))))
        .enumerate()
        .map(|(order, (id, title))| project(id, if title.trim().is_empty() { "Untitled" } else { title.trim() }, "charcoal", order))
        .collect()
}

/// The labels: the options of the multi-select property.
pub fn labels_of(schema: &Schema, mapping: &NotionMapping) -> Vec<Label> {
    let Some(tags) = &mapping.tags else {
        return Vec::new();
    };
    let options = schema.property(&tags.property.id).map(|property| property.options.as_slice()).unwrap_or_default();
    options
        .iter()
        .map(|option| Label { id: option.id.clone(), name: option.name.clone(), color: color_of(&option.color).to_string(), is_deleted: false })
        .collect()
}

/// One condition on the done property: done, or not.
fn done_is(done_mapping: &DoneMapping, schema: &Schema, done: bool) -> Result<Value, String> {
    match done_mapping {
        DoneMapping::Checkbox { property } => Ok(json!({ "property": property.id, "checkbox": { "equals": done } })),
        DoneMapping::Status { property, done_option_ids, .. } => {
            // A status filter compares the options' names, which can change: looked up now.
            let names = done_option_ids
                .iter()
                .map(|id| schema.option_name(&property.id, id).map(str::to_string))
                .collect::<Option<Vec<String>>>()
                .ok_or_else(|| format!("An option chosen for “{}” is no longer in the Notion database “{}”.", property.name, schema.name))?;
            let operator = if done { "equals" } else { "does_not_equal" };
            let mut each: Vec<Value> = names
                .iter()
                .map(|name| {
                    let mut condition = Map::new();
                    condition.insert(operator.to_string(), json!(name));
                    json!({ "property": property.id, "status": condition })
                })
                .collect();
            if each.len() == 1 {
                return Ok(each.remove(0));
            }
            // Done is any of them; open is none of them.
            let mut compound = Map::new();
            compound.insert(if done { "or" } else { "and" }.to_string(), Value::Array(each));
            Ok(Value::Object(compound))
        }
    }
}

/// The open pages.
pub fn open_filter(mapping: &NotionMapping, schema: &Schema) -> Result<Value, String> {
    done_is(&mapping.done, schema, false)
}

/// The pages edited from `since_ms` on, done or not, so that a page completed elsewhere leaves.
pub fn changed_filter(since_ms: u64) -> Value {
    json!({ "timestamp": "last_edited_time", "last_edited_time": { "on_or_after": format_instant(since_ms) } })
}

/// The done pages last edited from `since_ms` (included) to `until_ms` (left out).
pub fn completed_filter(mapping: &NotionMapping, schema: &Schema, since_ms: u64, until_ms: u64) -> Result<Value, String> {
    let done = done_is(&mapping.done, schema, true)?;
    Ok(json!({ "and": [
        done,
        { "timestamp": "last_edited_time", "last_edited_time": { "on_or_after": format_instant(since_ms) } },
        { "timestamp": "last_edited_time", "last_edited_time": { "before": format_instant(until_ms) } },
    ] }))
}

/// Oldest first, which is the order the tasks are numbered in.
pub fn by_creation() -> Value {
    json!([{ "timestamp": "created_time", "direction": "ascending" }])
}

/// Newest first, so that what a limit leaves out is the oldest.
pub fn by_edit_newest_first() -> Value {
    json!([{ "timestamp": "last_edited_time", "direction": "descending" }])
}

pub fn query_body(filter: Option<&Value>, sorts: &Value, cursor: Option<&str>) -> Value {
    let mut body = Map::new();
    if let Some(filter) = filter {
        body.insert("filter".into(), filter.clone());
    }
    body.insert("sorts".into(), sorts.clone());
    body.insert("page_size".into(), json!(PAGE_SIZE));
    if let Some(cursor) = cursor {
        body.insert("start_cursor".into(), json!(cursor));
    }
    Value::Object(body)
}

/// The value that marks a page done or open.
fn done_value(done_mapping: &DoneMapping, done: bool) -> Value {
    match done_mapping {
        DoneMapping::Checkbox { .. } => json!({ "checkbox": done }),
        DoneMapping::Status { set_done_option_id, set_open_option_id, .. } => {
            json!({ "status": { "id": if done { set_done_option_id } else { set_open_option_id } } })
        }
    }
}

fn done_property(done_mapping: &DoneMapping) -> &str {
    match done_mapping {
        DoneMapping::Checkbox { property } | DoneMapping::Status { property, .. } => &property.id,
    }
}

fn title_value(text: &str) -> Result<Value, String> {
    let length = text.encode_utf16().count();
    if length > MAX_TITLE {
        return Err(format!("Notion takes names of up to 2,000 characters, and this one has {length}."));
    }
    Ok(json!({ "title": [{ "text": { "content": text } }] }))
}

/// The option for a priority as the apps number it (4 is P1): refused when
/// no option stands for that level, except that P4 with none clears it.
fn priority_value(mapping: &NotionMapping, priority: u8) -> Result<(String, Value), String> {
    let Some(mapped) = &mapping.priority else {
        return Err("Priorities are not mapped to a property of this Notion database.".to_string());
    };
    let level = 5 - priority.clamp(1, 4);
    let value = match mapped.levels.iter().find(|each| each.level == level) {
        Some(each) => json!({ "select": { "id": each.option_id } }),
        None if level == 4 => json!({ "select": null }),
        None => return Err(format!("No option of “{}” stands for P{level}.", mapped.property.name)),
    };
    Ok((mapped.property.id.clone(), value))
}

fn project_value(mapping: &NotionMapping, project_id: &str) -> Result<(String, Value), String> {
    let Some(project) = &mapping.project else {
        return Err("Projects are not mapped to a property of this Notion database.".to_string());
    };
    let value = match project.kind {
        ProjectKind::Select => json!({ "select": { "id": project_id } }),
        ProjectKind::Relation => json!({ "relation": [{ "id": project_id }] }),
    };
    Ok((project.property.id.clone(), value))
}

/// The page a change is made to.
pub fn page_of(change: &ChangeKind) -> &str {
    match change {
        ChangeKind::Close { task_id }
        | ChangeKind::Update { task_id, .. }
        | ChangeKind::Move { task_id, .. }
        | ChangeKind::Uncomplete { task_id }
        | ChangeKind::UncompleteOccurrence { task_id, .. } => task_id,
    }
}

/// Whether a change gives the page a new date, for which its old end must be known.
pub fn sets_a_date(change: &ChangeKind) -> bool {
    matches!(change, ChangeKind::Update { due: Some(Some(_)), .. })
}

/// The body of the `PATCH /v1/pages/{id}` that makes a change. `old_date` is
/// the page's date as it is; `offset_at` the PC's UTC offset at a wall time.
/// The error is a sentence for the user: the change cannot be made.
pub fn change_body(change: &ChangeKind, mapping: &NotionMapping, old_date: Option<&NotionDate>, offset_at: &dyn Fn(&Wall) -> Option<i32>) -> Result<Value, String> {
    let mut properties = Map::new();
    match change {
        ChangeKind::Close { .. } => {
            properties.insert(done_property(&mapping.done).to_string(), done_value(&mapping.done, true));
        }
        // Notion has no repeating tasks: taking back one occurrence opens the page again.
        ChangeKind::Uncomplete { .. } | ChangeKind::UncompleteOccurrence { .. } => {
            properties.insert(done_property(&mapping.done).to_string(), done_value(&mapping.done, false));
        }
        ChangeKind::Update { content, priority, due, .. } => {
            if let Some(content) = content {
                properties.insert(mapping.title.id.clone(), title_value(content)?);
            }
            if let Some(priority) = priority {
                let (id, value) = priority_value(mapping, *priority)?;
                properties.insert(id, value);
            }
            match due {
                Some(Some(due)) => {
                    let date = dates::date_value(due, old_date, offset_at)?;
                    properties.insert(mapping.date.id.clone(), json!({ "date": date }));
                }
                Some(None) => {
                    properties.insert(mapping.date.id.clone(), json!({ "date": null }));
                }
                None => {}
            }
        }
        ChangeKind::Move { project_id, .. } => {
            let (id, value) = project_value(mapping, project_id)?;
            properties.insert(id, value);
        }
    }
    Ok(json!({ "properties": properties }))
}

/// The body of the `POST /v1/pages` that adds a task: its name, its date when
/// it has one, open, and in its project when it has one and projects are mapped.
pub fn create_body(task: &NewTask, mapping: &NotionMapping, offset_at: &dyn Fn(&Wall) -> Option<i32>) -> Result<Value, String> {
    let mut properties = Map::new();
    properties.insert(mapping.title.id.clone(), title_value(task.text.trim())?);
    properties.insert(done_property(&mapping.done).to_string(), done_value(&mapping.done, false));
    if let Some(due) = &task.due {
        let date = dates::date_value(due, None, offset_at)?;
        properties.insert(mapping.date.id.clone(), json!({ "date": date }));
    }
    if let (Some(project_id), Some(_)) = (task.project_id.as_deref().filter(|id| !id.is_empty()), &mapping.project) {
        let (id, value) = project_value(mapping, project_id)?;
        properties.insert(id, value);
    }
    // A priority only when an option stands for its level; none mapped, or no option, is left out silently.
    if let Some(priority) = task.priority {
        if let Ok((id, value)) = priority_value(mapping, priority) {
            if !value["select"].is_null() {
                properties.insert(id, value);
            }
        }
    }
    // Labels by name, when a multi-select is mapped for them.
    if let Some(tags) = &mapping.tags {
        let names: Vec<Value> = task.labels.iter().map(|label| label.trim()).filter(|label| !label.is_empty()).map(|label| json!({ "name": label })).collect();
        if !names.is_empty() {
            properties.insert(tags.property.id.clone(), json!({ "multi_select": names }));
        }
    }
    Ok(json!({
        "parent": { "type": "data_source_id", "data_source_id": mapping.data_source_id },
        "properties": properties,
    }))
}

/// From when a page made by an add first tried at `since_ms` or later can
/// show as created: Notion keeps `created_time` to the minute, rounded down,
/// so from the start of that minute.
pub fn added_since(since_ms: u64) -> u64 {
    since_ms - since_ms % MINUTE_MS
}

/// One page of the search for the page an add of `text` may have made:
/// pages named `text` exactly, created from `since_ms` on (to the minute),
/// the newest first, a few at a time. `text` is the name as the add sends it.
pub fn added_query_body(mapping: &NotionMapping, text: &str, since_ms: u64, cursor: Option<&str>) -> Value {
    let mut body = json!({
        "filter": { "and": [
            { "property": mapping.title.id, "title": { "equals": text } },
            { "timestamp": "created_time", "created_time": { "on_or_after": format_instant(added_since(since_ms)) } },
        ] },
        "sorts": [{ "timestamp": "created_time", "direction": "descending" }],
        "page_size": ADDED_PAGE_SIZE,
    });
    if let Some(cursor) = cursor {
        body["start_cursor"] = json!(cursor);
    }
    body
}

/// Whether two of Notion's ids are the same, with or without their dashes.
pub fn same_notion_id(a: &str, b: &str) -> bool {
    a.replace('-', "").eq_ignore_ascii_case(&b.replace('-', ""))
}

/// Of the pages that search found, in its order (the newest first), the one
/// the add made: named `text` exactly (Notion's `equals` may be looser), made
/// by this integration (`bot`, the id of `GET /v1/users/me`; not checked when
/// it could not be read), none of the `known` tasks, and readable through the
/// mapping. A page that is done or in the trash by now counts too: it was
/// made, and must not be made again.
pub fn added_page(pages: &[Value], mapping: &NotionMapping, text: &str, bot: Option<&str>, known: &HashSet<String>) -> Option<(Task, Option<NotionDate>)> {
    pages
        .iter()
        .filter(|page| rich(value(page, &mapping.title.id).and_then(|value| value.get("title"))) == text)
        .filter(|page| bot.is_none_or(|bot| page.pointer("/created_by/id").and_then(Value::as_str).is_some_and(|maker| same_notion_id(maker, bot))))
        .filter_map(|page| task_of(page, mapping))
        .find(|(task, _)| !known.contains(&task.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notion::mapping::{schema_of, suggest, tests::BOARD, tests::TASKS};
    use crate::source::model::DueInput;
    use crate::source::notion::{PriorityLevel, PriorityMapping, PropertyRef};
    use crate::source::Change;

    fn tasks() -> (Schema, NotionMapping) {
        let schema = schema_of(TASKS).unwrap();
        let mapping = suggest(&schema).0;
        (schema, mapping)
    }

    fn board() -> (Schema, NotionMapping) {
        let schema = schema_of(BOARD).unwrap();
        let mapping = suggest(&schema).0;
        (schema, mapping)
    }

    fn rich(text: &str) -> Value {
        json!([{ "type": "text", "text": { "content": text, "link": null }, "plain_text": text, "href": null }])
    }

    /// A page of "Tasks" as Notion returns it: properties keyed by name, each with its id.
    fn page(id: &str, title: Value, date: Value, done: bool, extra: Value) -> Value {
        let mut page = json!({
            "object": "page", "id": id, "created_time": "2026-11-08T10:15:00.000Z", "last_edited_time": "2026-11-11T09:01:00.000Z",
            "in_trash": false, "archived": false,
            "parent": { "type": "data_source_id", "data_source_id": "ds-tasks" },
            "properties": {
                "Name": { "id": "title", "type": "title", "title": title },
                "Due": { "id": "%3AUPp", "type": "date", "date": date },
                "Done": { "id": "Kq%7BN", "type": "checkbox", "checkbox": done },
                "Priority": { "id": "r%40Bd", "type": "select", "select": null },
                "Project": { "id": "h%5DwZ", "type": "select", "select": null },
                "Tags": { "id": "%3FmLs", "type": "multi_select", "multi_select": [] },
                "Notes": { "id": "pXe~", "type": "rich_text", "rich_text": rich("A note") }
            },
            "url": "https://www.notion.so/x"
        });
        for (name, value) in extra.as_object().unwrap() {
            if name == "in_trash" || name == "archived" {
                page[name] = value.clone();
            } else {
                let kind = page["properties"][name]["type"].as_str().unwrap().to_string();
                page["properties"][name][kind] = value.clone();
            }
        }
        page
    }

    const PAGE_ID: &str = "1429989f-e8ac-4eff-bc8f-57f56486db54";

    #[test]
    fn a_page_reads_as_a_task() {
        let (_, mapping) = tasks();
        let renew = page(
            PAGE_ID,
            rich("Renew passport"),
            json!({ "start": "2026-11-09", "end": null, "time_zone": null }),
            false,
            json!({
                "Priority": { "id": "o-urg", "name": "Urgent", "color": "red" },
                "Project": { "id": "o-home", "name": "Home", "color": "green" },
                "Tags": [{ "id": "o-phone", "name": "phone", "color": "red" }, { "id": "o-pc", "name": "computer", "color": "gray" }]
            }),
        );
        let (task, date) = task_of(&renew, &mapping).unwrap();
        assert_eq!(task.id, PAGE_ID);
        assert_eq!(task.content, "Renew passport");
        assert_eq!(task.description, "");
        assert_eq!(task.priority, 4);
        assert_eq!(task.project_id.as_deref(), Some("o-home"));
        assert_eq!(task.labels, ["phone", "computer"]);
        assert_eq!((task.section_id, task.parent_id), (None, None));
        assert_eq!(task.due.as_ref().unwrap().date, "2026-11-09");
        assert!(!task.due.as_ref().unwrap().is_recurring);
        assert!(!task.checked && !task.is_deleted);
        assert_eq!(task.child_order, (parse_instant("2026-11-08T10:15:00Z").unwrap() / 60_000) as i64);
        assert_eq!(date.unwrap().start, "2026-11-09");

        // Each level its priority; an option no level stands for, or none, is normal.
        let level = |option: &str| task_of(&page(PAGE_ID, rich("x"), Value::Null, false, json!({ "Priority": { "id": option } })), &mapping).unwrap().0.priority;
        assert_eq!([level("o-urg"), level("o-hi"), level("o-med"), level("o-lo"), level("o-other")], [4, 3, 2, 1, 1]);
    }

    #[test]
    fn every_kind_of_date_and_none_read_as_the_page_expects() {
        let (_, mapping) = tasks();
        let due = |date: Value| task_of(&page(PAGE_ID, rich("x"), date, false, json!({})), &mapping).unwrap().0.due;
        assert_eq!(due(Value::Null), None);
        assert_eq!(due(json!({ "start": "2026-11-12T09:30:00.000+01:00", "end": null, "time_zone": null })).unwrap().date, "2026-11-12T09:30:00.000+01:00");
        let zoned = due(json!({ "start": "2026-11-12T10:00:00.000", "end": null, "time_zone": "Europe/Madrid" })).unwrap();
        assert_eq!((zoned.date.as_str(), zoned.timezone.as_deref()), ("2026-11-12T10:00:00.000", Some("Europe/Madrid")));
        // A range shows as its start, and the end is kept for later.
        let range = page(PAGE_ID, rich("x"), json!({ "start": "2026-11-12", "end": "2026-11-14", "time_zone": null }), false, json!({}));
        let (task, date) = task_of(&range, &mapping).unwrap();
        assert_eq!(task.due.unwrap().date, "2026-11-12");
        assert_eq!(date.unwrap().end.as_deref(), Some("2026-11-14"));
        assert_eq!(due(json!({ "start": "garbage" })), None);
    }

    #[test]
    fn a_page_read_after_a_mapped_property_was_deleted_or_retyped_does_not_fit() {
        let (_, mapping) = tasks();
        let whole = page(PAGE_ID, rich("Call"), json!({ "start": "2026-11-12" }), false, json!({}));
        assert!(has_mapped_properties(&whole, &mapping));

        let mut no_date = whole.clone();
        no_date["properties"].as_object_mut().unwrap().remove("Due");
        assert!(!has_mapped_properties(&no_date, &mapping));

        let mut retyped = whole.clone();
        retyped["properties"]["Due"] = json!({ "id": "%3AUPp", "type": "rich_text", "rich_text": [] });
        assert!(!has_mapped_properties(&retyped, &mapping));

        // A property the mapping does not use may come and go.
        let mut fewer = whole.clone();
        fewer["properties"].as_object_mut().unwrap().remove("Notes");
        assert!(has_mapped_properties(&fewer, &mapping));
    }

    #[test]
    fn an_empty_title_a_done_page_and_a_trashed_one() {
        let (_, mapping) = tasks();
        let empty = task_of(&page(PAGE_ID, json!([]), Value::Null, false, json!({})), &mapping).unwrap().0;
        // Shown as Notion shows it, not as an empty row.
        assert_eq!(empty.content, "Untitled");
        let blank = task_of(&page(PAGE_ID, rich("   "), Value::Null, false, json!({})), &mapping).unwrap().0;
        assert_eq!(blank.content, "Untitled");
        // Rich text in several pieces is read whole.
        let pieces = json!([{ "plain_text": "Reply to " }, { "plain_text": "Maria", "annotations": { "bold": true } }, { "text": { "content": " now" } }]);
        assert_eq!(task_of(&page(PAGE_ID, pieces, Value::Null, false, json!({})), &mapping).unwrap().0.content, "Reply to Maria now");
        assert!(task_of(&page(PAGE_ID, rich("x"), Value::Null, true, json!({})), &mapping).unwrap().0.checked);
        assert!(task_of(&page(PAGE_ID, rich("x"), Value::Null, false, json!({ "in_trash": true })), &mapping).unwrap().0.is_deleted);
        assert!(task_of(&page(PAGE_ID, rich("x"), Value::Null, false, json!({ "archived": true })), &mapping).unwrap().0.is_deleted);
        assert!(task_of(&json!({ "object": "list" }), &mapping).is_none());
        // A property that has gone from the page reads as empty.
        let mut bare = page(PAGE_ID, rich("x"), Value::Null, false, json!({}));
        bare["properties"].as_object_mut().unwrap().clear();
        let task = task_of(&bare, &mapping).unwrap().0;
        assert_eq!((task.content.as_str(), task.checked, task.priority, task.labels.len()), ("Untitled", false, 1, 0));
        assert!(!has_mapped_properties(&bare, &mapping));
    }

    fn board_page(status: &str, relation: Value) -> Value {
        json!({
            "object": "page", "id": PAGE_ID, "created_time": "2026-11-08T10:15:00.000Z", "in_trash": false,
            "properties": {
                "Task": { "id": "title", "type": "title", "title": rich("Book the venue") },
                "When": { "id": "Wd%3Cq", "type": "date", "date": null },
                "Status": { "id": "sT%60k", "type": "status", "status": { "id": status, "name": "?", "color": "default" } },
                "Project": { "id": "Rj%5Eb", "type": "relation", "relation": relation, "has_more": false }
            }
        })
    }

    #[test]
    fn done_by_status_and_a_project_by_relation() {
        let (_, mapping) = board();
        let read = |status: &str| task_of(&board_page(status, json!([])), &mapping).unwrap().0;
        assert!(!read("s-ns").checked && !read("s-doing").checked);
        assert!(read("s-done").checked && read("s-arch").checked);
        let with = task_of(&board_page("s-ns", json!([{ "id": "p-1" }, { "id": "p-2" }])), &mapping).unwrap().0;
        assert_eq!(with.project_id.as_deref(), Some("p-1"));
        assert_eq!(read("s-ns").project_id, None);
        assert_eq!(with.priority, 1);
        assert!(with.labels.is_empty());
    }

    #[test]
    fn projects_and_labels_come_from_options_and_related_pages() {
        let (schema, mapping) = tasks();
        let projects = select_projects(&schema, &mapping);
        let shown: Vec<(&str, &str, &str, i64)> = projects.iter().map(|p| (p.id.as_str(), p.name.as_str(), p.color.as_str(), p.child_order)).collect();
        assert_eq!(shown, [("o-home", "Home", "green", 0), ("o-work", "Work", "blue", 1), ("o-err", "Errands", "grape", 2)]);
        let labels = labels_of(&schema, &mapping);
        let shown: Vec<(&str, &str, &str)> = labels.iter().map(|l| (l.id.as_str(), l.name.as_str(), l.color.as_str())).collect();
        assert_eq!(shown, [("o-phone", "phone", "red"), ("o-pc", "computer", "grey")]);
        assert!(select_projects(&schema, &NotionMapping { project: None, ..mapping.clone() }).is_empty());
        assert!(labels_of(&schema, &NotionMapping { tags: None, ..mapping }).is_empty());

        let related = vec![
            json!({ "id": "p-1", "properties": { "Name": { "id": "title", "type": "title", "title": rich("Website launch") } } }),
            json!({ "id": "p-2", "properties": { "Name": { "id": "title", "type": "title", "title": [] } } }),
            json!({ "id": "p-3", "in_trash": true, "properties": {} }),
        ];
        let projects = related_projects(&related);
        let shown: Vec<(&str, &str, &str)> = projects.iter().map(|p| (p.id.as_str(), p.name.as_str(), p.color.as_str())).collect();
        assert_eq!(shown, [("p-1", "Website launch", "charcoal"), ("p-2", "Untitled", "charcoal")]);
        let (board_schema, board_mapping) = board();
        assert!(select_projects(&board_schema, &board_mapping).is_empty());
    }

    #[test]
    fn notion_colours_become_the_palette_the_page_knows() {
        let pairs = [
            ("gray", "grey"), ("brown", "taupe"), ("orange", "orange"), ("yellow", "yellow"), ("green", "green"), ("blue", "blue"),
            ("purple", "grape"), ("pink", "magenta"), ("red", "red"), ("default", "charcoal"), ("blue_background", "blue"), ("teal", "charcoal"),
        ];
        for (notion, palette) in pairs {
            assert_eq!(color_of(notion), palette, "{notion}");
        }
    }

    #[test]
    fn the_filters_ask_for_open_changed_and_completed_pages() {
        let (schema, mapping) = tasks();
        assert_eq!(open_filter(&mapping, &schema).unwrap(), json!({ "property": "Kq%7BN", "checkbox": { "equals": false } }));
        let since = parse_instant("2026-11-11T09:00:00Z").unwrap();
        assert_eq!(changed_filter(since), json!({ "timestamp": "last_edited_time", "last_edited_time": { "on_or_after": "2026-11-11T09:00:00Z" } }));
        let until = parse_instant("2026-11-12T10:00:00Z").unwrap();
        assert_eq!(
            completed_filter(&mapping, &schema, since, until).unwrap(),
            json!({ "and": [
                { "property": "Kq%7BN", "checkbox": { "equals": true } },
                { "timestamp": "last_edited_time", "last_edited_time": { "on_or_after": "2026-11-11T09:00:00Z" } },
                { "timestamp": "last_edited_time", "last_edited_time": { "before": "2026-11-12T10:00:00Z" } }
            ] })
        );

        // A status is compared by the names of its options, as they are now.
        let (schema, mapping) = board();
        assert_eq!(
            open_filter(&mapping, &schema).unwrap(),
            json!({ "and": [
                { "property": "sT%60k", "status": { "does_not_equal": "Done" } },
                { "property": "sT%60k", "status": { "does_not_equal": "Archived" } }
            ] })
        );
        assert_eq!(
            completed_filter(&mapping, &schema, since, until).unwrap()["and"][0],
            json!({ "or": [
                { "property": "sT%60k", "status": { "equals": "Done" } },
                { "property": "sT%60k", "status": { "equals": "Archived" } }
            ] })
        );
        let mut one = mapping.clone();
        if let DoneMapping::Status { done_option_ids, .. } = &mut one.done {
            done_option_ids.truncate(1);
        }
        assert_eq!(open_filter(&one, &schema).unwrap(), json!({ "property": "sT%60k", "status": { "does_not_equal": "Done" } }));
        if let DoneMapping::Status { done_option_ids, .. } = &mut one.done {
            done_option_ids[0] = "s-gone".into();
        }
        assert_eq!(open_filter(&one, &schema).unwrap_err(), "An option chosen for “Status” is no longer in the Notion database “Board”.");

        assert_eq!(
            query_body(Some(&json!({ "a": 1 })), &by_creation(), Some("c2")),
            json!({ "filter": { "a": 1 }, "sorts": [{ "timestamp": "created_time", "direction": "ascending" }], "page_size": 100, "start_cursor": "c2" })
        );
        assert_eq!(query_body(None, &by_edit_newest_first(), None), json!({ "sorts": [{ "timestamp": "last_edited_time", "direction": "descending" }], "page_size": 100 }));
    }

    fn plus_one(_: &Wall) -> Option<i32> {
        Some(60)
    }

    fn body(change: &Change, mapping: &NotionMapping) -> Result<Value, String> {
        change_body(&change.kind, mapping, None, &plus_one)
    }

    #[test]
    fn each_change_becomes_one_patch_by_property_id() {
        let (_, mapping) = tasks();
        assert_eq!(body(&Change::close("p1"), &mapping).unwrap(), json!({ "properties": { "Kq%7BN": { "checkbox": true } } }));
        assert_eq!(body(&Change::uncomplete("p1"), &mapping).unwrap(), json!({ "properties": { "Kq%7BN": { "checkbox": false } } }));
        let day = DueInput { date: "2026-11-12".into(), timezone: None, string: None, lang: None, is_recurring: false };
        assert_eq!(body(&Change::uncomplete_occurrence("p1", &day), &mapping).unwrap(), json!({ "properties": { "Kq%7BN": { "checkbox": false } } }));

        let rename = Change::update("p1", Some("Call the dentist"), None, None, None).unwrap();
        assert_eq!(body(&rename, &mapping).unwrap(), json!({ "properties": { "title": { "title": [{ "text": { "content": "Call the dentist" } }] } } }));
        let urgent = Change::update("p1", None, None, Some(4), None).unwrap();
        assert_eq!(body(&urgent, &mapping).unwrap(), json!({ "properties": { "r%40Bd": { "select": { "id": "o-urg" } } } }));
        let low = Change::update("p1", None, None, Some(1), None).unwrap();
        assert_eq!(body(&low, &mapping).unwrap(), json!({ "properties": { "r%40Bd": { "select": { "id": "o-lo" } } } }));
        let floating = DueInput { date: "2026-11-12T09:00:00".into(), ..day.clone() };
        let all = Change::update("p1", Some("Call"), None, Some(3), Some(Some(&floating))).unwrap();
        assert_eq!(
            body(&all, &mapping).unwrap(),
            json!({ "properties": {
                "title": { "title": [{ "text": { "content": "Call" } }] },
                "r%40Bd": { "select": { "id": "o-hi" } },
                "%3AUPp": { "date": { "start": "2026-11-12T09:00:00.000+01:00" } }
            } })
        );
        let cleared = Change::update("p1", None, None, None, Some(None)).unwrap();
        assert_eq!(body(&cleared, &mapping).unwrap(), json!({ "properties": { "%3AUPp": { "date": null } } }));
        let moved = Change::move_to_project("p1", "o-work");
        assert_eq!(body(&moved, &mapping).unwrap(), json!({ "properties": { "h%5DwZ": { "select": { "id": "o-work" } } } }));
        assert!(sets_a_date(&all.kind) && !sets_a_date(&cleared.kind) && !sets_a_date(&moved.kind));
        assert_eq!(page_of(&moved.kind), "p1");

        // An end date stays while it is after the new start.
        let old = NotionDate { start: "2026-11-10".into(), end: Some("2026-11-14".into()), time_zone: None };
        let later = Change::update("p1", None, None, None, Some(Some(&day))).unwrap();
        assert_eq!(change_body(&later.kind, &mapping, Some(&old), &plus_one).unwrap()["properties"]["%3AUPp"], json!({ "date": { "start": "2026-11-12", "end": "2026-11-14" } }));
    }

    #[test]
    fn a_status_database_sets_the_chosen_options_and_a_relation_takes_the_page() {
        let (_, mapping) = board();
        assert_eq!(body(&Change::close("p1"), &mapping).unwrap(), json!({ "properties": { "sT%60k": { "status": { "id": "s-done" } } } }));
        assert_eq!(body(&Change::uncomplete("p1"), &mapping).unwrap(), json!({ "properties": { "sT%60k": { "status": { "id": "s-ns" } } } }));
        assert_eq!(body(&Change::move_to_project("p1", "p-2"), &mapping).unwrap(), json!({ "properties": { "Rj%5Eb": { "relation": [{ "id": "p-2" }] } } }));
    }

    #[test]
    fn what_the_mapping_cannot_hold_is_refused_with_a_sentence() {
        let (_, mapping) = board();
        assert_eq!(body(&Change::update("p1", None, None, Some(4), None).unwrap(), &mapping).unwrap_err(), "Priorities are not mapped to a property of this Notion database.");
        let unfiled = NotionMapping { project: None, ..mapping };
        assert_eq!(body(&Change::move_to_project("p1", "p-2"), &unfiled).unwrap_err(), "Projects are not mapped to a property of this Notion database.");

        // A level with no option is refused, except P4, which then clears the priority.
        let (_, mut tasks) = tasks();
        tasks.priority = Some(PriorityMapping { property: PropertyRef { id: "r%40Bd".into(), name: "Priority".into() }, levels: vec![PriorityLevel { option_id: "o-urg".into(), level: 1 }] });
        assert_eq!(body(&Change::update("p1", None, None, Some(3), None).unwrap(), &tasks).unwrap_err(), "No option of “Priority” stands for P2.");
        assert_eq!(body(&Change::update("p1", None, None, Some(1), None).unwrap(), &tasks).unwrap()["properties"]["r%40Bd"], json!({ "select": null }));

        let long = "é".repeat(2_001);
        assert_eq!(body(&Change::update("p1", Some(&long), None, None, None).unwrap(), &tasks).unwrap_err(), "Notion takes names of up to 2,000 characters, and this one has 2001.");
        assert!(body(&Change::update("p1", Some(&"é".repeat(2_000)), None, None, None).unwrap(), &tasks).is_ok());
        // An emoji is two of Notion's characters.
        assert!(body(&Change::update("p1", Some(&"🎉".repeat(1_001)), None, None, None).unwrap(), &tasks).is_err());
        let bad = DueInput { date: "soon".into(), timezone: None, string: None, lang: None, is_recurring: false };
        assert_eq!(body(&Change::update("p1", None, None, None, Some(Some(&bad))).unwrap(), &tasks).unwrap_err(), "That date could not be read.");
    }

    #[test]
    fn a_new_task_is_added_open_with_its_date_and_project() {
        let (_, mapping) = tasks();
        let due = DueInput { date: "2026-11-12T09:00:00".into(), timezone: None, string: None, lang: None, is_recurring: false };
        let task = NewTask { text: "  Buy milk ".into(), due: Some(due), project_id: Some("o-err".into()), ..NewTask::default() };
        assert_eq!(
            create_body(&task, &mapping, &plus_one).unwrap(),
            json!({
                "parent": { "type": "data_source_id", "data_source_id": "ds-tasks" },
                "properties": {
                    "title": { "title": [{ "text": { "content": "Buy milk" } }] },
                    "Kq%7BN": { "checkbox": false },
                    "%3AUPp": { "date": { "start": "2026-11-12T09:00:00.000+01:00" } },
                    "h%5DwZ": { "select": { "id": "o-err" } }
                }
            })
        );
        let plain = NewTask { text: "Buy milk".into(), due: None, project_id: None, ..NewTask::default() };
        assert_eq!(create_body(&plain, &mapping, &plus_one).unwrap()["properties"].as_object().unwrap().len(), 2);
        // A project with none mapped is left aside; a status database adds the page open.
        let (_, board) = board();
        let unfiled = NotionMapping { project: None, ..board };
        let added = create_body(&NewTask { text: "Plan".into(), due: None, project_id: Some("p-1".into()), ..NewTask::default() }, &unfiled, &plus_one).unwrap();
        assert_eq!(added["properties"], json!({ "title": { "title": [{ "text": { "content": "Plan" } }] }, "sT%60k": { "status": { "id": "s-ns" } } }));
    }

    #[test]
    fn a_new_task_takes_a_priority_and_labels_only_where_the_mapping_has_a_place_for_them() {
        let (_, mapping) = tasks();
        let title = json!({ "title": [{ "text": { "content": "Buy milk" } }] });
        let rich = NewTask { text: "Buy milk".into(), priority: Some(3), labels: vec![" home ".into(), "".into(), "errand".into()], ..NewTask::default() };
        assert_eq!(
            create_body(&rich, &mapping, &plus_one).unwrap(),
            json!({
                "parent": { "type": "data_source_id", "data_source_id": "ds-tasks" },
                "properties": {
                    "title": title,
                    "Kq%7BN": { "checkbox": false },
                    "r%40Bd": { "select": { "id": "o-hi" } },
                    "%3FmLs": { "multi_select": [{ "name": "home" }, { "name": "errand" }] }
                }
            })
        );
        // Without them the body is what it always was.
        let plain = NewTask { text: "Buy milk".into(), ..NewTask::default() };
        assert_eq!(
            create_body(&plain, &mapping, &plus_one).unwrap(),
            json!({
                "parent": { "type": "data_source_id", "data_source_id": "ds-tasks" },
                "properties": { "title": title, "Kq%7BN": { "checkbox": false } }
            })
        );
        // No labels at all is not an empty multi-select.
        let none = NewTask { text: "Buy milk".into(), labels: vec!["  ".into()], ..NewTask::default() };
        assert_eq!(create_body(&none, &mapping, &plus_one).unwrap(), create_body(&plain, &mapping, &plus_one).unwrap());

        // A level with no option, and a database with no priority or tags property: left out silently.
        let mut limited = mapping.clone();
        limited.priority = Some(PriorityMapping { property: PropertyRef { id: "r%40Bd".into(), name: "Priority".into() }, levels: vec![PriorityLevel { option_id: "o-urg".into(), level: 1 }] });
        let body = create_body(&NewTask { priority: Some(3), ..plain.clone() }, &limited, &plus_one).unwrap();
        assert_eq!(body["properties"].as_object().unwrap().len(), 2);
        let urgent = create_body(&NewTask { priority: Some(4), ..plain.clone() }, &limited, &plus_one).unwrap();
        assert_eq!(urgent["properties"]["r%40Bd"], json!({ "select": { "id": "o-urg" } }));
        // Normal priority with no option for it does not clear anything.
        assert_eq!(create_body(&NewTask { priority: Some(1), ..plain.clone() }, &limited, &plus_one).unwrap()["properties"].as_object().unwrap().len(), 2);
        let bare = NotionMapping { priority: None, tags: None, ..mapping };
        assert_eq!(create_body(&rich, &bare, &plus_one).unwrap(), create_body(&plain, &bare, &plus_one).unwrap());
    }

    #[test]
    fn the_cursor_says_when_the_last_full_read_was_and_since_when_to_read() {
        let since = parse_instant("2026-11-11T21:13:00Z").unwrap();
        let cursor = Cursor { full_ms: 1_762_895_580_000, since_ms: since };
        assert_eq!(cursor.text(), "notion1|full=1762895580000|since=2026-11-11T21:13:00Z");
        assert_eq!(Cursor::parse(&cursor.text()), Some(cursor));
        for odd in ["*", "", "notion1", "notion1|full=1", "notion1|full=x|since=2026-11-11T21:13:00Z", "notion2|full=1|since=2026-11-11T21:13:00Z", "notion1|full=1|since=yesterday", "notion1|full=1|since=2026-11-11T21:13:00Z|more=1", "a Todoist sync token"] {
            assert_eq!(Cursor::parse(odd), None, "{odd:?}");
        }
        assert!(!cursor.full_due(cursor.full_ms + FULL_EVERY_MS - 1));
        assert!(cursor.full_due(cursor.full_ms + FULL_EVERY_MS));
        // A clock that went back cannot tell how old the last full read is.
        assert!(cursor.full_due(cursor.full_ms - 1));
    }

    #[test]
    fn a_lost_add_is_looked_for_by_its_name_from_the_minute_it_may_have_been_made_newest_first() {
        let (_, mapping) = tasks();
        // Notion keeps created_time to the minute, rounded down: the window starts with that minute.
        let at = parse_instant("2026-11-12T09:41:59Z").unwrap() + 999;
        assert_eq!(format_instant(added_since(at)), "2026-11-12T09:41:00Z");
        let whole = parse_instant("2026-11-12T09:41:00Z").unwrap();
        assert_eq!(added_since(whole), whole);
        assert_eq!(
            added_query_body(&mapping, "Buy milk", at, None),
            json!({
                "filter": { "and": [
                    { "property": "title", "title": { "equals": "Buy milk" } },
                    { "timestamp": "created_time", "created_time": { "on_or_after": "2026-11-12T09:41:00Z" } }
                ] },
                "sorts": [{ "timestamp": "created_time", "direction": "descending" }],
                "page_size": 10
            })
        );
        assert_eq!(added_query_body(&mapping, "Buy milk", at, Some("c2"))["start_cursor"], "c2");
        // The title property by its id, whatever it is called.
        let (_, board) = board();
        assert_eq!(added_query_body(&board, "Plan", at, None)["filter"]["and"][0]["property"], board.title.id.as_str());
    }

    fn made_by(id: &str, title: &str, maker: &str, done: bool) -> Value {
        let mut made = page(id, rich(title), Value::Null, done, json!({}));
        made["created_by"] = json!({ "object": "user", "id": maker });
        made
    }

    #[test]
    fn the_page_a_lost_add_made_is_the_newest_with_its_name_made_by_this_integration_and_not_known() {
        let (_, mapping) = tasks();
        let bot = "7d6b1c52-0d1e-4c43-9a4f-2b1c0e5a9f10";
        let found = vec![
            // The newest first, as the search sorts them.
            made_by("p-user", "Buy milk", "0b1e7f3c-1111-4c43-9a4f-2b1c0e5a9f10", false),
            made_by("p-known", "Buy milk", bot, false),
            made_by("p-case", "buy milk", bot, false),
            made_by("p-space", "Buy milk ", bot, false),
            made_by("p-lost", "Buy milk", &bot.replace('-', "").to_uppercase(), true),
            made_by("p-older", "Buy milk", bot, false),
        ];
        let known: HashSet<String> = ["p-known".to_string()].into();
        let (task, date) = added_page(&found, &mapping, "Buy milk", Some(bot), &known).unwrap();
        // Done by now still counts: it was made.
        assert_eq!((task.id.as_str(), task.content.as_str(), task.checked), ("p-lost", "Buy milk", true));
        assert_eq!(date, None);
        // Not made by this integration, known already, or another name: none of them.
        assert!(added_page(&found[..4], &mapping, "Buy milk", Some(bot), &known).is_none());
        assert!(added_page(&found, &mapping, "Buy bread", Some(bot), &known).is_none());
        // When the integration's id could not be read, the maker is not looked at.
        assert_eq!(added_page(&found, &mapping, "Buy milk", None, &known).unwrap().0.id, "p-user");
        // A page that has no creator is not one this integration made.
        let mut anonymous = made_by("p-anon", "Buy milk", bot, false);
        anonymous.as_object_mut().unwrap().remove("created_by");
        assert!(added_page(&[anonymous], &mapping, "Buy milk", Some(bot), &HashSet::new()).is_none());
        assert!(added_page(&[json!({ "object": "list" })], &mapping, "Buy milk", None, &HashSet::new()).is_none());
        assert!(same_notion_id("1429989f-e8ac-4eff-bc8f-57f56486db54", "1429989FE8AC4EFFBC8F57F56486DB54") && !same_notion_id("a", "b"));
    }

    #[test]
    fn a_list_gives_its_results_and_the_cursor_for_more() {
        let list = list_of(r#"{ "object": "list", "results": [{ "id": "a" }], "next_cursor": "c2", "has_more": true }"#).unwrap();
        assert_eq!((list.results.len(), list.next.as_deref()), (1, Some("c2")));
        let last = list_of(r#"{ "object": "list", "results": [], "next_cursor": null, "has_more": false }"#).unwrap();
        assert_eq!(last.next, None);
        // A cursor without has_more is not followed.
        assert_eq!(list_of(r#"{ "results": [], "next_cursor": "c3", "has_more": false }"#).unwrap().next, None);
        assert!(list_of("<html>").is_err());
    }
}
