//! Google Calendar: the user's calendar list and the events of the calendars
//! chosen for the widget, mapped onto what the pages show; and, since
//! milestone 15, adding, changing and deleting the user's own events.
//!
//! Events are read as a window around now (36 hours back, 10 days ahead), one
//! occurrence of a repeating event at a time (`singleEvents`). A full read
//! keeps the `nextSyncToken` Google gives; the reads in between ask for what
//! changed since, which Google does not combine with a window, so what falls
//! outside it is dropped here. Declined, cancelled and working-location events
//! are left out.
//!
//! Writes go only to calendars the user owns (`owned`) and only to events of
//! their own without guests (`may_change`), and never send invitations or
//! updates (`sendUpdates=none`). The checks before a write are the engine's
//! (`crate::calendar`); here are the rules and the requests.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::http::{self, query_value, segment, Api, GoogleFailure, Method};
use super::GoogleAuth;
use crate::links;
use crate::source::model::{days_from_civil, format_instant, parse_instant, ApiError};

/// The window: from this long before now…
const BEFORE_MS: i64 = 36 * 60 * 60 * 1000;
/// …to this long after.
const AFTER_MS: i64 = 10 * 24 * 60 * 60 * 1000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// An all-day event is a date in its calendar's time zone; this much either
/// side of midnight UTC covers every zone.
const ZONE_SLACK_MS: i64 = 14 * 60 * 60 * 1000;
/// Descriptions are cut to this many characters.
pub const MAX_DESCRIPTION: usize = 4000;
const NO_TITLE: &str = "(No title)";
const UNNAMED: &str = "Untitled calendar";
/// The name shown for an event's calendar when the calendar list does not have it.
const UNKNOWN_CALENDAR: &str = "Google Calendar";
const PAGE_SIZE: &str = "maxResults=250";
/// The calendar list: at most this many pages of 250.
const MAX_LIST_PAGES: usize = 10;
/// One calendar's events in a full read: at most this many pages of 250.
const MAX_FULL_PAGES: usize = 10;
/// One calendar's changes: more pages than this, and a full read is cheaper.
const MAX_CHANGE_PAGES: usize = 4;
/// The longest id taken from Google.
const MAX_ID: usize = 1024;
/// The longest access role or event type taken from Google.
const MAX_WORD: usize = 64;
/// Every write: Google sends no invitation, update or cancellation to anyone.
const NO_UPDATES: &str = "sendUpdates=none";

/// Which service an event comes from. Mirrored by `CalendarProvider` in src/lib/backend.ts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CalendarProvider {
    #[default]
    Google,
    /// Outlook's events (milestone 16): always read-only.
    Outlook,
}

impl CalendarProvider {
    /// The service of an event by its key: Outlook's start with `outlook|`.
    pub fn of_key(key: &str) -> CalendarProvider {
        if key.starts_with("outlook|") {
            CalendarProvider::Outlook
        } else {
            CalendarProvider::Google
        }
    }
}

/// One of the user's calendars, as the calendar list gives it and the cache keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownCalendar {
    pub id: String,
    /// The user's own name for it, else Google's.
    pub name: String,
    /// `#rrggbb`, or none.
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub primary: bool,
    /// Google's `accessRole`: freeBusyReader, reader, writerWithoutPrivateAccess, writer or owner.
    #[serde(default)]
    pub access_role: Option<String>,
    /// Google's `dataOwner`: the email of the owner, given for secondary calendars only.
    #[serde(default)]
    pub data_owner: Option<String>,
}

/// A calendar for Settings. Mirrored by `CalendarInfo` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarInfo {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub primary: bool,
    /// Chosen for the widget.
    pub chosen: bool,
    /// Tickpane may add and change events on it now: the user owns it, and
    /// the write permission was granted.
    pub writable: bool,
}

/// A start or end as Google gives it: `date` for an all-day event, else
/// `dateTime` with its offset, and the zone it was made in. Mirrored by
/// `EventTime` in src/lib/backend.ts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTime {
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub date_time: Option<String>,
    #[serde(default)]
    pub time_zone: Option<String>,
}

/// An event as the cache keeps it: what the pages are shown, and what is
/// needed to place it, show it once and open it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredEvent {
    pub id: String,
    /// The same event on two calendars has the same one.
    #[serde(default)]
    pub ical_uid: Option<String>,
    pub title: String,
    pub start: EventTime,
    pub end: EventTime,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// The repeating event this is one occurrence of.
    #[serde(default)]
    pub series: Option<String>,
    #[serde(default)]
    pub tentative: bool,
    /// The event's page in Google Calendar; kept only when it passes `links::is_calendar_link`.
    #[serde(default)]
    pub link: Option<String>,
    /// The organizer is the calendar this copy is on (`organizer.self`).
    #[serde(default)]
    pub organizer_self: bool,
    /// Anyone but the user is invited, or Google left the guests out of its answer.
    #[serde(default)]
    pub guests: bool,
    /// Its name and times cannot be changed (`locked`).
    #[serde(default)]
    pub locked: bool,
    /// A copy of an event whose changes are not shared with the others (`privateCopy`).
    #[serde(default)]
    pub private_copy: bool,
    /// Google's `eventType` when it gave one: default, birthday, focusTime, outOfOffice, workingLocation, fromGmail.
    #[serde(default)]
    pub event_type: Option<String>,
    /// Google's `etag` of the event as it was read (or answered to a write):
    /// a change or a delete goes with `If-Match`, so that it is made only to
    /// the event as the widget showed it. None in a cache from before it was kept.
    #[serde(default)]
    pub etag: Option<String>,
}

/// An event as the pages show it. Mirrored by `CalendarEvent` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEvent {
    /// `<calendarId>|<eventId>`, for `open_event`, `change_event` and `delete_event`.
    pub key: String,
    pub provider: CalendarProvider,
    /// Tickpane may change it: worked out in Rust (`editable`), never taken from the page.
    pub editable: bool,
    pub calendar_id: String,
    pub calendar_name: String,
    /// The calendar's colour, `#rrggbb`, or none.
    pub color: Option<String>,
    pub title: String,
    pub start: EventTime,
    /// For an all-day event the day after its last day, as Google gives it.
    pub end: EventTime,
    pub all_day: bool,
    pub location: Option<String>,
    /// Plain text, links as `[text](https://…)`, at most `MAX_DESCRIPTION` characters.
    pub description: Option<String>,
    /// One occurrence of a repeating event.
    pub recurring: bool,
    /// Not confirmed, or the user answered "maybe".
    pub tentative: bool,
    /// "Open in Google Calendar" can open it.
    pub has_link: bool,
}

/// What one item of the calendar list does to the calendars known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListChange {
    Put(KnownCalendar),
    /// Deleted, hidden, or only free/busy: not one the widget can show.
    Remove(String),
}

/// What one event Google answered with does to the events known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventChange {
    Put(StoredEvent),
    /// Cancelled, declined, a working location, outside the window, or
    /// unreadable. For a repeating event's own id, every occurrence goes.
    Remove(String),
}

/// From now − 36 hours to now + 10 days, in Unix milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    from_ms: i64,
    to_ms: i64,
}

impl Window {
    pub fn around(now_ms: u64) -> Window {
        let now = i64::try_from(now_ms).unwrap_or(i64::MAX / 2);
        Window { from_ms: now - BEFORE_MS, to_ms: now + AFTER_MS }
    }

    /// `timeMin` and `timeMax` as Google takes them: RFC 3339 in UTC.
    pub fn bounds(&self) -> (String, String) {
        (format_instant(self.from_ms.max(0) as u64), format_instant(self.to_ms.max(0) as u64))
    }

    /// Whether the event touches the window. An all-day event is taken
    /// generously, since its dates are in a zone not known here; the page
    /// places it on its days.
    pub fn holds(&self, event: &StoredEvent) -> bool {
        span(event).is_some_and(|(start, end)| end > self.from_ms && start < self.to_ms)
    }
}

fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str).filter(|text| !text.is_empty())
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

/// An id Google gave, as far as it can be one.
fn plausible_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len()) && !id.chars().any(|character| character.is_whitespace() || character.is_control())
}

