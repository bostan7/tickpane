//! The tasks as the core, the cache and the pages know them, whatever source
//! they come from.
//!
//! The shapes are Todoist's by history (`content`, `priority` 1 = normal to
//! 4 = urgent, labels by name, due dates in Todoist's three forms), and field
//! names are snake_case, so the same structs serve Todoist's wire, the cache
//! file and the page. Every other source maps its own data onto them.

use std::collections::{HashMap, HashSet};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::SourceKind;

/// Passing this as the cursor asks for everything.
pub const FULL_SYNC_TOKEN: &str = "*";

/// An open task ("item" in Todoist's Sync API).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub content: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub description: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub section_id: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub child_order: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub day_order: i64,
    /// 1 (normal) to 4 (urgent). The apps show 4 as "P1".
    #[serde(default = "normal_priority", deserialize_with = "priority")]
    pub priority: u8,
    #[serde(default, deserialize_with = "lenient")]
    pub due: Option<Due>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub labels: Vec<String>,
    /// Completed. Completed and deleted tasks are dropped from the snapshot.
    #[serde(default, deserialize_with = "null_as_default")]
    pub checked: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Due {
    /// `YYYY-MM-DD`, or a date-time when the task has a time of day.
    pub date: String,
    #[serde(default)]
    pub datetime: Option<String>,
    /// Set when the time is fixed to a time zone rather than "floating".
    #[serde(default)]
    pub timezone: Option<String>,
    /// The text the date was entered as, such as "every monday".
    #[serde(default, deserialize_with = "null_as_default")]
    pub string: String,
    /// The language `string` is in. Todoist needs it to work out a repeating task's next date.
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_recurring: bool,
}

/// A due date to give a task, in the shape Todoist's sync endpoint takes.
/// The source fills in whatever is left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DueInput {
    /// `YYYY-MM-DD` for a whole day, `YYYY-MM-DDTHH:MM:SS` for a wall-clock
    /// time, or the same ending in `Z` for a fixed instant in UTC.
    pub date: String,
    /// Kept when the time is fixed to a time zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// For a repeating task: the rule as it was typed. Sent back with `lang` and
    /// `is_recurring`, so that moving one occurrence does not stop the repeating.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default, deserialize_with = "null_as_default", skip_serializing_if = "is_false")]
    pub is_recurring: bool,
}

impl DueInput {
    /// The due date a task had, in the shape that gives it back to the task
    /// as it was: a repeating task goes on repeating.
    pub fn from_due(due: &Due) -> DueInput {
        DueInput {
            date: due.date.clone(),
            timezone: due.timezone.clone(),
            string: Some(due.string.clone()).filter(|string| !string.is_empty()),
            lang: due.lang.clone(),
            is_recurring: due.is_recurring,
        }
    }

    /// The due date as it will read once the source has accepted it; close enough to show until then.
    pub fn preview(&self) -> Due {
        Due {
            date: self.date.clone(),
            datetime: None,
            timezone: self.timezone.clone(),
            string: self.string.clone().unwrap_or_else(|| self.date.clone()),
            lang: self.lang.clone(),
            is_recurring: self.is_recurring,
        }
    }
}

/// The moment a due date names, as the page reads it: its date and time when
/// Todoist gives them apart, otherwise its date, which then holds the time if
/// there is one. What tells one occurrence of a repeating task from the next.
pub fn moment_of(due: &Due) -> &str {
    due.datetime.as_deref().filter(|datetime| !datetime.is_empty()).unwrap_or(&due.date)
}

/// A task as a source's list of completed tasks describes it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CompletedTask {
    #[serde(flatten)]
    pub task: Task,
    /// When it was completed, in Unix milliseconds; `None` if that could not be read.
    #[serde(default, deserialize_with = "instant")]
    pub completed_at: Option<u64>,
}

/// The changes that did not take effect, by change id, each with the reason.
/// A change that is not in here took effect.
///
/// Most were refused by the service. Some a source refuses itself, before
/// anything is sent, because the change is one it cannot hold (a Notion
/// priority level with no option, a name too long for Notion): those are
/// marked, so that the words for the user do not blame the service.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refusals {
    reasons: HashMap<String, String>,
    /// The changes refused before they were sent.
    here: HashSet<String>,
}

impl Refusals {
    pub fn new() -> Refusals {
        Refusals::default()
    }

    /// The service refused the change, for `reason`.
    pub fn insert(&mut self, change_id: String, reason: String) {
        self.here.remove(&change_id);
        self.reasons.insert(change_id, reason);
    }

    /// The source did not send the change at all, for `reason`: it is one
    /// the source cannot hold.
    pub fn insert_here(&mut self, change_id: String, reason: String) {
        self.here.insert(change_id.clone());
        self.reasons.insert(change_id, reason);
    }

