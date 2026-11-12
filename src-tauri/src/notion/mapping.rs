//! A data source's schema: reading it, suggesting which of its properties
//! stand for what, and checking a mapping against it.
//!
//! Names are matched without regard to case or accents ("Dóne" is "done"),
//! word by word ("Due date" holds "due"); a whole name that matches comes
//! before one that only holds the word.

use std::collections::HashMap;
use std::fmt;

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::blocks::plain_of;
use crate::source::notion::{
    DoneMapping, NotionGroup, NotionMapping, NotionOption, NotionProperty, NotionSchema, PriorityLevel, PriorityMapping, ProjectKind,
    ProjectMapping, PropertyRef, TagsMapping,
};

const DATE_NAMES: [&str; 5] = ["due", "date", "deadline", "when", "do date"];
const DONE_NAMES: [&str; 4] = ["done", "completed", "complete", "finished"];
const STATUS_NAMES: [&str; 1] = ["status"];
const DONE_GROUPS: [&str; 3] = ["complete", "completed", "done"];
const OPEN_GROUPS: [&str; 3] = ["to-do", "to do", "not started"];
const PRIORITY_NAMES: [&str; 4] = ["priority", "prio", "importance", "urgency"];
/// Option names for each level, P1 (urgent) first.
const LEVEL_NAMES: [&[&str]; 4] = [&["urgent", "p1", "highest", "critical"], &["high", "p2"], &["medium", "normal", "p3", "mid"], &["low", "p4", "lowest"]];
const PROJECT_NAMES: [&str; 5] = ["project", "projects", "area", "list", "category"];
const TAG_NAMES: [&str; 4] = ["tags", "labels", "tag", "label"];

/// What the settings page and the reads need of a data source.
#[derive(Clone, Debug, PartialEq)]
pub struct Schema {
    pub data_source_id: String,
    pub database_id: String,
    pub name: String,
    /// In the order Notion lists them.
    pub properties: Vec<NotionProperty>,
    /// The data source each relation property points to, by the property's id.
    pub relations: HashMap<String, String>,
}

impl Schema {
    pub fn property(&self, id: &str) -> Option<&NotionProperty> {
        self.properties.iter().find(|property| same_id(&property.id, id))
    }

    /// The name of an option of a select or status property.
    pub fn option_name(&self, property_id: &str, option_id: &str) -> Option<&str> {
        self.property(property_id)?.options.iter().find(|option| option.id == option_id).map(|option| option.name.as_str())
    }

    /// As the settings page is shown it, with a suggested mapping.
    pub fn for_page(&self) -> NotionSchema {
        let (suggested, problems) = suggest(self);
        NotionSchema {
            data_source_id: self.data_source_id.clone(),
            database_id: self.database_id.clone(),
            name: self.name.clone(),
            properties: self.properties.clone(),
            suggested,
            problems,
        }
    }
}

/// Property ids as Notion writes them in a schema and in a page are the same,
/// but one may be percent-encoded where the other is not.
pub fn same_id(a: &str, b: &str) -> bool {
    a == b || decoded(a) == decoded(b)
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|byte| (*byte as char).to_digit(16));
        match (bytes[index], hex(index + 1), hex(index + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                index += 3;
            }
            (byte, _, _) => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A JSON object's entries in the order they are written: serde_json's own
/// map sorts them by name.
struct InOrder(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for InOrder {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = InOrder;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<InOrder, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry::<String, Value>()? {
                    entries.push(entry);
                }
                Ok(InOrder(entries))
            }
        }
        deserializer.deserialize_map(Entries)
    }
}

#[derive(Deserialize)]
struct RawSchema {
    id: String,
    #[serde(default)]
    title: Value,
    #[serde(default)]
    parent: Value,
    properties: InOrder,
}

/// Reads a data source as `GET /v1/data_sources/{id}` gives it.
pub fn schema_of(text: &str) -> Result<Schema, String> {
    let raw: RawSchema = serde_json::from_str(text).map_err(|error| format!("its description of the database could not be read ({error})"))?;
    let mut relations = HashMap::new();
    let properties = raw
        .properties
        .0
        .into_iter()
        .filter_map(|(key, value)| {
            let id = value.get("id")?.as_str()?.to_string();
            let kind = value.get("type")?.as_str()?.to_string();
            let name = value.get("name").and_then(Value::as_str).map_or(key, str::to_string);
            let config = value.get(&kind).unwrap_or(&Value::Null);
            let options = config.get("options").and_then(Value::as_array).map(|options| options.iter().filter_map(option_of).collect()).unwrap_or_default();
            let groups = match kind.as_str() {
                "status" => config.get("groups").and_then(Value::as_array).map(|groups| groups.iter().filter_map(group_of).collect()).unwrap_or_default(),
                _ => Vec::new(),
            };
            if kind == "relation" {
                if let Some(target) = config.get("data_source_id").and_then(Value::as_str) {
                    relations.insert(id.clone(), target.to_string());
                }
            }
            Some(NotionProperty { id, name, kind, options, groups })
        })
        .collect();
    let name = raw.title.as_array().map(|items| items.iter().map(plain_of).collect::<String>()).unwrap_or_default();
    Ok(Schema {
        data_source_id: raw.id,
        database_id: raw.parent.get("database_id").and_then(Value::as_str).unwrap_or_default().to_string(),
        name: if name.trim().is_empty() { "Untitled".to_string() } else { name.trim().to_string() },
        properties,
        relations,
    })
}