/// `#rrggbb`, exactly.
pub fn is_hex_colour(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

/// `YYYY-MM-DD` as Unix milliseconds of its midnight UTC.
pub(crate) fn day_ms(date: &str) -> Option<i64> {
    let bytes = date.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    let (year, month, day): (i64, i64, i64) = (date[..4].parse().ok()?, date[5..7].parse().ok()?, date[8..].parse().ok()?);
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then(|| days_from_civil(year, month, day) * DAY_MS)
}

fn instant_ms(time: &EventTime) -> Option<i64> {
    time.date_time.as_deref().and_then(parse_instant).and_then(|ms| i64::try_from(ms).ok())
}

/// Where an event lies, in Unix milliseconds: start and end. All-day events
/// take the slack of every time zone.
fn span(event: &StoredEvent) -> Option<(i64, i64)> {
    if let Some(start) = event.start.date.as_deref().and_then(day_ms) {
        let end = event.end.date.as_deref().and_then(day_ms).filter(|end| *end > start).unwrap_or(start + DAY_MS);
        return Some((start - ZONE_SLACK_MS, end + ZONE_SLACK_MS));
    }
    let start = instant_ms(&event.start)?;
    let end = instant_ms(&event.end).filter(|end| *end > start).unwrap_or(start + 1);
    Some((start, end))
}

/// What sorts an event: its start, an all-day event at its date's midnight UTC.
fn sort_key(event: &StoredEvent) -> i64 {
    event.start.date.as_deref().and_then(day_ms).or_else(|| instant_ms(&event.start)).unwrap_or(i64::MAX)
}

/// The same start, however it is written: the date, or the instant.
fn start_key(event: &StoredEvent) -> String {
    match (&event.start.date, instant_ms(&event.start)) {
        (Some(date), _) => format!("d{date}"),
        (None, Some(at)) => format!("t{at}"),
        (None, None) => String::new(),
    }
}

/// An item of the calendar list.
pub fn list_change(value: &Value) -> Option<ListChange> {
    let id = text(value, "id").filter(|id| plausible_id(id))?.to_string();
    if flag(value, "deleted") || flag(value, "hidden") || text(value, "accessRole") == Some("freeBusyReader") {
        return Some(ListChange::Remove(id));
    }
    let name = ["summaryOverride", "summary"]
        .iter()
        .filter_map(|field| text(value, field))
        .map(str::trim)
        .find(|name| !name.is_empty())
        .unwrap_or(UNNAMED)
        .to_string();
    let color = text(value, "backgroundColor").filter(|colour| is_hex_colour(colour)).map(str::to_string);
    let access_role = text(value, "accessRole").filter(|role| role.len() <= MAX_WORD).map(str::to_string);
    let data_owner = text(value, "dataOwner").filter(|owner| plausible_id(owner)).map(str::to_string);
    Some(ListChange::Put(KnownCalendar { id, name, color, primary: flag(value, "primary"), access_role, data_owner }))
}

/// Folds list items into the calendars known, keeping Google's order; new ones go last.
pub fn merge_list(known: &mut Vec<KnownCalendar>, changes: Vec<ListChange>) {
    for change in changes {
        match change {
            ListChange::Put(calendar) => match known.iter_mut().find(|each| each.id == calendar.id) {
                Some(slot) => *slot = calendar,
                None => known.push(calendar),
            },
            ListChange::Remove(id) => known.retain(|each| each.id != id),
        }
    }
}

/// The calendars for Settings, with which are chosen and, with the write
/// permission (`write`), which Tickpane may add events to.
pub fn infos(calendars: &[KnownCalendar], chosen: &[String], write: bool) -> Vec<CalendarInfo> {
    let primary = primary_id(calendars);
    calendars.iter().map(|calendar| info(calendar, chosen.contains(&calendar.id), write && owned(calendar, primary))).collect()
}

/// One calendar as Settings and the add form show it.
pub fn info(calendar: &KnownCalendar, chosen: bool, writable: bool) -> CalendarInfo {
    CalendarInfo { id: calendar.id.clone(), name: calendar.name.clone(), color: calendar.color.clone(), primary: calendar.primary, chosen, writable }
}

/// The id of the user's primary calendar, when the list has it.
pub fn primary_id(calendars: &[KnownCalendar]) -> Option<&str> {
    calendars.iter().find(|calendar| calendar.primary).map(|calendar| calendar.id.as_str())
}

/// The user owns the calendar: it is their primary one, or they are its owner
/// (`accessRole` owner) and its data is theirs (`dataOwner` is the primary
/// calendar's id, in any case). Owner access alone is not enough: several
/// people can have it on a calendar shared with them, and a secondary
/// calendar without a `dataOwner` is not taken as the user's.
pub fn owned(calendar: &KnownCalendar, primary_id: Option<&str>) -> bool {
    if calendar.primary {
        return true;
    }
    let owner = calendar.access_role.as_deref() == Some("owner");
    let theirs = matches!((calendar.data_owner.as_deref(), primary_id), (Some(data_owner), Some(primary)) if data_owner.eq_ignore_ascii_case(primary));
    owner && theirs
}

/// The event may be changed from Tickpane, as far as the event goes: the
/// user organizes it, nobody else is invited (a change without telling the
/// guests would leave their copies wrong), Google does not lock it, it is no
/// private copy, and it is an ordinary event (not a birthday, focus time,
/// out of office, working location or one from Gmail).
pub fn may_change(event: &StoredEvent) -> bool {
    event.organizer_self && !event.guests && !event.locked && !event.private_copy && event.event_type.as_deref().is_none_or(|kind| kind == "default")
}

/// A start or end as Google gives it; `None` when it cannot be read.
fn time_of(value: &Value) -> Option<EventTime> {
    let time_zone = text(value, "timeZone").filter(|zone| zone.len() <= 100 && !zone.chars().any(char::is_control)).map(str::to_string);
    if let Some(date) = text(value, "date").filter(|date| day_ms(date).is_some()) {
        return Some(EventTime { date: Some(date.to_string()), date_time: None, time_zone });
    }
    let date_time = text(value, "dateTime").filter(|time| parse_instant(time).is_some())?;
    Some(EventTime { date: None, date_time: Some(date_time.to_string()), time_zone })
}

/// The user's own answer to the event's invitation, if they were invited.
fn own_answer(value: &Value) -> Option<&str> {
    value.get("attendees")?.as_array()?.iter().find(|attendee| flag(attendee, "self")).and_then(|attendee| text(attendee, "responseStatus"))
}

/// Events the widget never shows: cancelled, declined by the user, and the
/// working-location entries of Google Calendar.
fn left_out(value: &Value) -> bool {
    text(value, "status") == Some("cancelled") || text(value, "eventType") == Some("workingLocation") || own_answer(value) == Some("declined")
}

/// Someone but the user is invited, or Google left the guests out of its answer.
fn has_guests(value: &Value) -> bool {
    let others = value.get("attendees").and_then(Value::as_array).is_some_and(|attendees| attendees.iter().any(|attendee| !flag(attendee, "self")));
    others || flag(value, "attendeesOmitted")
}

/// An event Google answered with, as it is kept; `None` when it cannot be read.
fn stored_of(value: &Value, id: &str) -> Option<StoredEvent> {
    let start = time_of(value.get("start")?)?;
    let all_day = start.date.is_some();
    // An end of the other kind, or none, is taken as the start.
    let end = value.get("end").and_then(time_of).filter(|end| end.date.is_some() == all_day).unwrap_or_else(|| start.clone());
    let title = text(value, "summary").map(str::trim).filter(|title| !title.is_empty()).unwrap_or(NO_TITLE).to_string();
    let location = text(value, "location").map(str::trim).filter(|location| !location.is_empty()).map(str::to_string);
    Some(StoredEvent {
        id: id.to_string(),
        ical_uid: text(value, "iCalUID").map(str::to_string),
        title,
        start,
        end,
        all_day,
        location,
        description: text(value, "description").and_then(plain_text),
        series: text(value, "recurringEventId").filter(|series| plausible_id(series)).map(str::to_string),
        tentative: text(value, "status") == Some("tentative") || own_answer(value) == Some("tentative"),
        link: text(value, "htmlLink").filter(|link| links::is_calendar_link(link)).map(str::to_string),
        organizer_self: value.get("organizer").is_some_and(|organizer| flag(organizer, "self")),
        guests: has_guests(value),
        locked: flag(value, "locked"),
        private_copy: flag(value, "privateCopy"),
        event_type: text(value, "eventType").filter(|kind| kind.len() <= MAX_WORD).map(str::to_string),
        // Sent back as a header: as plausible as an id, and ASCII only.
        etag: text(value, "etag").filter(|etag| plausible_id(etag) && etag.is_ascii()).map(str::to_string),
    })
}

/// The event an answer to a write holds, with its id; `None` when it cannot be read.
pub fn stored_event(value: &Value) -> Option<StoredEvent> {
    let id = text(value, "id").filter(|id| plausible_id(id))?;
    stored_of(value, id)
}

/// What an event Google answered with does to the events known; `None` for
/// an item without a usable id, and for a repeating event's own entry, which
/// a read of single occurrences only brings when it is cancelled.
pub fn event_change(value: &Value, window: Window) -> Option<EventChange> {
    let id = text(value, "id").filter(|id| plausible_id(id))?.to_string();
    if left_out(value) {
        return Some(EventChange::Remove(id));
    }
    if value.get("recurrence").is_some() {
        return None;
    }
    match stored_of(value, &id) {
        Some(event) if window.holds(&event) => Some(EventChange::Put(event)),
        _ => Some(EventChange::Remove(id)),
    }
}

/// Folds changes into a calendar's events. Returns whether anything changed.
pub fn merge_events(events: &mut Vec<StoredEvent>, changes: Vec<EventChange>) -> bool {
    let mut changed = false;
    for change in changes {
        match change {
            EventChange::Put(event) => match events.iter_mut().find(|each| each.id == event.id) {
                Some(slot) => {
                    changed |= *slot != event;
                    *slot = event;
                }
                None => {
                    events.push(event);
                    changed = true;
                }
            },
            EventChange::Remove(id) => {
                let before = events.len();
                events.retain(|each| each.id != id && each.series.as_deref() != Some(id.as_str()));
                changed |= events.len() != before;
            }
        }
    }
    changed
}

/// The chosen calendars in the order their copies of a shared event win: the
/// primary calendar first, then the rest as they were chosen.
pub fn precedence<'a>(chosen: &'a [String], calendars: &[KnownCalendar]) -> Vec<&'a str> {
    let primary = |id: &str| calendars.iter().any(|calendar| calendar.primary && calendar.id == id);
    let mut order: Vec<&str> = chosen.iter().map(String::as_str).filter(|id| primary(id)).collect();
    order.extend(chosen.iter().map(String::as_str).filter(|id| !primary(id)));
    order
}