    pub fn get(&self, change_id: &str) -> Option<&String> {
        self.reasons.get(change_id)
    }

    pub fn contains_key(&self, change_id: &str) -> bool {
        self.reasons.contains_key(change_id)
    }

    /// Whether the change was refused before it was sent, rather than by the service.
    pub fn made_here(&self, change_id: &str) -> bool {
        self.here.contains(change_id)
    }

    pub fn is_empty(&self) -> bool {
        self.reasons.is_empty()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.reasons.len()
    }

    #[cfg(test)]
    pub fn values(&self) -> impl Iterator<Item = &String> {
        self.reasons.values()
    }
}

/// Refusals of the service, as a list of (change id, reason).
impl<const N: usize> From<[(String, String); N]> for Refusals {
    fn from(refused: [(String, String); N]) -> Refusals {
        Refusals { reasons: HashMap::from(refused), here: HashSet::new() }
    }
}

impl std::ops::Index<&str> for Refusals {
    type Output = String;

    fn index(&self, change_id: &str) -> &String {
        &self.reasons[change_id]
    }
}

/// Ids are letters and digits, older Todoist ones digits only, Notion's with
/// dashes; nothing that could change the address an id is put into.
pub fn is_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.chars().all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-')
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    /// A Todoist colour name such as `berry_red`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub color: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub child_order: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub inbox_project: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_archived: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub section_order: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_archived: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub color: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

/// A filter the user saved in the source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedFilter {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub query: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub item_order: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_deleted: bool,
}

/// What one read of a source returned: everything on a full read, otherwise
/// only what changed since the previous cursor.
#[derive(Debug, Default)]
pub struct SyncDelta {
    /// The cursor for the next read; opaque to the core. Empty when the
    /// source gave none, which makes the next read a full one.
    pub sync_token: String,
    pub full_sync: bool,
    pub tasks: Vec<Task>,
    pub projects: Vec<Project>,
    pub sections: Vec<Section>,
    pub labels: Vec<Label>,
    pub filters: Vec<SavedFilter>,
    /// Nothing was read: these are only the service's answers to changes,
    /// from a source whose `apply` does not read back what else changed
    /// (Notion). Folding it in leaves the time of the last read where it was.
    pub writes_only: bool,
}

#[derive(Debug)]
pub enum ApiError {
    /// The token was rejected.
    Unauthorized,
    /// Too many requests; the number is how many seconds the source asked us to wait.
    RateLimited(Option<u64>),
    /// The source understood the request and refused it, for example an invalid filter.
    Rejected { status: u16, message: String },
    /// The source failed, or answered with something unreadable.
    Server(String),
    /// The request never completed: no connection, DNS, TLS, timeout.
    Network(String),
    /// The source cannot be used until something is changed in Settings, such
    /// as a Notion database to read. The text says what, as a sentence.
    Setup(String),
}

impl ApiError {
    /// What went wrong, in words for the user, naming the source the request went to.
    pub fn describe(&self, source: SourceKind) -> String {
        let name = source.name();
        match self {
            // Google refused the sign-in: a sentence of its own, saying what to do.
            ApiError::Unauthorized if source == SourceKind::GoogleTasks => crate::google::GOOGLE_SIGNED_OUT.to_string(),
            // Microsoft refused the sign-in: the same, for Microsoft.
            ApiError::Unauthorized if source == SourceKind::MicrosoftTodo => crate::microsoft::MICROSOFT_SIGNED_OUT.to_string(),
            ApiError::Unauthorized => format!("{name} did not accept the {}", source.token_word()),
            ApiError::RateLimited(_) => format!("{name} is limiting requests; trying again shortly"),
            ApiError::Rejected { status, message } => format!("{name} refused the request ({status}): {message}"),
            ApiError::Server(message) => format!("{name} had a problem: {message}"),
            ApiError::Network(message) => format!("could not reach {name}: {message}"),
            ApiError::Setup(message) => message.clone(),
        }
    }
}

/// Reads `null` as the type's default (a missing field is covered by `#[serde(default)]`).
pub(crate) fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn normal_priority() -> u8 {
    1
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn priority<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    Ok(Option::<i64>::deserialize(deserializer)?.unwrap_or(1).clamp(1, 4) as u8)
}

/// A nested object in a shape we do not understand becomes `None` instead of failing its parent.
pub(crate) fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(Option::<Value>::deserialize(deserializer)?.and_then(|value| serde_json::from_value(value).ok()))
}

/// An instant as Todoist writes one, read into Unix milliseconds; anything
/// else becomes `None` instead of failing its parent.
fn instant<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    Ok(Option::<Value>::deserialize(deserializer)?.as_ref().and_then(Value::as_str).and_then(parse_instant))
}