fn option_of(value: &Value) -> Option<NotionOption> {
    Some(NotionOption {
        id: value.get("id")?.as_str()?.to_string(),
        name: value.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
        color: value.get("color").and_then(Value::as_str).unwrap_or("default").to_string(),
    })
}

fn group_of(value: &Value) -> Option<NotionGroup> {
    Some(NotionGroup {
        id: value.get("id")?.as_str()?.to_string(),
        name: value.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
        option_ids: value
            .get("option_ids")
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default(),
    })
}

/// A name's words, in lower case and without accents.
fn words(name: &str) -> Vec<String> {
    let mut folded = String::new();
    for character in name.chars().flat_map(char::to_lowercase) {
        folded.push_str(&fold(character));
    }
    folded.split(|character: char| !character.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_string).collect()
}

/// A letter without its accent; other characters as they are.
fn fold(character: char) -> String {
    let plain = match character {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'þ' => "th",
        other => return other.to_string(),
    };
    plain.to_string()
}

/// How well a name matches a list of names: by the first that is the whole
/// name, else by the first it holds as words. Lower is better; `None` is no match.
fn rank(name: &str, keywords: &[&str]) -> Option<usize> {
    let name = words(name);
    let wanted: Vec<Vec<String>> = keywords.iter().map(|keyword| words(keyword)).collect();
    if let Some(index) = wanted.iter().position(|keyword| *keyword == name) {
        return Some(index);
    }
    wanted.iter().position(|keyword| !keyword.is_empty() && name.windows(keyword.len()).any(|run| run == keyword.as_slice())).map(|index| keywords.len() + index)
}

/// The best-named of `candidates`; the earliest among equals.
fn best<'a, T>(candidates: impl IntoIterator<Item = &'a T>, name: impl Fn(&T) -> &str, keywords: &[&str]) -> Option<&'a T>
where
    T: 'a,
{
    candidates
        .into_iter()
        .enumerate()
        .filter_map(|(order, candidate)| rank(name(candidate), keywords).map(|rank| (rank, order, candidate)))
        .min_by_key(|(rank, order, _)| (*rank, *order))
        .map(|(_, _, candidate)| candidate)
}

fn of_type<'a>(schema: &'a Schema, kinds: &'a [&'a str]) -> impl Iterator<Item = &'a NotionProperty> + 'a {
    schema.properties.iter().filter(move |property| kinds.contains(&property.kind.as_str()))
}

fn reference(property: &NotionProperty) -> PropertyRef {
    PropertyRef { id: property.id.clone(), name: property.name.clone() }
}

fn nothing() -> PropertyRef {
    PropertyRef { id: String::new(), name: String::new() }
}