/// One calendar's events for `assemble`.
pub struct Shown<'a> {
    pub id: &'a str,
    pub calendar: Option<&'a KnownCalendar>,
    pub events: &'a [StoredEvent],
    /// Tickpane may change events on it now: chosen, owned, and the write permission granted.
    pub writable: bool,
}

/// An event of the calendar `calendar_id` as the pages show it. `writable`:
/// Tickpane may change events on that calendar now.
pub fn shown(calendar_id: &str, calendar: Option<&KnownCalendar>, writable: bool, event: &StoredEvent) -> CalendarEvent {
    CalendarEvent {
        key: format!("{calendar_id}|{}", event.id),
        provider: CalendarProvider::Google,
        editable: writable && may_change(event),
        calendar_id: calendar_id.to_string(),
        calendar_name: calendar.map_or(UNKNOWN_CALENDAR, |calendar| calendar.name.as_str()).to_string(),
        color: calendar.and_then(|calendar| calendar.color.clone()).filter(|colour| is_hex_colour(colour)),
        title: event.title.clone(),
        start: event.start.clone(),
        end: event.end.clone(),
        all_day: event.all_day,
        location: event.location.clone(),
        description: event.description.clone(),
        recurring: event.series.is_some(),
        tentative: event.tentative,
        has_link: event.link.as_deref().is_some_and(links::is_calendar_link),
    }
}

/// The events the pages show: those in the window, an event that is on two
/// chosen calendars once (by `iCalUID` and start; the first calendar given
/// keeps it), sorted by start.
pub fn assemble(calendars: &[Shown<'_>], window: Window) -> Vec<CalendarEvent> {
    let mut seen = HashSet::new();
    let mut found: Vec<(i64, CalendarEvent)> = Vec::new();
    for each in calendars {
        for event in each.events {
            if !window.holds(event) {
                continue;
            }
            if let Some(uid) = &event.ical_uid {
                if !seen.insert((uid.clone(), start_key(event))) {
                    continue;
                }
            }
            found.push((sort_key(event), shown(each.id, each.calendar, each.writable, event)));
        }
    }
    found.sort_by(|(a_at, a), (b_at, b)| a_at.cmp(b_at).then_with(|| a.title.cmp(&b.title)).then_with(|| a.key.cmp(&b.key)));
    found.into_iter().map(|(_, event)| event).collect()
}

// ------------------------------------------------------------------ descriptions

/// Google's description, which may hold HTML, as plain text: tags dropped,
/// a line break where `<br>`, `</p>`, `</li>` and the like end a line,
/// entities decoded, and links to https pages as `[text](https://…)`. At most
/// `MAX_DESCRIPTION` characters; `None` when nothing is left.
pub fn plain_text(html: &str) -> Option<String> {
    let mut out = Text::default();
    let mut rest = html;
    while let Some(at) = rest.find(['<', '&']) {
        out.push(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with('&') {
            let (decoded, used) = entity(rest);
            out.push(&decoded);
            rest = &rest[used..];
            continue;
        }
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        // A tag starts with a letter or a slash; anything else is a "<" in the text.
        let tag_like = rest[1..].starts_with(|character: char| character.is_ascii_alphabetic() || character == '/' || character == '!');
        let Some(end) = rest.find('>').filter(|_| tag_like) else {
            out.push("<");
            rest = &rest[1..];
            continue;
        };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        let closing = tag.starts_with('/');
        let body = tag.trim_start_matches('/');
        let name_end = body.find(|character: char| !character.is_ascii_alphanumeric()).unwrap_or(body.len());
        let name = body[..name_end].to_ascii_lowercase();
        match name.as_str() {
            "br" => out.line_break(),
            "a" if closing => out.close_link(),
            "a" => {
                out.close_link();
                out.link = Some((attribute(&body[name_end..], "href").map(|href| decode_entities(&href)), String::new()));
            }
            "script" | "style" if !closing => {
                // Their content is not text.
                let lower = rest.to_ascii_lowercase();
                rest = lower.find(&format!("</{name}")).map_or("", |at| &rest[at..]);
            }
            "p" | "div" | "li" | "ul" | "ol" | "tr" | "table" | "blockquote" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "hr" => out.block(),
            _ => {}
        }
    }
    out.push(rest);
    out.close_link();
    tidy(&out.text)
}

/// The text being made, and the link being read, if inside one: its address and its text.
#[derive(Default)]
struct Text {
    text: String,
    link: Option<(Option<String>, String)>,
}

impl Text {
    fn push(&mut self, piece: &str) {
        match &mut self.link {
            Some((_, text)) => text.push_str(piece),
            None => self.text.push_str(piece),
        }
    }

    /// A `<br>`: always a new line.
    fn line_break(&mut self) {
        match &mut self.link {
            Some((_, text)) => text.push(' '),
            None => self.text.push('\n'),
        }
    }

    /// The edge of a paragraph or list item: a new line, unless at the start of one.
    fn block(&mut self) {
        match &mut self.link {
            Some((_, text)) => text.push(' '),
            None => {
                if !self.text.is_empty() && !self.text.ends_with('\n') {
                    self.text.push('\n');
                }
            }
        }
    }

    fn close_link(&mut self) {
        let Some((href, text)) = self.link.take() else {
            return;
        };
        let shown: String = text.split_whitespace().collect::<Vec<_>>().join(" ").replace('[', "(").replace(']', ")");
        match href.as_deref().map(str::trim).filter(|href| is_https(href)) {
            Some(href) => {
                let href = safe_href(href);
                let shown = if shown.is_empty() { href.clone() } else { shown };
                self.text.push_str(&format!("[{shown}]({href})"));
            }
            None => self.text.push_str(&shown),
        }
    }
}

fn is_https(href: &str) -> bool {
    href.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        && href.len() > 8
        && !href.chars().any(|character| character.is_whitespace() || character.is_control())
}

/// An address that cannot end the `(…)` of a link early.
fn safe_href(href: &str) -> String {
    let mut out = String::with_capacity(href.len());
    for character in href.chars() {
        match character {
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '"' => out.push_str("%22"),
            '\\' => out.push_str("%5C"),
            other => out.push(other),
        }
    }
    out
}

/// The value of attribute `wanted` among a tag's attributes.
fn attribute(attributes: &str, wanted: &str) -> Option<String> {
    let mut rest = attributes;
    loop {
        rest = rest.trim_start_matches(|character: char| character.is_whitespace() || character == '/');
        if rest.is_empty() {
            return None;
        }
        let name_end = rest.find(|character: char| character.is_whitespace() || character == '=' || character == '/').unwrap_or(rest.len());
        let name = &rest[..name_end];
        rest = rest[name_end..].trim_start();
        let mut value = None;
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (found, remaining) = match after.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let inner = &after[1..];
                    let end = inner.find(quote).unwrap_or(inner.len());
                    (&inner[..end], inner.get(end + 1..).unwrap_or(""))
                }
                _ => {
                    let end = after.find(char::is_whitespace).unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            value = Some(found);
            rest = remaining;
        }
        if !name.is_empty() && name.eq_ignore_ascii_case(wanted) {
            return value.map(str::to_string);
        }
    }
}

/// The character an entity at the start of `text` stands for, and how many
/// bytes it took; an `&` that starts none stays as it is.
fn entity(text: &str) -> (String, usize) {
    let end = text.char_indices().take(12).find(|(_, character)| *character == ';').map(|(at, _)| at);
    let Some(end) = end else {
        return ("&".to_string(), 1);
    };
    let name = &text[1..end];
    let decoded = match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => {
            let number = match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => name.strip_prefix('#').and_then(|decimal| decimal.parse().ok()),
            };
            number.and_then(char::from_u32).filter(|character| !character.is_control() || *character == '\n' || *character == '\t')
        }
    };
    match decoded {
        Some(character) => (character.to_string(), end + 1),
        None => ("&".to_string(), 1),
    }
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let (decoded, used) = entity(&rest[at..]);
        out.push_str(&decoded);
        rest = &rest[at + used..];
    }
    out.push_str(rest);
    out
}

/// Spaces collapsed, lines trimmed, at most one empty line in a row, none at
/// either end; cut to `MAX_DESCRIPTION` characters.
fn tidy(text: &str) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        let line: String = line.chars().filter(|character| !character.is_control()).collect();
        if line.is_empty() && lines.last().is_none_or(String::is_empty) {
            continue;
        }
        lines.push(line);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let joined = lines.join("\n");
    if joined.is_empty() {
        return None;
    }
    if joined.chars().count() <= MAX_DESCRIPTION {
        return Some(joined);
    }
    let mut cut: String = joined.chars().take(MAX_DESCRIPTION - 1).collect();
    cut.push('…');
    Some(cut)
}

// ------------------------------------------------------------------ reading

/// The items of a list answer, page after page.
struct Paged {
    items: Vec<Value>,
    /// The last page's `nextSyncToken`, when Google gave one.
    sync_token: Option<String>,
    /// There were more pages than were read.
    more: bool,
}