/// Reads an instant such as `2025-01-16T10:30:00Z`, `2025-01-16T10:30:00.123456Z`
/// or `2025-01-16T12:30:00+02:00` as Unix milliseconds. Times of day without
/// an offset name no instant, so they give `None`.
pub fn parse_instant(text: &str) -> Option<u64> {
    let text = text.trim();
    let bytes = text.as_bytes();
    let number = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b't' | b' ') || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let mut rest = &text[19..];
    let mut millis = 0;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let first = &fraction[..digits.min(3)];
        millis = first.parse::<i64>().ok()? * 10_i64.pow(3 - first.len() as u32);
        rest = &fraction[digits..];
    }
    let offset_minutes = match rest {
        "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let zone = rest[1..].replace(':', "");
            if zone.len() != 4 || !zone.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let (hours, minutes): (i64, i64) = (zone[..2].parse().ok()?, zone[2..].parse().ok()?);
            sign * (hours * 60 + minutes)
        }
    };

    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second - offset_minutes * 60;
    u64::try_from(seconds).ok().map(|seconds| seconds * 1_000 + millis as u64)
}

/// Unix milliseconds as an instant in UTC to the second, the way Todoist's
/// own examples write one: `2025-02-01T00:00:00Z`.
pub fn format_instant(ms: u64) -> String {
    let seconds = (ms / 1_000) as i64;
    let (days, of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", of_day / 3_600, of_day % 3_600 / 60, of_day % 60)
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar
/// (Howard Hinnant's `days_from_civil`, a public-domain algorithm).
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = (if year >= 0 { year } else { year - 399 }) / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The other way round: the date that many days after 1970-01-01.
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = (if shifted >= 0 { shifted } else { shifted - 146_096 }) / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_name_the_source_the_request_went_to() {
        // Todoist's words are the ones the widget has always used.
        assert_eq!(ApiError::Unauthorized.describe(SourceKind::Todoist), "Todoist did not accept the API token");
        assert_eq!(ApiError::RateLimited(None).describe(SourceKind::Todoist), "Todoist is limiting requests; trying again shortly");
        assert_eq!(
            ApiError::Rejected { status: 400, message: "Invalid search query".into() }.describe(SourceKind::Todoist),
            "Todoist refused the request (400): Invalid search query"
        );
        assert_eq!(ApiError::Server("it answered 502".into()).describe(SourceKind::Todoist), "Todoist had a problem: it answered 502");
        assert_eq!(ApiError::Network("no connection".into()).describe(SourceKind::Todoist), "could not reach Todoist: no connection");
        // Another source is named, with its own word for the token.
        assert_eq!(ApiError::Unauthorized.describe(SourceKind::Notion), "Notion did not accept the integration token");
        assert_eq!(ApiError::Network("no connection".into()).describe(SourceKind::Notion), "could not reach Notion: no connection");
        // A setup problem is already a sentence of its own.
        assert_eq!(ApiError::Setup("Choose a database in Settings.".into()).describe(SourceKind::Notion), "Choose a database in Settings.");
    }

    #[test]
    fn google_refusing_the_sign_in_says_what_to_do_and_the_rest_names_google_tasks() {
        assert_eq!(
            ApiError::Unauthorized.describe(SourceKind::GoogleTasks),
            "Google signed Tickpane out. Sign in with Google again (Settings → Google). While your Google Cloud app is in Testing, Google does this every 7 days."
        );
        assert_eq!(ApiError::Network("no connection".into()).describe(SourceKind::GoogleTasks), "could not reach Google Tasks: no connection");
        assert_eq!(ApiError::Server("it answered 503".into()).describe(SourceKind::GoogleTasks), "Google Tasks had a problem: it answered 503");
    }

    #[test]
    fn microsoft_refusing_the_sign_in_says_what_to_do_and_the_rest_names_microsoft_to_do() {
        assert_eq!(ApiError::Unauthorized.describe(SourceKind::MicrosoftTodo), "Microsoft signed Tickpane out. Sign in with Microsoft again (Settings → Microsoft).");
        assert_eq!(ApiError::Network("no connection".into()).describe(SourceKind::MicrosoftTodo), "could not reach Microsoft To Do: no connection");
        assert_eq!(ApiError::Server("it answered 503".into()).describe(SourceKind::MicrosoftTodo), "Microsoft To Do had a problem: it answered 503");
        assert_eq!(ApiError::RateLimited(Some(4)).describe(SourceKind::MicrosoftTodo), "Microsoft To Do is limiting requests; trying again shortly");
    }

    #[test]
    fn notion_page_ids_are_ids_too() {
        assert!(is_id("1429989f-e8ac-4eff-bc8f-57f56486db54"));
        assert!(is_id("1429989fe8ac4effbc8f57f56486db54"));
    }
}