/// A mapping made from the schema's names, as complete as the schema allows,
/// and what stands in the way of using the database.
pub fn suggest(schema: &Schema) -> (NotionMapping, Vec<String>) {
    let mut problems = Vec::new();
    let title = of_type(schema, &["title"]).next().map(reference).unwrap_or_else(|| {
        problems.push("This database has no title property.".to_string());
        nothing()
    });
    let dates: Vec<&NotionProperty> = of_type(schema, &["date"]).collect();
    let date = best(dates.iter().copied(), |property| &property.name, &DATE_NAMES).or(dates.first().copied()).map(reference).unwrap_or_else(|| {
        problems.push("This database has no date property, which Tickpane needs.".to_string());
        nothing()
    });

    let checkboxes: Vec<&NotionProperty> = of_type(schema, &["checkbox"]).collect();
    let statuses: Vec<&NotionProperty> = of_type(schema, &["status"]).collect();
    let done = if let Some(checkbox) = best(checkboxes.iter().copied(), |property| &property.name, &DONE_NAMES) {
        DoneMapping::Checkbox { property: reference(checkbox) }
    } else if let Some(status) = best(statuses.iter().copied(), |property| &property.name, &STATUS_NAMES).or(statuses.first().copied()) {
        let mapping = status_mapping(status);
        if let DoneMapping::Status { done_option_ids, set_open_option_id, .. } = &mapping {
            if done_option_ids.is_empty() || done_option_ids.contains(set_open_option_id) {
                problems.push(format!("The status property “{}” needs options that mean done and options that do not.", status.name));
            }
        }
        mapping
    } else if let Some(checkbox) = checkboxes.first() {
        DoneMapping::Checkbox { property: reference(checkbox) }
    } else {
        problems.push("This database has no checkbox or status property to tell done tasks from open ones, which Tickpane needs.".to_string());
        DoneMapping::Checkbox { property: nothing() }
    };

    let priority = best(of_type(schema, &["select"]), |property| &property.name, &PRIORITY_NAMES).map(|property| PriorityMapping {
        property: reference(property),
        levels: levels_of(&property.options),
    });
    let project = best(of_type(schema, &["select", "relation"]), |property| &property.name, &PROJECT_NAMES)
        .filter(|property| priority.as_ref().is_none_or(|priority| priority.property.id != property.id))
        .map(|property| ProjectMapping {
            kind: if property.kind == "relation" { ProjectKind::Relation } else { ProjectKind::Select },
            property: reference(property),
        });
    let multi: Vec<&NotionProperty> = of_type(schema, &["multi_select"]).collect();
    let tags = best(multi.iter().copied(), |property| &property.name, &TAG_NAMES).or(multi.first().copied()).map(|property| TagsMapping { property: reference(property) });

    let mapping = NotionMapping {
        data_source_id: schema.data_source_id.clone(),
        database_id: schema.database_id.clone(),
        database_name: schema.name.clone(),
        title,
        date,
        done,
        priority,
        project,
        tags,
    };
    (mapping, problems)
}

/// Done: the options of the group named like Complete, else the last group;
/// open: the first option of the group named like To-do, else of the first group.
fn status_mapping(status: &NotionProperty) -> DoneMapping {
    let known = |ids: &[String]| -> Vec<String> { ids.iter().filter(|id| status.options.iter().any(|option| option.id == **id)).cloned().collect() };
    let (done_option_ids, set_open_option_id) = if status.groups.is_empty() {
        // No groups to go by: the last option means done, the first does not.
        let last = status.options.last().map(|option| option.id.clone());
        (last.into_iter().collect::<Vec<String>>(), status.options.first().map(|option| option.id.clone()).unwrap_or_default())
    } else {
        let done_group = best(&status.groups, |group| &group.name, &DONE_GROUPS).or(status.groups.last());
        let open_group = best(&status.groups, |group| &group.name, &OPEN_GROUPS).or(status.groups.first());
        let done = done_group.map(|group| known(&group.option_ids)).unwrap_or_default();
        let open = open_group.and_then(|group| known(&group.option_ids).into_iter().next()).unwrap_or_default();
        (done, open)
    };
    DoneMapping::Status {
        property: reference(status),
        set_done_option_id: done_option_ids.first().cloned().unwrap_or_default(),
        done_option_ids,
        set_open_option_id,
    }
}

/// The level each option's name stands for; at most one option per level, the first.
fn levels_of(options: &[NotionOption]) -> Vec<PriorityLevel> {
    let mut levels: Vec<PriorityLevel> = Vec::new();
    for option in options {
        let words = words(&option.name);
        let level = LEVEL_NAMES.iter().position(|names| names.iter().any(|name| words.iter().any(|word| word.as_str() == *name)));
        if let Some(level) = level.map(|index| index as u8 + 1) {
            if !levels.iter().any(|taken| taken.level == level) {
                levels.push(PriorityLevel { option_id: option.id.clone(), level });
            }
        }
    }
    levels
}