async fn pages(auth: &GoogleAuth, secret: &str, path_and_query: &str, max_pages: usize) -> Result<Paged, GoogleFailure> {
    let mut items = Vec::new();
    let mut next: Option<String> = None;
    for _ in 0..max_pages {
        let page = match &next {
            Some(token) => format!("{path_and_query}&pageToken={}", query_value(token)),
            None => path_and_query.to_string(),
        };
        let answer = http::call(auth, secret, Api::Calendar, Method::Get, &page, None).await?;
        if let Some(found) = answer.body.get("items").and_then(Value::as_array) {
            items.extend(found.iter().cloned());
        }
        next = text(&answer.body, "nextPageToken").map(str::to_string);
        if next.is_none() {
            let sync_token = text(&answer.body, "nextSyncToken").map(str::to_string);
            return Ok(Paged { items, sync_token, more: false });
        }
    }
    Ok(Paged { items, sync_token: None, more: true })
}

/// The calendar list as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListRead {
    /// Every calendar, in Google's order.
    Full(Vec<KnownCalendar>),
    /// What changed since the sync token.
    Changes(Vec<ListChange>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListAnswer {
    pub read: ListRead,
    /// For the next read of the list.
    pub sync_token: Option<String>,
}

impl ListAnswer {
    /// Puts the answer into the calendars known.
    pub fn apply(self, known: &mut Vec<KnownCalendar>) {
        match self.read {
            ListRead::Full(calendars) => *known = calendars,
            ListRead::Changes(changes) => merge_list(known, changes),
        }
    }
}

/// Reads the calendar list: what changed since `sync_token`, or, without one
/// or when Google no longer takes it, every calendar the user can read.
pub async fn read_list(auth: &GoogleAuth, secret: &str, sync_token: Option<&str>) -> Result<ListAnswer, ApiError> {
    if let Some(token) = sync_token {
        // minAccessRole cannot go with a sync token; free/busy calendars are left out here.
        let query = format!("users/me/calendarList?syncToken={}&{PAGE_SIZE}", query_value(token));
        match pages(auth, secret, &query, MAX_LIST_PAGES).await {
            Ok(paged) if !paged.more => {
                let changes = paged.items.iter().filter_map(list_change).collect();
                return Ok(ListAnswer { read: ListRead::Changes(changes), sync_token: paged.sync_token });
            }
            // More changes than pages: the whole list instead.
            Ok(_) => {}
            Err(failure) if matches!(failure.status(), Some(410 | 400)) => {}
            Err(failure) => return Err(failure.into_api(Api::Calendar)),
        }
    }
    let query = format!("users/me/calendarList?minAccessRole=reader&{PAGE_SIZE}");
    let paged = pages(auth, secret, &query, MAX_LIST_PAGES).await.map_err(|failure| failure.into_api(Api::Calendar))?;
    if paged.more {
        eprintln!("google calendar: the account has more calendars than are shown");
    }
    let mut calendars = Vec::new();
    merge_list(&mut calendars, paged.items.iter().filter_map(list_change).collect());
    Ok(ListAnswer { read: ListRead::Full(calendars), sync_token: paged.sync_token.filter(|_| !paged.more) })
}

/// One calendar's events as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventsRead {
    /// Every event in the window.
    Full { events: Vec<StoredEvent>, sync_token: Option<String> },
    /// What changed since the sync token, already cut to the window.
    Changes { changes: Vec<EventChange>, sync_token: Option<String> },
    /// The calendar is not there, or no longer readable by this account.
    Gone,
}

/// What a failed request for a calendar's events means.
enum Refused {
    /// The sync token is no longer taken: read everything.
    Again,
    Gone,
    Failed(ApiError),
}

fn refused(failure: GoogleFailure, incremental: bool) -> Refused {
    match failure.status() {
        Some(410 | 400) if incremental => Refused::Again,
        Some(404) => Refused::Gone,
        _ => match failure.into_api(Api::Calendar) {
            // Not a permission of the sign-in, nor a limit: this calendar is closed to the account.
            ApiError::Rejected { status: 403, .. } => Refused::Gone,
            other => Refused::Failed(other),
        },
    }
}

/// Reads a calendar's events: what changed since `sync_token`, or, without
/// one, when Google no longer takes it, or when the changes run past four
/// pages, every event in `window`.
pub async fn read_events(auth: &GoogleAuth, secret: &str, calendar_id: &str, sync_token: Option<&str>, window: Window) -> Result<EventsRead, ApiError> {
    let path = format!("calendars/{}/events", segment(calendar_id));
    if let Some(token) = sync_token {
        let query = format!("{path}?singleEvents=true&syncToken={}&{PAGE_SIZE}", query_value(token));
        match pages(auth, secret, &query, MAX_CHANGE_PAGES).await {
            Ok(paged) if !paged.more => {
                let changes = paged.items.iter().filter_map(|item| event_change(item, window)).collect();
                return Ok(EventsRead::Changes { changes, sync_token: paged.sync_token });
            }
            Ok(_) => {}
            Err(failure) => match refused(failure, true) {
                Refused::Again => {}
                Refused::Gone => return Ok(EventsRead::Gone),
                Refused::Failed(error) => return Err(error),
            },
        }
    }
    let (time_min, time_max) = window.bounds();
    let query = format!("{path}?singleEvents=true&timeMin={}&timeMax={}&{PAGE_SIZE}", query_value(&time_min), query_value(&time_max));
    let paged = match pages(auth, secret, &query, MAX_FULL_PAGES).await {
        Ok(paged) => paged,
        Err(failure) => {
            return match refused(failure, false) {
                Refused::Gone => Ok(EventsRead::Gone),
                Refused::Failed(error) => Err(error),
                Refused::Again => Err(ApiError::Server("it did not take a read of the calendar".to_string())),
            }
        }
    };
    if paged.more {
        eprintln!("google calendar: a calendar has more events in the window than are shown");
    }
    let mut events = Vec::new();
    let puts = paged.items.iter().filter_map(|item| event_change(item, window)).filter(|change| matches!(change, EventChange::Put(_))).collect();
    merge_events(&mut events, puts);
    Ok(EventsRead::Full { events, sync_token: paged.sync_token.filter(|_| !paged.more) })
}

// ------------------------------------------------------------------ writing

/// A start or end as it is written: all three keys, those not used `null`, so
/// that a change from a timed event to an all-day one clears its `dateTime`.
pub fn time_body(time: &EventTime) -> Value {
    json!({ "date": time.date, "dateTime": time.date_time, "timeZone": time.time_zone })
}

/// What adding an event sends: its name, start and end, nothing else.
pub fn insert_body(title: &str, start: &EventTime, end: &EventTime) -> Value {
    json!({ "summary": title, "start": time_body(start), "end": time_body(end) })
}

/// What changing an event sends: only its new name, its new start and end, or both.
pub fn edit_body(title: Option<&str>, times: Option<(&EventTime, &EventTime)>) -> Value {
    let mut body = Map::new();
    if let Some(title) = title {
        body.insert("summary".to_string(), Value::from(title));
    }
    if let Some((start, end)) = times {
        body.insert("start".to_string(), time_body(start));
        body.insert("end".to_string(), time_body(end));
    }
    Value::Object(body)
}

/// What cancelling one occurrence of a repeating event sends, as Google's guide does it.
pub fn cancel_body() -> Value {
    json!({ "status": "cancelled" })
}

/// A calendar's events, or one of them, with ids as single segments; never sending updates.
fn event_path(calendar_id: &str, event_id: Option<&str>) -> String {
    match event_id {
        Some(event_id) => format!("calendars/{}/events/{}?{NO_UPDATES}", segment(calendar_id), segment(event_id)),
        None => format!("calendars/{}/events?{NO_UPDATES}", segment(calendar_id)),
    }
}

/// Adds an event (`insert_body`); the answer is the event as Google made it.
pub async fn insert_event(auth: &GoogleAuth, secret: &str, calendar_id: &str, body: Value) -> Result<Value, GoogleFailure> {
    Ok(http::call(auth, secret, Api::Calendar, Method::Post, &event_path(calendar_id, None), Some(body)).await?.body)
}

/// Changes an event, or one occurrence by its own id (`edit_body`, `cancel_body`);
/// what is not in `body` stays. The answer is the event as it is now. With
/// `etag` (the event's as it was read), Google changes it only while it is
/// still that one, and answers 412 otherwise.
// Google's guide says If-Match for "update or delete"; that patch and an
// occurrence's own id take it the same way is not verified against Google.
pub async fn patch_event(auth: &GoogleAuth, secret: &str, calendar_id: &str, event_id: &str, etag: Option<&str>, body: Value) -> Result<Value, GoogleFailure> {
    Ok(http::call_matching(auth, secret, Api::Calendar, Method::Patch, &event_path(calendar_id, Some(event_id)), Some(body), etag).await?.body)
}