/// Checks a mapping against the schema as it is now. The error says what is
/// wrong, naming the property by the name it had when it was chosen.
pub fn check(mapping: &NotionMapping, schema: &Schema) -> Result<(), String> {
    let database = if mapping.database_name.trim().is_empty() { schema.name.as_str() } else { mapping.database_name.as_str() };
    if mapping.data_source_id.replace('-', "").to_lowercase() != schema.data_source_id.replace('-', "").to_lowercase() {
        return Err("That mapping is for another Notion database.".to_string());
    }
    let present = |property: &PropertyRef, what: &str, kinds: &[&str]| -> Result<(), String> {
        if property.id.trim().is_empty() {
            return Err(format!("Choose the {what} property."));
        }
        let found = schema.property(&property.id).ok_or_else(|| format!("The property “{}” is no longer in the Notion database “{database}”.", property.name))?;
        if !kinds.contains(&found.kind.as_str()) {
            return Err(format!("The property “{}” of the Notion database “{database}” is not a {what} property.", property.name));
        }
        Ok(())
    };
    let options_present = |property: &PropertyRef, ids: &[&String]| -> Result<(), String> {
        let found = schema.property(&property.id).map(|found| &found.options);
        match ids.iter().find(|id| !found.is_some_and(|options| options.iter().any(|option| option.id == ***id))) {
            Some(_) => Err(format!("An option chosen for “{}” is no longer in the Notion database “{database}”.", property.name)),
            None => Ok(()),
        }
    };

    present(&mapping.title, "title", &["title"])?;
    present(&mapping.date, "date", &["date"])?;
    match &mapping.done {
        DoneMapping::Checkbox { property } => present(property, "checkbox", &["checkbox"])?,
        DoneMapping::Status { property, done_option_ids, set_done_option_id, set_open_option_id } => {
            present(property, "status", &["status"])?;
            options_present(property, &done_option_ids.iter().chain([set_done_option_id, set_open_option_id]).collect::<Vec<_>>())?;
            if done_option_ids.is_empty() {
                return Err(format!("Choose at least one option of “{}” that means done.", property.name));
            }
            if !done_option_ids.contains(set_done_option_id) {
                return Err(format!("The option that completing a task sets in “{}” must be one that means done.", property.name));
            }
            if done_option_ids.contains(set_open_option_id) {
                return Err(format!("The option that taking a completion back sets in “{}” must not be one that means done.", property.name));
            }
        }
    }
    if let Some(priority) = &mapping.priority {
        present(&priority.property, "select", &["select"])?;
        options_present(&priority.property, &priority.levels.iter().map(|level| &level.option_id).collect::<Vec<_>>())?;
        if priority.levels.iter().any(|level| !(1..=4).contains(&level.level)) {
            return Err("Priority levels go from 1 to 4.".to_string());
        }
        for (index, level) in priority.levels.iter().enumerate() {
            let later = &priority.levels[index + 1..];
            if later.iter().any(|other| other.level == level.level || other.option_id == level.option_id) {
                return Err(format!("Each priority can stand for only one option of “{}”, and each option for only one priority.", priority.property.name));
            }
        }
    }
    if let Some(project) = &mapping.project {
        let (what, kind) = match project.kind {
            ProjectKind::Select => ("select", "select"),
            ProjectKind::Relation => ("relation", "relation"),
        };
        present(&project.property, what, &[kind])?;
        if mapping.priority.as_ref().is_some_and(|priority| same_id(&priority.property.id, &project.property.id)) {
            return Err("The priority and the project cannot be the same property.".to_string());
        }
    }
    if let Some(tags) = &mapping.tags {
        present(&tags.property, "multi-select", &["multi_select"])?;
    }
    Ok(())
}

/// Every property the mapping holds.
fn properties_of(mapping: &NotionMapping) -> Vec<&PropertyRef> {
    let done = match &mapping.done {
        DoneMapping::Checkbox { property } | DoneMapping::Status { property, .. } => property,
    };
    let mut all = vec![&mapping.title, &mapping.date, done];
    all.extend(mapping.priority.as_ref().map(|priority| &priority.property));
    all.extend(mapping.project.as_ref().map(|project| &project.property));
    all.extend(mapping.tags.as_ref().map(|tags| &tags.property));
    all
}

/// The mapping with each property under the name it has in `schema`, for
/// messages that name it; a property the schema does not hold keeps its saved name.
pub fn named_now(mapping: &NotionMapping, schema: &Schema) -> NotionMapping {
    let mut named = mapping.clone();
    let rename = |property: &mut PropertyRef| {
        if let Some(found) = schema.property(&property.id).filter(|found| !found.name.trim().is_empty()) {
            property.name = found.name.clone();
        }
    };
    rename(&mut named.title);
    rename(&mut named.date);
    match &mut named.done {
        DoneMapping::Checkbox { property } | DoneMapping::Status { property, .. } => rename(property),
    }
    if let Some(priority) = &mut named.priority {
        rename(&mut priority.property);
    }
    if let Some(project) = &mut named.project {
        rename(&mut project.property);
    }
    if let Some(tags) = &mut named.tags {
        rename(&mut tags.property);
    }
    named
}

/// What a message of Notion's may call a mapped property: its id as saved,
/// that id percent-decoded, and the name it was saved with.
pub fn mapped_words(mapping: &NotionMapping) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for property in properties_of(mapping) {
        for word in [property.id.clone(), decoded(&property.id), property.name.clone()] {
            let word = word.trim().to_string();
            if !word.is_empty() && !words.contains(&word) {
                words.push(word);
            }
        }
    }
    words
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The "Tasks" data source as the mock describes it, written as Notion
    /// writes it: properties keyed by name, in this order.
    pub const TASKS: &str = r#"{
        "object": "data_source", "id": "ds-tasks", "title": [{ "type": "text", "plain_text": "Tasks", "href": null }],
        "parent": { "type": "database_id", "database_id": "db-tasks" },
        "properties": {
            "Name": { "id": "title", "name": "Name", "type": "title", "title": {} },
            "Created": { "id": "cr", "name": "Created", "type": "date", "date": {} },
            "Due": { "id": "%3AUPp", "name": "Due", "type": "date", "date": {} },
            "Done": { "id": "Kq%7BN", "name": "Done", "type": "checkbox", "checkbox": {} },
            "Priority": { "id": "r%40Bd", "name": "Priority", "type": "select", "select": { "options": [
                { "id": "o-urg", "name": "Urgent", "color": "red" }, { "id": "o-hi", "name": "High", "color": "orange" },
                { "id": "o-med", "name": "Medium", "color": "yellow" }, { "id": "o-lo", "name": "Low", "color": "blue" } ] } },
            "Project": { "id": "h%5DwZ", "name": "Project", "type": "select", "select": { "options": [
                { "id": "o-home", "name": "Home", "color": "green" }, { "id": "o-work", "name": "Work", "color": "blue" },
                { "id": "o-err", "name": "Errands", "color": "purple" } ] } },
            "Tags": { "id": "%3FmLs", "name": "Tags", "type": "multi_select", "multi_select": { "options": [
                { "id": "o-phone", "name": "phone", "color": "red" }, { "id": "o-pc", "name": "computer", "color": "gray" } ] } },
            "Notes": { "id": "pXe~", "name": "Notes", "type": "rich_text", "rich_text": {} }
        }
    }"#;

    /// The "Board" data source: a status with groups and a relation.
    pub const BOARD: &str = r#"{
        "object": "data_source", "id": "ds-board", "title": [{ "plain_text": "Board" }],
        "parent": { "type": "database_id", "database_id": "db-board" },
        "properties": {
            "Task": { "id": "title", "name": "Task", "type": "title", "title": {} },
            "When": { "id": "Wd%3Cq", "name": "When", "type": "date", "date": {} },
            "Status": { "id": "sT%60k", "name": "Status", "type": "status", "status": {
                "options": [
                    { "id": "s-ns", "name": "Not started", "color": "default" }, { "id": "s-doing", "name": "Doing", "color": "blue" },
                    { "id": "s-done", "name": "Done", "color": "green" }, { "id": "s-arch", "name": "Archived", "color": "gray" } ],
                "groups": [
                    { "id": "g1", "name": "To-do", "color": "gray", "option_ids": ["s-ns"] },
                    { "id": "g2", "name": "In progress", "color": "blue", "option_ids": ["s-doing"] },
                    { "id": "g3", "name": "Complete", "color": "green", "option_ids": ["s-done", "s-arch"] } ] } },
            "Project": { "id": "Rj%5Eb", "name": "Project", "type": "relation", "relation": {
                "database_id": "db-projects", "data_source_id": "ds-projects", "type": "single_property", "single_property": {} } }
        }
    }"#;

    fn property(id: &str, name: &str) -> PropertyRef {
        PropertyRef { id: id.into(), name: name.into() }
    }

    #[test]
    fn a_schema_is_read_in_notions_order() {
        let schema = schema_of(TASKS).unwrap();
        assert_eq!((schema.data_source_id.as_str(), schema.database_id.as_str(), schema.name.as_str()), ("ds-tasks", "db-tasks", "Tasks"));
        let names: Vec<&str> = schema.properties.iter().map(|property| property.name.as_str()).collect();
        assert_eq!(names, ["Name", "Created", "Due", "Done", "Priority", "Project", "Tags", "Notes"]);
        assert_eq!(schema.property("r%40Bd").unwrap().options.len(), 4);
        assert_eq!(schema.option_name("r%40Bd", "o-hi"), Some("High"));
        // The same id percent-encoded or not.
        assert_eq!(schema.property("r@Bd").unwrap().name, "Priority");
        let board = schema_of(BOARD).unwrap();
        assert_eq!(board.relations.get("Rj%5Eb").map(String::as_str), Some("ds-projects"));
        let status = board.property("sT%60k").unwrap();
        assert_eq!(status.groups[2].option_ids, ["s-done", "s-arch"]);
        assert!(schema_of("not json").is_err());
        assert_eq!(schema_of(r#"{ "id": "x", "properties": {} }"#).unwrap().name, "Untitled");
    }

    #[test]
    fn the_suggestion_for_a_checkbox_database_takes_every_property_by_its_name() {
        let schema = schema_of(TASKS).unwrap();
        let (mapping, problems) = suggest(&schema);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(mapping.title, property("title", "Name"));
        // "Due" by name, though "Created" comes first.
        assert_eq!(mapping.date, property("%3AUPp", "Due"));
        assert_eq!(mapping.done, DoneMapping::Checkbox { property: property("Kq%7BN", "Done") });
        let priority = mapping.priority.unwrap();
        let levels: Vec<(&str, u8)> = priority.levels.iter().map(|level| (level.option_id.as_str(), level.level)).collect();
        assert_eq!(levels, [("o-urg", 1), ("o-hi", 2), ("o-med", 3), ("o-lo", 4)]);
        assert_eq!(mapping.project, Some(ProjectMapping { kind: ProjectKind::Select, property: property("h%5DwZ", "Project") }));
        assert_eq!(mapping.tags, Some(TagsMapping { property: property("%3FmLs", "Tags") }));
        assert_eq!((mapping.data_source_id.as_str(), mapping.database_id.as_str(), mapping.database_name.as_str()), ("ds-tasks", "db-tasks", "Tasks"));
        assert_eq!(check(&mapping_of(TASKS), &schema), Ok(()));
    }

    fn mapping_of(text: &str) -> NotionMapping {
        suggest(&schema_of(text).unwrap()).0
    }

    #[test]
    fn the_suggestion_for_a_status_database_reads_its_groups() {
        let schema = schema_of(BOARD).unwrap();
        let (mapping, problems) = suggest(&schema);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(mapping.date, property("Wd%3Cq", "When"));
        assert_eq!(
            mapping.done,
            DoneMapping::Status {
                property: property("sT%60k", "Status"),
                done_option_ids: vec!["s-done".into(), "s-arch".into()],
                set_done_option_id: "s-done".into(),
                set_open_option_id: "s-ns".into(),
            }
        );
        assert_eq!(mapping.project, Some(ProjectMapping { kind: ProjectKind::Relation, property: property("Rj%5Eb", "Project") }));
        assert_eq!((mapping.priority, mapping.tags), (None, None));
        assert_eq!(check(&mapping_of(BOARD), &schema), Ok(()));
    }

    fn schema_with(properties: &str) -> Schema {
        schema_of(&format!(r#"{{ "id": "ds", "title": [{{ "plain_text": "Mine" }}], "properties": {{ {properties} }} }}"#)).unwrap()
    }

    #[test]
    fn names_match_without_case_or_accents_and_word_by_word() {
        let schema = schema_with(
            r#""Título": { "id": "t", "name": "Título", "type": "title" },
               "Erstellt": { "id": "d0", "name": "Erstellt", "type": "date" },
               "DUE DATE": { "id": "d1", "name": "DUE DATE", "type": "date" },
               "Fertig": { "id": "c0", "name": "Fertig", "type": "checkbox" },
               "Dóne?": { "id": "c1", "name": "Dóne?", "type": "checkbox" },
               "Prioridad": { "id": "p0", "name": "Prioridad", "type": "select" },
               "Urgéncy": { "id": "p1", "name": "Urgéncy", "type": "select", "select": { "options": [
                   { "id": "a", "name": "🔥 Critical" }, { "id": "b", "name": "P2 · High" }, { "id": "c", "name": "Hïgh too" },
                   { "id": "d", "name": "Someday" }, { "id": "e", "name": "LOWEST" } ] } },
               "Área": { "id": "r0", "name": "Área", "type": "relation", "relation": { "data_source_id": "ds-areas" } },
               "Keywords": { "id": "m0", "name": "Keywords", "type": "multi_select" }"#,
        );
        let (mapping, problems) = suggest(&schema);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(mapping.title.id, "t");
        assert_eq!(mapping.date.id, "d1");
        assert_eq!(mapping.done, DoneMapping::Checkbox { property: property("c1", "Dóne?") });
        let priority = mapping.priority.unwrap();
        assert_eq!(priority.property.id, "p1");
        // One option per level, the first that names it; "Someday" stands for none.
        let levels: Vec<(&str, u8)> = priority.levels.iter().map(|level| (level.option_id.as_str(), level.level)).collect();
        assert_eq!(levels, [("a", 1), ("b", 2), ("e", 4)]);
        assert_eq!(mapping.project.unwrap(), ProjectMapping { kind: ProjectKind::Relation, property: property("r0", "Área") });
        // No multi-select named like tags: the first one.
        assert_eq!(mapping.tags.unwrap().property.id, "m0");
        assert_eq!(mapping.database_name, "Mine");
    }

    #[test]
    fn a_whole_name_comes_before_one_that_only_holds_the_word() {
        assert_eq!(rank("Due", &DATE_NAMES), Some(0));
        assert_eq!(rank("Do Date", &DATE_NAMES), Some(4));
        assert_eq!(rank("Due date", &DATE_NAMES), Some(DATE_NAMES.len()));
        assert_eq!(rank("Start date", &DATE_NAMES), Some(DATE_NAMES.len() + 1));
        assert_eq!(rank("Updated", &DATE_NAMES), None);
        assert_eq!(rank("To-do", &OPEN_GROUPS), Some(0));
        assert_eq!(rank("To do", &OPEN_GROUPS), Some(0));
        assert_eq!(words("  Ça  Va-Bien_Ölçü "), ["ca", "va", "bien", "olcu"]);
    }

    #[test]
    fn without_a_checkbox_named_done_a_status_comes_before_any_other_checkbox() {
        let schema = schema_with(
            r#""Name": { "id": "t", "name": "Name", "type": "title" },
               "When": { "id": "d", "name": "When", "type": "date" },
               "Flag": { "id": "c", "name": "Flag", "type": "checkbox" },
               "State": { "id": "s", "name": "State", "type": "status", "status": {
                   "options": [{ "id": "a", "name": "Open" }, { "id": "b", "name": "Shut" }],
                   "groups": [{ "id": "g1", "name": "Waiting", "option_ids": ["a"] }, { "id": "g2", "name": "Over", "option_ids": ["b"] }] } }"#,
        );
        let (mapping, problems) = suggest(&schema);
        assert!(problems.is_empty(), "{problems:?}");
        // No group named like Complete or To-do: the last group means done, the first is open.
        assert_eq!(
            mapping.done,
            DoneMapping::Status { property: property("s", "State"), done_option_ids: vec!["b".into()], set_done_option_id: "b".into(), set_open_option_id: "a".into() }
        );
        let only_checkbox = schema_with(r#""Name": { "id": "t", "name": "Name", "type": "title" }, "D": { "id": "d", "name": "D", "type": "date" }, "Flag": { "id": "c", "name": "Flag", "type": "checkbox" }"#);
        assert_eq!(suggest(&only_checkbox).0.done, DoneMapping::Checkbox { property: property("c", "Flag") });
    }

    #[test]
    fn what_a_database_lacks_is_said() {
        let notes = schema_with(r#""Name": { "id": "t", "name": "Name", "type": "title" }, "Body": { "id": "b", "name": "Body", "type": "rich_text" }"#);
        let (mapping, problems) = suggest(&notes);
        assert_eq!(
            problems,
            [
                "This database has no date property, which Tickpane needs.",
                "This database has no checkbox or status property to tell done tasks from open ones, which Tickpane needs."
            ]
        );
        assert_eq!(mapping.date.id, "");
        assert_eq!(check(&mapping, &notes).unwrap_err(), "Choose the date property.");
        let one_group = schema_with(
            r#""Name": { "id": "t", "name": "Name", "type": "title" }, "D": { "id": "d", "name": "D", "type": "date" },
               "Status": { "id": "s", "name": "Status", "type": "status", "status": { "options": [{ "id": "a", "name": "Any" }],
                   "groups": [{ "id": "g", "name": "All", "option_ids": ["a"] }] } }"#,
        );
        assert_eq!(suggest(&one_group).1, ["The status property “Status” needs options that mean done and options that do not."]);
    }

    #[test]
    fn a_mapping_is_refused_when_the_schema_no_longer_fits_it() {
        let schema = schema_of(TASKS).unwrap();
        let good = mapping_of(TASKS);
        let refused = |change: &dyn Fn(&mut NotionMapping)| {
            let mut mapping = good.clone();
            change(&mut mapping);
            check(&mapping, &schema).unwrap_err()
        };
        assert_eq!(refused(&|m| m.data_source_id = "other".into()), "That mapping is for another Notion database.");
        assert_eq!(refused(&|m| m.date = property("gone", "When")), "The property “When” is no longer in the Notion database “Tasks”.");
        assert_eq!(refused(&|m| m.date = property("Kq%7BN", "Done")), "The property “Done” of the Notion database “Tasks” is not a date property.");
        assert_eq!(refused(&|m| m.title = property("%3AUPp", "Due")), "The property “Due” of the Notion database “Tasks” is not a title property.");
        assert_eq!(refused(&|m| m.done = DoneMapping::Checkbox { property: property("r%40Bd", "Priority") }), "The property “Priority” of the Notion database “Tasks” is not a checkbox property.");
        assert_eq!(
            refused(&|m| m.priority.as_mut().unwrap().levels[0].option_id = "o-gone".into()),
            "An option chosen for “Priority” is no longer in the Notion database “Tasks”."
        );
        assert_eq!(refused(&|m| m.priority.as_mut().unwrap().levels[0].level = 5), "Priority levels go from 1 to 4.");
        assert_eq!(
            refused(&|m| m.priority.as_mut().unwrap().levels[1].level = 1),
            "Each priority can stand for only one option of “Priority”, and each option for only one priority."
        );
        assert_eq!(
            refused(&|m| m.project = Some(ProjectMapping { kind: ProjectKind::Relation, property: property("h%5DwZ", "Project") })),
            "The property “Project” of the Notion database “Tasks” is not a relation property."
        );
        assert_eq!(
            refused(&|m| m.project = Some(ProjectMapping { kind: ProjectKind::Select, property: property("r%40Bd", "Priority") })),
            "The priority and the project cannot be the same property."
        );
        assert_eq!(refused(&|m| m.tags = Some(TagsMapping { property: property("h%5DwZ", "Project") })), "The property “Project” of the Notion database “Tasks” is not a multi-select property.");
        // Leaving the optional ones out is fine; no levels too.
        let mut plain = good.clone();
        plain.priority.as_mut().unwrap().levels.clear();
        plain.project = None;
        plain.tags = None;
        assert_eq!(check(&plain, &schema), Ok(()));
        // Dashes and case in the data source id do not matter.
        let mut dashed = good.clone();
        dashed.data_source_id = "DS-TASKS".into();
        assert_eq!(check(&dashed, &schema), Ok(()));
    }

    #[test]
    fn a_status_mapping_must_tell_done_from_open() {
        let schema = schema_of(BOARD).unwrap();
        let good = mapping_of(BOARD);
        let with = |done: Vec<&str>, set_done: &str, set_open: &str| {
            let mut mapping = good.clone();
            mapping.done = DoneMapping::Status {
                property: property("sT%60k", "Status"),
                done_option_ids: done.into_iter().map(Into::into).collect(),
                set_done_option_id: set_done.into(),
                set_open_option_id: set_open.into(),
            };
            check(&mapping, &schema)
        };
        assert_eq!(with(vec!["s-done"], "s-done", "s-doing"), Ok(()));
        assert_eq!(with(vec![], "s-done", "s-ns").unwrap_err(), "Choose at least one option of “Status” that means done.");
        assert_eq!(with(vec!["s-arch"], "s-done", "s-ns").unwrap_err(), "The option that completing a task sets in “Status” must be one that means done.");
        assert_eq!(with(vec!["s-done", "s-ns"], "s-done", "s-ns").unwrap_err(), "The option that taking a completion back sets in “Status” must not be one that means done.");
        assert_eq!(with(vec!["s-done", "s-gone"], "s-done", "s-ns").unwrap_err(), "An option chosen for “Status” is no longer in the Notion database “Board”.");
        assert_eq!(with(vec!["s-done"], "s-done", "s-gone").unwrap_err(), "An option chosen for “Status” is no longer in the Notion database “Board”.");
    }

    #[test]
    fn a_mapping_names_its_properties_as_the_schema_calls_them_now() {
        let schema = schema_of(TASKS).unwrap();
        // Saved under names the properties had when they were chosen.
        let mut saved = mapping_of(TASKS);
        saved.date.name = "Due date".into();
        saved.priority.as_mut().unwrap().property.name = "Prio".into();
        saved.tags = Some(TagsMapping { property: property("gone", "Labels") });
        let named = named_now(&saved, &schema);
        assert_eq!(named.date, property("%3AUPp", "Due"));
        assert_eq!(named.priority.unwrap().property, property("r%40Bd", "Priority"));
        // One the schema does not hold keeps the name it was saved with.
        assert_eq!(named.tags.unwrap().property, property("gone", "Labels"));
        // Nothing else changes.
        assert_eq!(named.done, saved.done);
        assert_eq!(named.data_source_id, saved.data_source_id);
    }

    #[test]
    fn a_mapping_gives_every_word_notion_may_name_its_properties_by() {
        let words = mapped_words(&mapping_of(TASKS));
        for word in ["title", "Name", "%3AUPp", ":UPp", "Due", "Kq%7BN", "Kq{N", "Done", "r%40Bd", "r@Bd", "Priority", "h%5DwZ", "Project", "%3FmLs", "Tags"] {
            assert!(words.iter().any(|each| each == word), "{word} not in {words:?}");
        }
        // Once each, and nothing of the properties left out of the mapping.
        assert_eq!(words.iter().filter(|each| *each == "title").count(), 1);
        assert!(!words.iter().any(|each| each == "Created" || each == "cr" || each == "Notes"));
        let board = mapped_words(&mapping_of(BOARD));
        assert!(board.iter().any(|each| each == "Status") && !board.iter().any(|each| each == "Priority"));
    }
}