/// Deletes an event that is not an occurrence, only while its etag is still
/// `etag`, when one is given. One already deleted (410) or not there (404) is done.
pub async fn delete_event(auth: &GoogleAuth, secret: &str, calendar_id: &str, event_id: &str, etag: Option<&str>) -> Result<(), GoogleFailure> {
    match http::call_matching(auth, secret, Api::Calendar, Method::Delete, &event_path(calendar_id, Some(event_id)), None, etag).await {
        Ok(_) => Ok(()),
        Err(failure) if matches!(failure.status(), Some(404 | 410)) => Ok(()),
        Err(failure) => Err(failure),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::google::http::script::{self, Script};
    use crate::google::testing;

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    /// 2026-11-12T10:00:00Z.
    const NOW: u64 = 1_762_941_600_000 + 365 * 24 * 60 * 60 * 1000;

    fn window() -> Window {
        Window::around(NOW)
    }

    fn put(value: Value) -> StoredEvent {
        match event_change(&value, window()) {
            Some(EventChange::Put(event)) => event,
            other => panic!("expected an event, got {other:?}"),
        }
    }

    fn timed(id: &str, start: &str, end: &str) -> Value {
        json!({ "id": id, "status": "confirmed", "summary": id, "start": { "dateTime": start, "timeZone": "Europe/Bucharest" }, "end": { "dateTime": end, "timeZone": "Europe/Bucharest" }, "htmlLink": format!("https://www.google.com/calendar/event?eid={id}") })
    }

    #[test]
    fn the_window_runs_from_36_hours_back_to_10_days_ahead_in_utc() {
        assert_eq!(format_instant(NOW), "2026-11-12T10:00:00Z");
        assert_eq!(window().bounds(), ("2026-11-10T22:00:00Z".to_string(), "2026-11-22T10:00:00Z".to_string()));
        let at = |start: &str, end: &str| put_or_none(timed("e", start, end));
        assert!(at("2026-11-10T21:00:00Z", "2026-11-10T22:30:00Z"), "ends inside");
        assert!(!at("2026-11-10T21:00:00Z", "2026-11-10T22:00:00Z"), "ends as it opens");
        assert!(at("2026-11-22T09:59:00+00:00", "2026-11-22T11:00:00Z"), "starts inside");
        assert!(!at("2026-11-22T12:00:00+02:00", "2026-11-22T13:00:00+02:00"), "starts as it closes");
        // All-day: by date, generously.
        let day = |start: &str, end: &str| put_or_none(json!({ "id": "d", "start": { "date": start }, "end": { "date": end } }));
        assert!(day("2026-11-10", "2026-11-11"));
        assert!(day("2026-11-22", "2026-11-23"));
        assert!(!day("2026-11-08", "2026-11-09"));
        assert!(!day("2026-11-24", "2026-11-25"));
    }

    fn put_or_none(value: Value) -> bool {
        matches!(event_change(&value, window()), Some(EventChange::Put(_)))
    }

    #[test]
    fn an_event_keeps_what_the_page_shows_as_google_gave_it() {
        let event = put(json!({
            "id": "abc123", "status": "confirmed", "summary": "  Dentist  ", "location": "12 Example Street",
            "start": { "dateTime": "2026-11-12T15:00:00+02:00", "timeZone": "Europe/Bucharest" },
            "end": { "dateTime": "2026-11-12T16:00:00+02:00", "timeZone": "Europe/Bucharest" },
            "iCalUID": "abc123@google.com", "recurringEventId": "series1",
            "htmlLink": "https://www.google.com/calendar/event?eid=YWJj",
            "attendees": [{ "email": "someone@example.com", "responseStatus": "declined" }, { "email": "me@example.com", "self": true, "responseStatus": "tentative" }]
        }));
        assert_eq!(event.title, "Dentist");
        assert_eq!(event.start, EventTime { date: None, date_time: Some("2026-11-12T15:00:00+02:00".into()), time_zone: Some("Europe/Bucharest".into()) });
        assert!(!event.all_day && event.tentative);
        assert_eq!(event.series.as_deref(), Some("series1"));
        assert_eq!(event.location.as_deref(), Some("12 Example Street"));
        assert_eq!(event.link.as_deref(), Some("https://www.google.com/calendar/event?eid=YWJj"));

        // No title, all day, a link elsewhere, status tentative.
        let day = put(json!({ "id": "d1", "status": "tentative", "summary": " ", "start": { "date": "2026-11-12" }, "end": { "date": "2026-11-15" }, "htmlLink": "https://www.google.com/maps/x" }));
        assert_eq!(day.title, "(No title)");
        assert!(day.all_day && day.tentative && day.link.is_none() && day.series.is_none());
        assert_eq!(day.end.date.as_deref(), Some("2026-11-15"));
        // An end of the other kind, or none, is the start.
        let odd = put(json!({ "id": "o", "start": { "date": "2026-11-12" }, "end": { "dateTime": "2026-11-13T10:00:00Z" } }));
        assert_eq!(odd.end, odd.start);
        // No readable start, no id: not an event.
        assert_eq!(event_change(&json!({ "id": "x", "start": { "dateTime": "soon" } }), window()), Some(EventChange::Remove("x".into())));
        assert_eq!(event_change(&json!({ "summary": "no id" }), window()), None);
    }

    #[test]
    fn cancelled_declined_and_working_location_events_are_left_out() {
        let base = timed("e1", "2026-11-12T15:00:00Z", "2026-11-12T16:00:00Z");
        let with = |field: &str, value: Value| {
            let mut event = base.clone();
            event[field] = value;
            event_change(&event, window())
        };
        let gone = Some(EventChange::Remove("e1".into()));
        assert_eq!(with("status", json!("cancelled")), gone);
        assert_eq!(with("eventType", json!("workingLocation")), gone);
        assert_eq!(with("attendees", json!([{ "email": "me@example.com", "self": true, "responseStatus": "declined" }])), gone);
        // Declined by someone else is not declined by the user.
        assert!(matches!(with("attendees", json!([{ "email": "x@example.com", "responseStatus": "declined" }])), Some(EventChange::Put(_))));
        assert!(matches!(with("eventType", json!("focusTime")), Some(EventChange::Put(_))));
        // A cancelled item with nothing but its id, as a read of changes gives it.
        assert_eq!(event_change(&json!({ "id": "e1", "status": "cancelled" }), window()), gone);
        // A repeating event's own entry is not an occurrence.
        assert_eq!(with("recurrence", json!(["RRULE:FREQ=DAILY"])), None);
    }

    #[test]
    fn html_descriptions_become_plain_text_with_their_https_links() {
        let html = r#"<p>Agenda:</p><ul><li>Check the <a href="https://example.com/release-notes">release notes</a></li><li>Plan &amp; owners</li></ul>Bring notes<br>Thanks"#;
        assert_eq!(plain_text(html).unwrap(), "Agenda:\nCheck the [release notes](https://example.com/release-notes)\nPlan & owners\nBring notes\nThanks");
        // Plain text keeps its lines; entities of every kind.
        assert_eq!(plain_text("Line one\nLine two\n\n\n\nEnd &lt;3 &#233;t&#xE9; &nbsp;x &bogus; a & b").unwrap(), "Line one\nLine two\n\nEnd <3 été x &bogus; a & b");
        // Only https links are links; the address may hold entities and odd characters.
        assert_eq!(plain_text(r#"<a href="http://example.com">plain</a> and <a href='https://example.com/a?b=1&amp;c=(2)'>this</a>"#).unwrap(), "plain and [this](https://example.com/a?b=1&c=%282%29)");
        assert_eq!(plain_text(r#"<a href="javascript:alert(1)">click</a>"#).unwrap(), "click");
        assert_eq!(plain_text(r#"<A HREF=https://example.com/x TARGET=_blank></A>"#).unwrap(), "[https://example.com/x](https://example.com/x)");
        assert_eq!(plain_text(r#"<a data-href="https://evil.example" href="https://example.com">[x]</a>"#).unwrap(), "[(x)](https://example.com)");
        // What is not text goes; a lone "<" stays.
        assert_eq!(plain_text("<script>alert(1)</script><style>p{}</style><!-- note -->1 < 2<b>!</b>").unwrap(), "1 < 2!");
        assert_eq!(plain_text("<br><p> </p>"), None);
        assert_eq!(plain_text(""), None);
        // At most 4000 characters.
        let long = plain_text(&"é".repeat(5000)).unwrap();
        assert_eq!(long.chars().count(), MAX_DESCRIPTION);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn changes_replace_by_id_and_a_cancelled_series_takes_its_occurrences() {
        let mut events = vec![put(timed("a", "2026-11-12T15:00:00Z", "2026-11-12T16:00:00Z"))];
        let mut occurrence = put(timed("s_20261113T090000Z", "2026-11-13T09:00:00Z", "2026-11-13T09:30:00Z"));
        occurrence.series = Some("s".into());
        events.push(occurrence);
        let renamed = put(json!({ "id": "a", "summary": "Renamed", "start": { "dateTime": "2026-11-12T15:00:00Z" }, "end": { "dateTime": "2026-11-12T16:00:00Z" } }));
        assert!(merge_events(&mut events, vec![EventChange::Put(renamed.clone())]));
        assert_eq!(events[0], renamed);
        assert!(!merge_events(&mut events, vec![EventChange::Put(renamed)]));
        assert!(merge_events(&mut events, vec![EventChange::Remove("s".into())]));
        assert_eq!(events.len(), 1);
        assert!(!merge_events(&mut events, vec![EventChange::Remove("unknown".into())]));
        assert!(merge_events(&mut events, vec![EventChange::Remove("a".into())]));
        assert!(events.is_empty());
    }

    #[test]
    fn the_list_leaves_out_what_the_widget_cannot_show_and_keeps_google_s_order() {
        let items = [
            json!({ "id": "me@example.com", "summary": "Personal", "backgroundColor": "#9fe1e7", "primary": true, "accessRole": "owner" }),
            json!({ "id": "work@example.com", "summary": "Work Test", "summaryOverride": "Work", "backgroundColor": "red", "accessRole": "writer" }),
            json!({ "id": "busy@example.com", "summary": "Busy", "accessRole": "freeBusyReader" }),
            json!({ "id": "hidden@example.com", "summary": "Hidden", "hidden": true, "accessRole": "reader" }),
            json!({ "id": "old@example.com", "deleted": true }),
            json!({ "id": "nameless@example.com", "accessRole": "reader" }),
            json!({ "summary": "no id" }),
        ];
        let mut known = Vec::new();
        merge_list(&mut known, items.iter().filter_map(list_change).collect());
        let names: Vec<(&str, &str, Option<&str>, bool)> = known.iter().map(|each| (each.id.as_str(), each.name.as_str(), each.color.as_deref(), each.primary)).collect();
        assert_eq!(
            names,
            [
                ("me@example.com", "Personal", Some("#9fe1e7"), true),
                ("work@example.com", "Work", None, false),
                ("nameless@example.com", "Untitled calendar", None, false)
            ]
        );
        // Changes: renamed in place, removed, added last.
        merge_list(
            &mut known,
            [json!({ "id": "work@example.com", "summary": "Office" }), json!({ "id": "me@example.com", "hidden": true }), json!({ "id": "new@example.com", "summary": "New" })]
                .iter()
                .filter_map(list_change)
                .collect(),
        );
        let ids: Vec<&str> = known.iter().map(|each| each.name.as_str()).collect();
        assert_eq!(ids, ["Office", "Untitled calendar", "New"]);
        let infos = infos(&known, &["new@example.com".to_string()], true);
        assert_eq!(serde_json::to_value(&infos[2]).unwrap(), json!({ "id": "new@example.com", "name": "New", "color": null, "primary": false, "chosen": true, "writable": false }));
        assert!(!infos[0].chosen);
    }

    #[test]
    fn an_event_on_two_chosen_calendars_shows_once_and_the_primary_s_copy_wins() {
        let calendars = vec![
            KnownCalendar { id: "work".into(), name: "Work".into(), color: Some("#f83a22".into()), primary: false, access_role: Some("writer".into()), data_owner: None },
            KnownCalendar { id: "me".into(), name: "Personal".into(), color: Some("#9fe1e7".into()), primary: true, access_role: Some("owner".into()), data_owner: None },
        ];
        let chosen = vec!["work".to_string(), "me".to_string(), "holidays".to_string()];
        let order = precedence(&chosen, &calendars);
        assert_eq!(order, ["me", "work", "holidays"]);

        let shared = |id: &str| {
            let mut event = put(timed(id, "2026-11-13T14:30:00Z", "2026-11-13T15:30:00Z"));
            event.ical_uid = Some("quarterly@example.com".into());
            event
        };
        let mut other_time = shared("w2");
        other_time.start.date_time = Some("2026-11-14T14:30:00Z".into());
        other_time.end.date_time = Some("2026-11-14T15:30:00Z".into());
        // The same moment written with another offset is the same start.
        let mut same_moment = shared("m1");
        same_moment.start.date_time = Some("2026-11-13T16:30:00+02:00".into());
        let work = vec![shared("w1"), other_time];
        let mine = vec![same_moment, put(json!({ "id": "day", "summary": "Birthday", "start": { "date": "2026-11-12" }, "end": { "date": "2026-11-13" } }))];
        let far = vec![put(timed("far", "2026-11-12T08:00:00Z", "2026-11-12T09:00:00Z"))];
        let mut late = far[0].clone();
        late.start.date_time = Some("2026-12-30T08:00:00Z".into());
        let holidays = vec![far[0].clone(), late];
        let shown: Vec<Shown<'_>> = order
            .iter()
            .map(|&id| Shown {
                id,
                calendar: calendars.iter().find(|calendar| calendar.id == id),
                events: match id {
                    "me" => &mine,
                    "work" => &work,
                    _ => &holidays,
                },
                writable: id == "me",
            })
            .collect();
        let events = assemble(&shown, window());
        let keys: Vec<&str> = events.iter().map(|event| event.key.as_str()).collect();
        // Sorted by start; the late one is outside the window; w1 is m1's copy.
        assert_eq!(keys, ["me|day", "holidays|far", "me|m1", "work|w2"]);
        assert_eq!(events[2].calendar_name, "Personal");
        assert_eq!(events[1].calendar_name, "Google Calendar");
        assert_eq!(events[1].color, None);
        assert_eq!(
            serde_json::to_value(&events[0]).unwrap(),
            json!({
                "key": "me|day", "provider": "google", "editable": false, "calendarId": "me", "calendarName": "Personal", "color": "#9fe1e7", "title": "Birthday",
                "start": { "date": "2026-11-12", "dateTime": null, "timeZone": null }, "end": { "date": "2026-11-13", "dateTime": null, "timeZone": null },
                "allDay": true, "location": null, "description": null, "recurring": false, "tentative": false, "hasLink": false
            })
        );
        assert!(events[2].has_link);
    }

    fn calendar_auth(script: &Arc<Script>) -> Arc<GoogleAuth> {
        testing::auth(&testing::store(Some(("refresh-1", &testing::every_scope()))), script)
    }

    const EVENTS: &str = "/calendar/v3/calendars/me%40example.com/events";

    #[test]
    fn a_full_read_asks_for_the_window_page_by_page_and_keeps_the_last_sync_token() {
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::access("access-1")]).on(
            Method::Get,
            EVENTS,
            vec![
                script::ok(json!({ "items": [timed("a", "2026-11-12T15:00:00Z", "2026-11-12T16:00:00Z")], "nextPageToken": "page 2" })),
                script::ok(json!({ "items": [timed("b", "2026-11-13T15:00:00Z", "2026-11-13T16:00:00Z"), { "id": "c", "status": "cancelled" }], "nextSyncToken": "sync-1" })),
            ],
        ));
        let auth = calendar_auth(&script);
        let secret = auth.sign_in_secret().unwrap();
        let read = run(read_events(&auth, &secret, "me@example.com", None, window())).unwrap();
        let EventsRead::Full { events, sync_token } = read else { panic!("{read:?}") };
        assert_eq!(events.iter().map(|event| event.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(sync_token.as_deref(), Some("sync-1"));
        let paths: Vec<String> = script.sent().iter().filter(|sent| sent.path.starts_with(EVENTS)).map(|sent| sent.path.clone()).collect();
        assert_eq!(
            paths,
            [
                format!("{EVENTS}?singleEvents=true&timeMin=2026-11-10T22%3A00%3A00Z&timeMax=2026-11-22T10%3A00%3A00Z&maxResults=250"),
                format!("{EVENTS}?singleEvents=true&timeMin=2026-11-10T22%3A00%3A00Z&timeMax=2026-11-22T10%3A00%3A00Z&maxResults=250&pageToken=page%202"),
            ]
        );
        assert!(script.sent().iter().filter(|sent| sent.path.starts_with(EVENTS)).all(|sent| sent.bearer.as_deref() == Some("access-1")));
    }

    #[test]
    fn a_read_of_changes_falls_back_to_a_full_read_on_410_400_and_too_many_pages() {
        for first in [script::error(410, "fullSyncRequired", "Sync token is no longer valid"), script::error(400, "invalid", "Invalid sync token")] {
            let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::access("a")]).on(
                Method::Get,
                EVENTS,
                vec![first, script::ok(json!({ "items": [timed("a", "2026-11-12T15:00:00Z", "2026-11-12T16:00:00Z")], "nextSyncToken": "fresh" }))],
            ));
            let auth = calendar_auth(&script);
            let read = run(read_events(&auth, &auth.sign_in_secret().unwrap(), "me@example.com", Some("old"), window())).unwrap();
            assert!(matches!(&read, EventsRead::Full { events, sync_token: Some(token) } if events.len() == 1 && token == "fresh"), "{read:?}");
            let sent = script.paths();
            assert!(sent[1].contains("syncToken=old") && !sent[1].contains("timeMin"), "{sent:?}");
            assert!(sent[2].contains("timeMin=") && !sent[2].contains("syncToken"), "{sent:?}");
        }

        // Five pages of changes: more than a read of changes takes.
        let page = |n: usize| script::ok(json!({ "items": [], "nextPageToken": format!("p{n}") }));
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::access("a")]).on(
            Method::Get,
            EVENTS,
            vec![page(1), page(2), page(3), page(4), script::ok(json!({ "items": [], "nextSyncToken": "fresh" }))],
        ));
        let auth = calendar_auth(&script);
        let read = run(read_events(&auth, &auth.sign_in_secret().unwrap(), "me@example.com", Some("old"), window())).unwrap();
        assert!(matches!(read, EventsRead::Full { .. }));
        assert_eq!(script.sent().iter().filter(|sent| sent.path.contains("syncToken=old")).count(), 4);
    }

    #[test]
    fn changes_are_cut_to_the_window_and_a_missing_calendar_is_gone() {
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::access("a")]).on(
            Method::Get,
            EVENTS,
            vec![script::ok(json!({
                "items": [timed("in", "2026-11-12T15:00:00Z", "2026-11-12T16:00:00Z"), timed("out", "2027-02-01T15:00:00Z", "2027-02-01T16:00:00Z"), { "id": "gone", "status": "cancelled" }],
                "nextSyncToken": "next"
            }))],
        ));
        let auth = calendar_auth(&script);
        let read = run(read_events(&auth, &auth.sign_in_secret().unwrap(), "me@example.com", Some("old"), window())).unwrap();
        let EventsRead::Changes { changes, sync_token } = read else { panic!("{read:?}") };
        assert_eq!(sync_token.as_deref(), Some("next"));
        assert!(matches!(&changes[0], EventChange::Put(event) if event.id == "in"));
        assert_eq!(changes[1..], [EventChange::Remove("out".into()), EventChange::Remove("gone".into())]);
        assert_eq!(script.paths()[1], format!("Get {EVENTS}?singleEvents=true&syncToken=old&maxResults=250"));

        for (status, reason) in [(404, "notFound"), (403, "forbidden")] {
            let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::access("a")]).on(Method::Get, EVENTS, vec![script::error(status, reason, "Not Found")]));
            let auth = calendar_auth(&script);
            let secret = auth.sign_in_secret().unwrap();
            assert_eq!(run(read_events(&auth, &secret, "me@example.com", Some("old"), window())).unwrap(), EventsRead::Gone);
            assert_eq!(run(read_events(&auth, &secret, "me@example.com", None, window())).unwrap(), EventsRead::Gone);
        }
        // A permission the sign-in lacks is not a missing calendar.
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::access("a")]).on(Method::Get, EVENTS, vec![script::error(403, "insufficientPermissions", "Insufficient Permission")]));
        let auth = calendar_auth(&script);
        let error = run(read_events(&auth, &auth.sign_in_secret().unwrap(), "me@example.com", None, window())).unwrap_err();
        assert!(matches!(error, ApiError::Setup(message) if message.starts_with("Google Calendar was not allowed")));
    }

    #[test]
    fn the_list_is_read_by_its_sync_token_and_from_scratch_when_google_refuses_it() {
        const LIST: &str = "/calendar/v3/users/me/calendarList";
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::access("a")]).on(
            Method::Get,
            LIST,
            vec![
                script::ok(json!({ "items": [{ "id": "me@example.com", "summary": "Personal", "primary": true }], "nextSyncToken": "list-1" })),
                script::ok(json!({ "items": [{ "id": "me@example.com", "summary": "Mine", "primary": true }], "nextSyncToken": "list-2" })),
                script::error(410, "fullSyncRequired", "Sync token is no longer valid"),
                script::ok(json!({ "items": [{ "id": "other@example.com", "summary": "Other" }], "nextSyncToken": "list-3" })),
            ],
        ));
        let auth = calendar_auth(&script);
        let secret = auth.sign_in_secret().unwrap();
        let mut known = Vec::new();
        let full = run(read_list(&auth, &secret, None)).unwrap();
        assert_eq!(full.sync_token.as_deref(), Some("list-1"));
        full.apply(&mut known);
        let changes = run(read_list(&auth, &secret, Some("list-1"))).unwrap();
        assert!(matches!(changes.read, ListRead::Changes(_)));
        changes.apply(&mut known);
        assert_eq!(known[0].name, "Mine");
        let again = run(read_list(&auth, &secret, Some("list-2"))).unwrap();
        assert_eq!(again.sync_token.as_deref(), Some("list-3"));
        again.apply(&mut known);
        assert_eq!(known.iter().map(|each| each.id.as_str()).collect::<Vec<_>>(), ["other@example.com"]);
        let paths: Vec<String> = script.sent().iter().filter(|sent| sent.path.starts_with(LIST)).map(|sent| sent.path.clone()).collect();
        assert_eq!(
            paths,
            [
                format!("{LIST}?minAccessRole=reader&maxResults=250"),
                format!("{LIST}?syncToken=list-1&maxResults=250"),
                format!("{LIST}?syncToken=list-2&maxResults=250"),
                format!("{LIST}?minAccessRole=reader&maxResults=250"),
            ]
        );
    }

    // ------------------------------------------------------------ writing

    fn calendar(id: &str, primary: bool, access_role: Option<&str>, data_owner: Option<&str>) -> KnownCalendar {
        KnownCalendar { id: id.into(), name: id.into(), color: None, primary, access_role: access_role.map(str::to_string), data_owner: data_owner.map(str::to_string) }
    }

    #[test]
    fn a_calendar_is_owned_when_it_is_the_primary_one_or_its_data_is_the_user_s() {
        let primary = Some("Me@Example.com");
        assert!(owned(&calendar("me@example.com", true, Some("owner"), None), primary));
        // The owner, and the data the primary calendar's: in any case.
        assert!(owned(&calendar("work@group.calendar.google.com", false, Some("owner"), Some("me@example.com")), primary));
        assert!(owned(&calendar("work@group.calendar.google.com", false, Some("owner"), Some("ME@EXAMPLE.COM")), primary));
        // Owner access to someone else's calendar is not owning it.
        assert!(!owned(&calendar("team@group.calendar.google.com", false, Some("owner"), Some("colleague@example.com")), primary));
        // Writing, reading, or no role: not owned, whoever's the data.
        for role in [Some("writer"), Some("writerWithoutPrivateAccess"), Some("reader"), Some("freeBusyReader"), None] {
            assert!(!owned(&calendar("x@group.calendar.google.com", false, role, Some("me@example.com")), primary), "{role:?}");
        }
        // A secondary calendar without a dataOwner, or no primary calendar known.
        assert!(!owned(&calendar("old@group.calendar.google.com", false, Some("owner"), None), primary));
        assert!(!owned(&calendar("work@group.calendar.google.com", false, Some("owner"), Some("me@example.com")), None));

        // From the calendar list as Google gives it.
        let items = [
            json!({ "id": "me@example.com", "summary": "Personal", "primary": true, "accessRole": "owner" }),
            json!({ "id": "work@group.calendar.google.com", "summary": "Work", "accessRole": "owner", "dataOwner": "me@example.com" }),
            json!({ "id": "team@group.calendar.google.com", "summary": "Team", "accessRole": "owner", "dataOwner": "colleague@example.com" }),
            json!({ "id": "shared@group.calendar.google.com", "summary": "Shared", "accessRole": "writer", "dataOwner": "me@example.com" }),
            json!({ "id": "holidays@group.v.calendar.google.com", "summary": "Holidays", "accessRole": "reader" }),
            json!({ "id": "nameless@group.calendar.google.com", "accessRole": "owner" }),
        ];
        let mut known = Vec::new();
        merge_list(&mut known, items.iter().filter_map(list_change).collect());
        assert_eq!((known[1].access_role.as_deref(), known[1].data_owner.as_deref()), (Some("owner"), Some("me@example.com")));
        assert_eq!(primary_id(&known), Some("me@example.com"));
        let chosen: Vec<String> = known.iter().map(|calendar| calendar.id.clone()).collect();
        let writable: Vec<bool> = infos(&known, &chosen, true).iter().map(|info| info.writable).collect();
        assert_eq!(writable, [true, true, false, false, false, false]);
        // Without the write permission none is.
        assert!(infos(&known, &chosen, false).iter().all(|info| !info.writable));
        assert_eq!(
            serde_json::to_value(&infos(&known, &chosen, true)[1]).unwrap(),
            json!({ "id": "work@group.calendar.google.com", "name": "Work", "color": null, "primary": false, "chosen": true, "writable": true })
        );
        // The cache keeps the two facts, and an older one without them reads as not owned.
        let kept: KnownCalendar = serde_json::from_value(serde_json::to_value(&known[1]).unwrap()).unwrap();
        assert_eq!(kept, known[1]);
        assert_eq!(serde_json::to_value(&known[1]).unwrap()["dataOwner"], "me@example.com");
        let old: KnownCalendar = serde_json::from_value(json!({ "id": "w", "name": "W" })).unwrap();
        assert!(old.access_role.is_none() && old.data_owner.is_none() && !owned(&old, Some("me@example.com")));
    }

    /// An event of the user's own, as Google gives it.
    fn own(id: &str) -> Value {
        let mut event = timed(id, "2026-11-12T15:00:00Z", "2026-11-12T16:00:00Z");
        event["organizer"] = json!({ "email": "me@example.com", "self": true });
        event["creator"] = json!({ "email": "me@example.com", "self": true });
        event
    }

    #[test]
    fn only_the_user_s_own_events_without_guests_may_change() {
        assert!(may_change(&put(own("e"))));
        let with = |field: &str, value: Value| {
            let mut event = own("e");
            event[field] = value;
            may_change(&put(event))
        };
        // Organized by someone else, or no organizer given.
        assert!(!with("organizer", json!({ "email": "sam@example.com" })));
        assert!(!with("organizer", json!({ "email": "sam@example.com", "self": false })));
        assert!(!may_change(&put(timed("e", "2026-11-12T15:00:00Z", "2026-11-12T16:00:00Z"))));
        // Any guest, also of the user's own event, or guests Google left out.
        assert!(!with("attendees", json!([{ "email": "me@example.com", "self": true, "organizer": true }, { "email": "alex@example.com", "responseStatus": "needsAction" }])));
        assert!(!with("attendeesOmitted", json!(true)));
        // Only the user listed is no guest.
        assert!(with("attendees", json!([{ "email": "me@example.com", "self": true, "responseStatus": "accepted" }])));
        assert!(with("attendees", json!([])));
        assert!(with("attendeesOmitted", json!(false)));
        // Locked, a private copy, or not an ordinary event.
        assert!(!with("locked", json!(true)));
        assert!(!with("privateCopy", json!(true)));
        for kind in ["birthday", "focusTime", "outOfOffice", "fromGmail"] {
            assert!(!with("eventType", json!(kind)), "{kind}");
        }
        assert!(with("eventType", json!("default")));
        // The facts are kept for the next start.
        let event = put(own("e"));
        let stored = put(json!({ "id": "g", "start": { "date": "2026-11-12" }, "organizer": { "self": true }, "attendeesOmitted": true, "locked": true, "privateCopy": true, "eventType": "birthday" }));
        assert!(stored.organizer_self && stored.guests && stored.locked && stored.private_copy && stored.event_type.as_deref() == Some("birthday"));
        let kept: StoredEvent = serde_json::from_value(serde_json::to_value(&stored).unwrap()).unwrap();
        assert_eq!(kept, stored);
        // An event cached before the facts were kept may not change.
        let mut old = serde_json::to_value(&event).unwrap();
        for field in ["organizerSelf", "guests", "locked", "privateCopy", "eventType"] {
            old.as_object_mut().unwrap().remove(field);
        }
        assert!(!may_change(&serde_json::from_value(old).unwrap()));
    }

    #[test]
    fn events_are_editable_only_on_writable_calendars_and_say_where_they_come_from() {
        let mine = vec![put(own("own")), put(timed("other", "2026-11-12T17:00:00Z", "2026-11-12T18:00:00Z"))];
        let theirs = vec![put(own("shared-own"))];
        let me = calendar("me", true, Some("owner"), None);
        let team = calendar("team", false, Some("owner"), Some("colleague@example.com"));
        let events = assemble(
            &[Shown { id: "me", calendar: Some(&me), events: &mine, writable: true }, Shown { id: "team", calendar: Some(&team), events: &theirs, writable: false }],
            window(),
        );
        let editable: Vec<(&str, bool)> = events.iter().map(|event| (event.key.as_str(), event.editable)).collect();
        assert_eq!(editable, [("me|own", true), ("team|shared-own", false), ("me|other", false)]);
        assert!(events.iter().all(|event| event.provider == CalendarProvider::Google));
        let shown = serde_json::to_value(&events[0]).unwrap();
        assert_eq!((&shown["provider"], &shown["editable"]), (&json!("google"), &json!(true)));
        assert_eq!(shown.as_object().unwrap().len(), 15, "no other new fields: {shown}");
        // Providers by name, and by key.
        assert_eq!(serde_json::to_value(CalendarProvider::Outlook).unwrap(), json!("outlook"));
        assert_eq!(serde_json::from_value::<CalendarProvider>(json!("google")).unwrap(), CalendarProvider::Google);
        assert_eq!(CalendarProvider::default(), CalendarProvider::Google);
        assert_eq!(CalendarProvider::of_key("outlook|AAMk"), CalendarProvider::Outlook);
        assert_eq!(CalendarProvider::of_key("me@example.com|e1"), CalendarProvider::Google);
        assert_eq!(CalendarProvider::of_key("Outlook|x"), CalendarProvider::Google);
    }

    #[test]
    fn writes_send_exactly_what_they_change_with_every_key_of_a_time() {
        let day = EventTime { date: Some("2026-11-16".into()), date_time: None, time_zone: None };
        let next = EventTime { date: Some("2026-11-17".into()), date_time: None, time_zone: None };
        let at = EventTime { date: None, date_time: Some("2026-11-16T09:00:00+02:00".into()), time_zone: Some("Europe/Bucharest".into()) };
        let until = EventTime { date: None, date_time: Some("2026-11-16T10:00:00+02:00".into()), time_zone: None };
        assert_eq!(time_body(&day), json!({ "date": "2026-11-16", "dateTime": null, "timeZone": null }));
        assert_eq!(time_body(&at), json!({ "date": null, "dateTime": "2026-11-16T09:00:00+02:00", "timeZone": "Europe/Bucharest" }));
        assert_eq!(
            insert_body("Dentist", &at, &until),
            json!({
                "summary": "Dentist",
                "start": { "date": null, "dateTime": "2026-11-16T09:00:00+02:00", "timeZone": "Europe/Bucharest" },
                "end": { "date": null, "dateTime": "2026-11-16T10:00:00+02:00", "timeZone": null }
            })
        );
        assert_eq!(edit_body(Some("Renamed"), None), json!({ "summary": "Renamed" }));
        assert_eq!(
            edit_body(None, Some((&day, &next))),
            json!({ "start": { "date": "2026-11-16", "dateTime": null, "timeZone": null }, "end": { "date": "2026-11-17", "dateTime": null, "timeZone": null } })
        );
        assert_eq!(edit_body(Some("Both"), Some((&at, &until))).as_object().unwrap().len(), 3);
        assert_eq!(cancel_body(), json!({ "status": "cancelled" }));
        assert_eq!(event_path("me@example.com", None), "calendars/me%40example.com/events?sendUpdates=none");
        assert_eq!(event_path("en#holiday@group.v.calendar.google.com", Some("a/b?c")), "calendars/en%23holiday%40group.v.calendar.google.com/events/a%2Fb%3Fc?sendUpdates=none");
        // The answer to a write, read as an event; one without a usable id is none.
        assert_eq!(stored_event(&own("abc")).unwrap().id, "abc");
        assert!(stored_event(&json!({ "summary": "no id", "start": { "date": "2026-11-12" } })).is_none());
        assert!(stored_event(&json!({ "id": "x", "start": { "dateTime": "soon" } })).is_none());
    }

    #[test]
    fn a_delete_already_done_is_done_and_the_requests_go_where_they_should() {
        const ONE: &str = "/calendar/v3/calendars/me%40example.com/events/e1";
        let script = Arc::new(
            Script::new()
                .on(Method::Post, "/token", vec![script::access("a")])
                .on(Method::Delete, ONE, vec![script::empty(204), script::error(410, "deleted", "Resource has been deleted"), script::error(404, "notFound", "Not Found")])
                .on(Method::Post, EVENTS, vec![script::ok(own("new"))])
                .on(Method::Patch, ONE, vec![script::ok(own("e1"))]),
        );
        let auth = testing::auth(&testing::store(Some(("refresh-1", &testing::write_scope()))), &script);
        let secret = auth.sign_in_secret().unwrap();
        run(delete_event(&auth, &secret, "me@example.com", "e1", Some("\"7\""))).unwrap();
        // Already deleted, or not there at all: done.
        run(delete_event(&auth, &secret, "me@example.com", "e1", None)).unwrap();
        run(delete_event(&auth, &secret, "me@example.com", "e1", None)).unwrap();
        let body = insert_body("New", &EventTime { date: Some("2026-11-16".into()), ..EventTime::default() }, &EventTime { date: Some("2026-11-17".into()), ..EventTime::default() });
        assert_eq!(run(insert_event(&auth, &secret, "me@example.com", body.clone())).unwrap()["id"], "new");
        assert_eq!(run(patch_event(&auth, &secret, "me@example.com", "e1", Some("\"8\""), cancel_body())).unwrap()["id"], "e1");
        let sent = script.sent();
        let writes: Vec<(String, Option<Value>, Option<String>)> =
            sent.iter().filter(|each| each.method != Method::Get && each.path != "/token").map(|each| (format!("{:?} {}", each.method, each.path), each.json.clone(), each.if_match.clone())).collect();
        assert_eq!(
            writes,
            [
                (format!("Delete {ONE}?sendUpdates=none"), None, Some("\"7\"".to_string())),
                (format!("Delete {ONE}?sendUpdates=none"), None, None),
                (format!("Delete {ONE}?sendUpdates=none"), None, None),
                // An add has nothing to match.
                (format!("Post {EVENTS}?sendUpdates=none"), Some(body), None),
                (format!("Patch {ONE}?sendUpdates=none"), Some(json!({ "status": "cancelled" })), Some("\"8\"".to_string())),
            ]
        );
    }

    #[test]
    fn an_event_keeps_its_etag_when_it_is_one_that_can_be_sent_back() {
        let tagged = |etag: Value| {
            let mut event = own("e");
            event["etag"] = etag;
            put(event).etag
        };
        assert_eq!(tagged(json!("\"3181161784712000\"")).as_deref(), Some("\"3181161784712000\""));
        // Nothing that could not go into a header: spaces, control characters, other letters, or too long.
        for odd in [json!("\"31 81\""), json!("\"31\n81\""), json!("\"é\""), json!(""), json!(7), json!("x".repeat(1025))] {
            assert_eq!(tagged(odd.clone()), None, "{odd}");
        }
        assert_eq!(put(own("e")).etag, None);
        // The cache keeps it; an older cache without it reads as none.
        let stored = put(json!({ "id": "g", "etag": "\"1\"", "start": { "date": "2026-11-12" } }));
        let kept: StoredEvent = serde_json::from_value(serde_json::to_value(&stored).unwrap()).unwrap();
        assert_eq!(kept.etag.as_deref(), Some("\"1\""));
        let mut old = serde_json::to_value(&stored).unwrap();
        old.as_object_mut().unwrap().remove("etag");
        assert_eq!(serde_json::from_value::<StoredEvent>(old).unwrap().etag, None);
        // And the pages are never given it.
        let shown = shown("me", None, true, &stored);
        assert!(!serde_json::to_string(&shown).unwrap().contains("etag"));
    }
}
