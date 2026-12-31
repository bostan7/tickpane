//! Outlook Calendar's events beside the tasks: a read-only engine of its own,
//! like Google Calendar's (`crate::calendar`), whatever task source is in
//! use. Events are never tasks, and nothing is ever written to Outlook.
//!
//! It reads the calendars chosen in Settings as a window around now (36
//! hours back, 10 days ahead), on Google's timers: all of it every hour, when
//! the PC's date changes, when calendars are chosen and after a sign-in; in
//! between, every five minutes and on Refresh (at most every 30 seconds),
//! only what changed. Graph v1.0 tracks the changes of the default calendar
//! only (`me/calendarView/delta`), so the default calendar is read in delta
//! rounds and the other chosen calendars in full at every read
//! (`me/calendars/{id}/calendarView`). Times are asked for in UTC and bodies
//! as text (`Prefer` headers). What was read is kept in `calendar-outlook.json`
//! in the cache folder, shown at start for offline use, and removed at
//! sign-out. With Outlook Calendar not allowed, nobody signed in, or no
//! calendar chosen, it is "off": nothing shown and nothing asked of Microsoft.
//!
//! Calendar ids, event ids, titles and the account are never logged: counts,
//! kinds and milliseconds only. Delta links are state, not secrets, but they
//! are never logged either.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::Notify;

use super::http::{self, not_allowed_sentence, segment, Api, Method, MicrosoftFailure};
use super::todo::page_of;
use super::{sentence, Account, MicrosoftAuth, MICROSOFT_SIGNED_OUT};
use crate::calendar::{CalendarData, CalendarState};
use crate::diagnostics;
use crate::google::calendar::{self as google_calendar, CalendarEvent, CalendarInfo, CalendarProvider, EventTime};
use crate::google::http::query_value;
use crate::links;
use crate::markdown::clock;
use crate::source::model::{civil_from_days, days_from_civil, format_instant, parse_instant, ApiError};

/// The cache, in the cache folder (the mock folder in a test run).
pub const CACHE_FILE: &str = "calendar-outlook.json";
const CACHE_VERSION: u32 = 1;
/// Tells the pages what to show (`CalendarData`).
pub const EVENTS_EVENT: &str = "outlook-calendar-events";
/// What every Outlook event's key starts with; Google's keys never do.
pub const KEY_PREFIX: &str = "outlook|";
pub const GONE: &str = "A calendar chosen in Settings is no longer available.";
pub const SIGN_IN_FIRST: &str = "Sign in with Microsoft first (Settings → Microsoft).";
pub const NO_LINK: &str = "This event has no Outlook link.";
pub const NOT_THERE: &str = "That event is no longer in Outlook.";
/// Graph refused a fresh access token while the sign-in stands: tried again with the back-off.
pub const ACCESS_REFUSED: &str = "Outlook Calendar refused access just now; trying again shortly.";

/// The window: from this long before now…
const BEFORE_MS: i64 = 36 * 60 * 60 * 1000;
/// …to this long after.
const AFTER_MS: i64 = 10 * 24 * 60 * 60 * 1000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// An all-day event is a date in its calendar's time zone; this much either
/// side of midnight UTC covers every zone.
const ZONE_SLACK_MS: i64 = 14 * 60 * 60 * 1000;
/// Descriptions are cut to this many characters.
const MAX_DESCRIPTION: usize = 4000;
const NO_TITLE: &str = "(No title)";
const UNNAMED: &str = "Untitled calendar";
/// The name shown for an event's calendar when the calendar list does not have it.
const UNKNOWN_CALENDAR: &str = "Outlook Calendar";
/// The calendar list: at most this many pages of 100.
const MAX_LIST_PAGES: usize = 10;
/// A new delta round of the default calendar: at most this many pages of 100.
const MAX_ROUND_PAGES: usize = 20;
/// The default calendar's changes: more pages than this, and a new round is cheaper.
const MAX_CHANGE_PAGES: usize = 4;
/// Another calendar's events: at most this many pages of 100.
const MAX_VIEW_PAGES: usize = 10;
/// The longest id taken from Graph.
const MAX_ID: usize = 1024;
/// The calendar list, with only what the widget uses.
const LIST_QUERY: &str = "me/calendars?$top=100&$select=id,name,color,hexColor,isDefaultCalendar";
/// What an event read through calendarView brings (the delta takes no `$select`).
const EVENT_SELECT: &str = "subject,start,end,isAllDay,isCancelled,responseStatus,showAs,type,seriesMasterId,iCalUId,location,body,webLink";
/// On every read of events: pages of 100, times in UTC, bodies as text.
const EVENT_PREFER: [&str; 3] = ["odata.maxpagesize=100", "outlook.timezone=\"UTC\"", "outlook.body-content-type=\"text\""];
/// A colour for each of Outlook's named calendar colours, for a calendar
/// whose own `hexColor` was never set: Tickpane's pick, near Outlook's.
/// `auto` and `maxColor` have none.
const NAMED_COLOURS: [(&str, &str); 9] = [
    ("lightBlue", "#5b9bd5"),
    ("lightGreen", "#70ad47"),
    ("lightOrange", "#ed7d31"),
    ("lightGray", "#a5a5a5"),
    ("lightYellow", "#ffc000"),
    ("lightTeal", "#00b7c3"),
    ("lightPink", "#e86c9a"),
    ("lightBrown", "#a67c52"),
    ("lightRed", "#e74856"),
];

/// A time that came in another zone than UTC was said in the log, once.
static ZONE_NOTED: AtomicBool = AtomicBool::new(false);

// ------------------------------------------------------------------ the calendars

/// One of the user's calendars, as the calendar list gives it and the cache keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnownCalendar {
    id: String,
    name: String,
    /// `#rrggbb`, or none.
    #[serde(default)]
    color: Option<String>,
    /// The default calendar, whose changes Graph tracks.
    #[serde(default)]
    primary: bool,
}

fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str).filter(|text| !text.is_empty())
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

/// An id Graph gave, as far as it can be one: nothing that could split a key.
fn plausible_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len()) && !id.chars().any(|character| character.is_whitespace() || character.is_control() || character == '|')
}

/// `rrggbb` or `#rrggbb`, as `#rrggbb` in small letters.
fn hex_colour(text: &str) -> Option<String> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    (digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| format!("#{}", digits.to_ascii_lowercase()))
}

/// The colour for one of Outlook's named calendar colours, in any case.
fn named_colour(name: &str) -> Option<String> {
    NAMED_COLOURS.iter().find(|(known, _)| known.eq_ignore_ascii_case(name.trim())).map(|(_, hex)| hex.to_string())
}

/// An item of the calendar list: its `hexColor` when set, else the colour
/// for its named `color`, else none; the default calendar is the primary one.
fn calendar_of(value: &Value) -> Option<KnownCalendar> {
    let id = text(value, "id").filter(|id| plausible_id(id))?.to_string();
    let name = text(value, "name").map(str::trim).filter(|name| !name.is_empty()).unwrap_or(UNNAMED).to_string();
    let color = text(value, "hexColor").and_then(hex_colour).or_else(|| text(value, "color").and_then(named_colour));
    Some(KnownCalendar { id, name, color, primary: flag(value, "isDefaultCalendar") })
}

/// The calendars for Settings, with which are chosen.
fn infos(calendars: &[KnownCalendar], chosen: &[String]) -> Vec<CalendarInfo> {
    calendars
        .iter()
        .map(|calendar| CalendarInfo {
            id: calendar.id.clone(),
            name: calendar.name.clone(),
            color: calendar.color.clone(),
            primary: calendar.primary,
            chosen: chosen.contains(&calendar.id),
            // Outlook's calendars are only read: Tickpane adds no events to them.
            writable: false,
        })
        .collect()
}

/// The default calendar's id, when the list has one.
fn default_calendar(calendars: &[KnownCalendar]) -> Option<&str> {
    calendars.iter().find(|calendar| calendar.primary).map(|calendar| calendar.id.as_str())
}

/// The chosen calendars in the order their copies of a shared event win: the
/// default calendar first, then the rest as they were chosen.
fn precedence<'a>(chosen: &'a [String], calendars: &[KnownCalendar]) -> Vec<&'a str> {
    let default = default_calendar(calendars);
    let mut order: Vec<&str> = chosen.iter().map(String::as_str).filter(|id| Some(*id) == default).collect();
    order.extend(chosen.iter().map(String::as_str).filter(|id| Some(*id) != default));
    order
}

// ------------------------------------------------------------------ the events

/// An event as the cache keeps it: what the pages are shown, and what is
/// needed to place it, show it once and open it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredEvent {
    id: String,
    /// The same event on two calendars has the same one (each occurrence its own).
    #[serde(default)]
    ical_uid: Option<String>,
    title: String,
    start: EventTime,
    end: EventTime,
    #[serde(default)]
    all_day: bool,
    #[serde(default)]
    location: Option<String>,
    #[serde(default)]
    description: Option<String>,
    /// The repeating event this is one occurrence of.
    #[serde(default)]
    series: Option<String>,
    #[serde(default)]
    recurring: bool,
    #[serde(default)]
    tentative: bool,
    /// The event's page in Outlook on the web; checked again by `links::is_outlook_link` when shown or opened.
    #[serde(default)]
    link: Option<String>,
}

/// What one event Graph answered with does to the events known.
#[derive(Clone, Debug, PartialEq, Eq)]
enum EventChange {
    Put(StoredEvent),
    /// Removed, cancelled, declined, outside the window, or unreadable. For a
    /// repeating event's own id, every occurrence goes.
    Remove(String),
}

/// From now − 36 hours to now + 10 days, in Unix milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Window {
    from_ms: i64,
    to_ms: i64,
}

impl Window {
    fn around(now_ms: u64) -> Window {
        let now = i64::try_from(now_ms).unwrap_or(i64::MAX / 2);
        Window { from_ms: now - BEFORE_MS, to_ms: now + AFTER_MS }
    }

    /// `startDateTime` and `endDateTime` as Graph takes them: UTC, with a Z.
    fn bounds(&self) -> (String, String) {
        (format_instant(self.from_ms.max(0) as u64), format_instant(self.to_ms.max(0) as u64))
    }

    /// Whether the event touches the window. An all-day event is taken
    /// generously, since its dates are in a zone not known here; the page
    /// places it on its days.
    fn holds(&self, event: &StoredEvent) -> bool {
        span(event).is_some_and(|(start, end)| end > self.from_ms && start < self.to_ms)
    }
}

/// `YYYY-MM-DD` as Unix milliseconds of its midnight UTC.
fn day_ms(date: &str) -> Option<i64> {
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

/// The day after `date`.
fn next_day(date: &str) -> Option<String> {
    let (year, month, day) = civil_from_days(day_ms(date)? / DAY_MS + 1);
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn instant_ms(time: &EventTime) -> Option<i64> {
    time.date_time.as_deref().and_then(parse_instant).and_then(|ms| i64::try_from(ms).ok())
}

/// A start or end in Unix milliseconds: a date at its midnight UTC, else the instant.
fn edge_ms(time: &EventTime) -> Option<i64> {
    time.date.as_deref().and_then(day_ms).or_else(|| instant_ms(time))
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
    edge_ms(&event.start).unwrap_or(i64::MAX)
}

/// The same start, however it is written: the date, or the instant.
fn start_key(event: &StoredEvent) -> String {
    match (&event.start.date, instant_ms(&event.start)) {
        (Some(date), _) => format!("d{date}"),
        (None, Some(at)) => format!("t{at}"),
        (None, None) => String::new(),
    }
}

fn is_utc(zone: &str) -> bool {
    let zone = zone.trim();
    ["UTC", "Etc/UTC", "Coordinated Universal Time"].iter().any(|utc| utc.eq_ignore_ascii_case(zone))
}

/// Graph's `dateTime` as an instant. Asked for in UTC, it comes without an
/// offset (`2026-11-15T13:00:00.0000000`): read as UTC. One with an offset or
/// a Z is read as written.
fn utc_ms(date_time: &str) -> Option<u64> {
    let date_time = date_time.trim();
    parse_instant(date_time).or_else(|| date_time.get(..19).and_then(|head| parse_instant(&format!("{head}Z"))))
}

/// A start or end as Graph gives it (`{"dateTime":…,"timeZone":"UTC"}`), as
/// the pages take it: an all-day event's date (the first ten characters), or
/// the instant in UTC as `YYYY-MM-DDTHH:MM:SSZ`. No zone: the times are UTC.
fn time_of(value: &Value, all_day: bool) -> Option<EventTime> {
    let date_time = text(value, "dateTime")?;
    if all_day {
        let date = date_time.get(..10).filter(|date| day_ms(date).is_some())?;
        return Some(EventTime { date: Some(date.to_string()), date_time: None, time_zone: None });
    }
    if text(value, "timeZone").is_some_and(|zone| !is_utc(zone)) && !ZONE_NOTED.swap(true, Ordering::Relaxed) {
        // Graph was asked for UTC; whatever came is read as UTC.
        diagnostics::warn("outlook", "an event's time came in another zone than UTC; it is read as UTC");
    }
    let at = utc_ms(date_time)?;
    Some(EventTime { date: None, date_time: Some(format_instant(at)), time_zone: None })
}

/// A text body, tidied: line ends made `\n`, tabs made spaces, control
/// characters dropped, spaces at the ends of lines gone, at most one empty
/// line in a row and none at either end; cut to `MAX_DESCRIPTION`
/// characters. `None` when nothing is left.
fn plain(text: &str) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let line: String = line.chars().map(|character| if character == '\t' { ' ' } else { character }).filter(|character| !character.is_control()).collect();
        let line = line.trim_end().to_string();
        if line.trim().is_empty() && lines.last().is_none_or(|last| last.trim().is_empty()) {
            continue;
        }
        lines.push(if line.trim().is_empty() { String::new() } else { line });
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let joined = lines.join("\n");
    if joined.trim().is_empty() {
        return None;
    }
    if joined.chars().count() <= MAX_DESCRIPTION {
        return Some(joined);
    }
    let mut cut: String = joined.chars().take(MAX_DESCRIPTION - 1).collect();
    cut.push('…');
    Some(cut)
}

/// The event's body as plain text: asked for as text, but HTML is made plain
/// as Google's descriptions are, links as `[text](https://…)`.
fn description_of(body: &Value) -> Option<String> {
    let content = text(body, "content")?;
    if text(body, "contentType").is_some_and(|kind| kind.eq_ignore_ascii_case("html")) {
        google_calendar::plain_text(content)
    } else {
        plain(content)
    }
}

/// The page of an event in Outlook on the web, from its id: outlook.live.com
/// for a personal account, outlook.office365.com for a work or school one;
/// for an account not known, the host of Graph's `webLink` when it is one of
/// those, else none.
fn link_of(event_id: &str, account: Option<Account>, web_link: Option<&str>) -> Option<String> {
    let host = match account {
        Some(Account::Personal) => links::OUTLOOK_PERSONAL,
        Some(Account::Work) => links::OUTLOOK_WORK,
        None => links::outlook_host(web_link?)?,
    };
    Some(format!("https://{host}/calendar/item/{}", segment(event_id)))
}

/// The user's own answer to the event.
fn own_response(value: &Value) -> Option<&str> {
    value.get("responseStatus").and_then(|status| text(status, "response"))
}

/// Events the widget never shows: cancelled, and declined by the user.
fn left_out(value: &Value) -> bool {
    flag(value, "isCancelled") || own_response(value) == Some("declined")
}

/// An event Graph answered with, as it is kept; `None` when it cannot be read.
fn stored_of(value: &Value, id: &str, account: Option<Account>) -> Option<StoredEvent> {
    let all_day = flag(value, "isAllDay");
    let start = time_of(value.get("start")?, all_day)?;
    let later = |end: &EventTime| edge_ms(end).zip(edge_ms(&start)).is_some_and(|(end, start)| end > start);
    let end = value.get("end").and_then(|end| time_of(end, all_day)).filter(later);
    let end = match end {
        Some(end) => end,
        // An all-day event ends the day after; a timed one without a usable end is taken as its start.
        None if all_day => EventTime { date: start.date.as_deref().and_then(next_day), date_time: None, time_zone: None },
        None => start.clone(),
    };
    let title = text(value, "subject").map(str::trim).filter(|title| !title.is_empty()).unwrap_or(NO_TITLE).to_string();
    let location = value.get("location").and_then(|location| text(location, "displayName")).map(str::trim).filter(|location| !location.is_empty()).map(str::to_string);
    let kind = text(value, "type");
    let series = text(value, "seriesMasterId").filter(|series| plausible_id(series)).map(str::to_string);
    Some(StoredEvent {
        id: id.to_string(),
        ical_uid: text(value, "iCalUId").map(str::to_string),
        title,
        start,
        end,
        all_day,
        location,
        description: value.get("body").and_then(description_of),
        recurring: matches!(kind, Some("occurrence" | "exception")) || series.is_some(),
        series,
        tentative: own_response(value) == Some("tentativelyAccepted") || text(value, "showAs") == Some("tentative"),
        link: link_of(id, account, text(value, "webLink")),
    })
}

/// What an event Graph answered with does to the events known; `None` for
/// an item without a usable id, and for a repeating event's own entry, which
/// is not an occurrence.
fn event_change(value: &Value, window: Window, account: Option<Account>) -> Option<EventChange> {
    let id = text(value, "id").filter(|id| plausible_id(id))?.to_string();
    if value.get("@removed").is_some() {
        return Some(EventChange::Remove(id));
    }
    if text(value, "type") == Some("seriesMaster") {
        return None;
    }
    if left_out(value) {
        return Some(EventChange::Remove(id));
    }
    match stored_of(value, &id, account) {
        Some(event) if window.holds(&event) => Some(EventChange::Put(event)),
        _ => Some(EventChange::Remove(id)),
    }
}

/// Folds changes into a calendar's events. Returns whether anything changed.
fn merge_events(events: &mut Vec<StoredEvent>, changes: Vec<EventChange>) -> bool {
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

/// The key the pages and `open_event` know an event by.
fn event_key(calendar_id: &str, event_id: &str) -> String {
    format!("{KEY_PREFIX}{calendar_id}|{event_id}")
}

/// An event as the pages show it. Every `CalendarEvent` of Outlook is made
/// here and nowhere else: provider Outlook, never editable (Tickpane only
/// reads Outlook; the calendar engine's writes refuse its `outlook|` keys).
fn shown(calendar_id: &str, calendar: Option<&KnownCalendar>, event: &StoredEvent) -> CalendarEvent {
    CalendarEvent {
        key: event_key(calendar_id, &event.id),
        provider: CalendarProvider::Outlook,
        // Outlook's events are read-only: Tickpane never changes them.
        editable: false,
        calendar_id: calendar_id.to_string(),
        calendar_name: calendar.map_or(UNKNOWN_CALENDAR, |calendar| calendar.name.as_str()).to_string(),
        color: calendar.and_then(|calendar| calendar.color.clone()),
        title: event.title.clone(),
        start: event.start.clone(),
        end: event.end.clone(),
        all_day: event.all_day,
        location: event.location.clone(),
        description: event.description.clone(),
        recurring: event.recurring,
        tentative: event.tentative,
        has_link: event.link.as_deref().is_some_and(links::is_outlook_link),
    }
}

/// The events the pages show: those in the window of the chosen calendars,
/// an event that is on two of them once (by `iCalUId` and start; the default
/// calendar's copy first, else the first chosen), sorted by start.
fn assemble(chosen: &[String], cache: &Cache, window: Window) -> Vec<CalendarEvent> {
    let mut seen = HashSet::new();
    let mut found: Vec<(i64, CalendarEvent)> = Vec::new();
    for id in precedence(chosen, &cache.calendars) {
        let Some(per) = cache.per_calendar.get(id) else {
            continue;
        };
        let calendar = cache.calendars.iter().find(|calendar| calendar.id == id);
        for event in &per.events {
            if !window.holds(event) {
                continue;
            }
            if let Some(uid) = &event.ical_uid {
                if !seen.insert((uid.clone(), start_key(event))) {
                    continue;
                }
            }
            found.push((sort_key(event), shown(id, calendar, event)));
        }
    }
    found.sort_by(|(a_at, a), (b_at, b)| a_at.cmp(b_at).then_with(|| a.title.cmp(&b.title)).then_with(|| a.key.cmp(&b.key)));
    found.into_iter().map(|(_, event)| event).collect()
}

// ------------------------------------------------------------------ reading Graph

/// The items of a Graph collection, page after page.
struct Paged {
    items: Vec<Value>,
    /// The last page's `@odata.deltaLink`, when Graph gave one.
    delta: Option<String>,
    /// There were more pages than were read.
    more: bool,
}

/// Where a read begins: a path after Graph's base, or a link Graph gave.
#[derive(Clone, Copy)]
enum First<'a> {
    Path(&'a str),
    Link(&'a str),
}

async fn pages(auth: &MicrosoftAuth, secret: &str, first: First<'_>, max_pages: usize, prefer: &[&str]) -> Result<Paged, MicrosoftFailure> {
    let mut items = Vec::new();
    let mut next: Option<String> = None;
    for _ in 0..max_pages {
        let answer = match (next.as_deref(), first) {
            // Only links on this run's Graph are followed (`call_url`).
            (Some(link), _) | (None, First::Link(link)) => http::call_url(auth, secret, link, prefer).await?,
            (None, First::Path(path)) => http::call(auth, secret, Method::Get, path, None, prefer).await?,
        };
        let (found, next_link, delta) = page_of(&answer.body);
        items.extend(found);
        match next_link {
            Some(link) => next = Some(link),
            None => return Ok(Paged { items, delta, more: false }),
        }
    }
    Ok(Paged { items, delta: None, more: true })
}

/// Reads the calendar list, in Graph's order.
async fn read_list(auth: &MicrosoftAuth, secret: &str) -> Result<Vec<KnownCalendar>, ApiError> {
    let paged = pages(auth, secret, First::Path(LIST_QUERY), MAX_LIST_PAGES, &[]).await.map_err(|failure| failure.into_api(Api::Calendar))?;
    if paged.more {
        eprintln!("outlook calendar: the account has more calendars than are shown");
    }
    let mut calendars: Vec<KnownCalendar> = Vec::new();
    for calendar in paged.items.iter().filter_map(calendar_of) {
        if !calendars.iter().any(|known| known.id == calendar.id) {
            calendars.push(calendar);
        }
    }
    Ok(calendars)
}

/// One calendar's events as read.
#[derive(Clone, Debug, PartialEq, Eq)]
enum EventsRead {
    /// Every event in the window. `round`: a full read by the hourly
    /// measure (always for the default calendar's new delta round).
    Full { events: Vec<StoredEvent>, delta: Option<String>, round: bool },
    /// What changed in the default calendar since its delta link, cut to the window.
    Changes { changes: Vec<EventChange>, delta: Option<String> },
    /// The calendar is not there, or no longer readable by this account.
    Gone,
}

/// A delta link Graph no longer takes: start a new round.
fn round_again(failure: &MicrosoftFailure) -> bool {
    matches!(failure.status(), Some(410 | 400)) || failure.code().is_some_and(|code| code.eq_ignore_ascii_case("syncStateNotFound") || code.eq_ignore_ascii_case("resyncRequired"))
}

/// A calendar that is not there (404), or closed to the account (a 403 that
/// is not about the sign-in's permissions).
fn is_gone(failure: &MicrosoftFailure) -> bool {
    matches!(failure.clone().into_api(Api::Calendar), ApiError::Rejected { status: 404 | 403, .. })
}

fn full_events(items: &[Value], window: Window, account: Option<Account>) -> Vec<StoredEvent> {
    let mut events = Vec::new();
    let puts = items.iter().filter_map(|item| event_change(item, window, account)).filter(|change| matches!(change, EventChange::Put(_))).collect();
    merge_events(&mut events, puts);
    events
}

/// Reads the default calendar: what changed since `delta`, or, without one,
/// when Graph no longer takes it, or when the changes run past four pages,
/// a new delta round of everything in `window`.
async fn read_default(auth: &MicrosoftAuth, secret: &str, delta: Option<&str>, window: Window, account: Option<Account>) -> Result<EventsRead, ApiError> {
    // A link of another run's Graph (a cache from another stand-in) starts a new round.
    let usable = delta.filter(|link| auth.graph_base().is_ok_and(|base| http::is_graph_link(&base, link)));
    if let Some(link) = usable {
        match pages(auth, secret, First::Link(link), MAX_CHANGE_PAGES, &EVENT_PREFER).await {
            Ok(paged) if !paged.more => {
                let changes = paged.items.iter().filter_map(|item| event_change(item, window, account)).collect();
                return Ok(EventsRead::Changes { changes, delta: paged.delta });
            }
            // More changes than pages: a new round instead.
            Ok(_) => {}
            Err(failure) if round_again(&failure) => {}
            Err(failure) if is_gone(&failure) => return Ok(EventsRead::Gone),
            Err(failure) => return Err(failure.into_api(Api::Calendar)),
        }
    }
    let (from, to) = window.bounds();
    let path = format!("me/calendarView/delta?startDateTime={}&endDateTime={}", query_value(&from), query_value(&to));
    let paged = match pages(auth, secret, First::Path(&path), MAX_ROUND_PAGES, &EVENT_PREFER).await {
        Ok(paged) => paged,
        Err(failure) if is_gone(&failure) => return Ok(EventsRead::Gone),
        Err(failure) => return Err(failure.into_api(Api::Calendar)),
    };
    if paged.more {
        eprintln!("outlook calendar: the default calendar has more events in the window than are shown");
    }
    let events = full_events(&paged.items, window, account);
    Ok(EventsRead::Full { events, delta: paged.delta.filter(|_| !paged.more), round: true })
}

/// Reads another calendar: everything in `window`, at every read (Graph v1.0
/// tracks the changes of the default calendar only).
async fn read_other(auth: &MicrosoftAuth, secret: &str, calendar_id: &str, window: Window, account: Option<Account>, round: bool) -> Result<EventsRead, ApiError> {
    let (from, to) = window.bounds();
    let path = format!(
        "me/calendars/{}/calendarView?startDateTime={}&endDateTime={}&$top=100&$select={EVENT_SELECT}",
        segment(calendar_id),
        query_value(&from),
        query_value(&to)
    );
    let paged = match pages(auth, secret, First::Path(&path), MAX_VIEW_PAGES, &EVENT_PREFER).await {
        Ok(paged) => paged,
        Err(failure) if is_gone(&failure) => return Ok(EventsRead::Gone),
        Err(failure) => return Err(failure.into_api(Api::Calendar)),
    };
    if paged.more {
        eprintln!("outlook calendar: a calendar has more events in the window than are shown");
    }
    Ok(EventsRead::Full { events: full_events(&paged.items, window, account), delta: None, round })
}

// ------------------------------------------------------------------ the engine

/// How long the engine waits for one thing or another: Google's timings.
#[derive(Clone, Copy, Debug)]
struct Timings {
    /// What changed is read this often.
    changes_every: Duration,
    /// Everything is read again at least this often, in ms.
    full_every_ms: u64,
    /// Refresh asks for a read at most this often.
    refresh_gap: Duration,
    /// Waits after one, two, three and more failures in a row.
    backoff: [Duration; 4],
    /// With nothing to read, the loop waits this long or until it is woken.
    idle: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Timings {
            changes_every: Duration::from_secs(5 * 60),
            full_every_ms: 60 * 60 * 1000,
            refresh_gap: Duration::from_secs(30),
            backoff: [30, 60, 120, 300].map(Duration::from_secs),
            idle: Duration::from_secs(60 * 60),
        }
    }
}

/// The cache file: `{"version":1,"calendars":[…],"perCalendar":{"<id>":{"delta":<link>|null,"fullAt":<ms>,"events":[…]}},"syncedAt":<ms>}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cache {
    version: u32,
    #[serde(default)]
    calendars: Vec<KnownCalendar>,
    #[serde(default)]
    per_calendar: BTreeMap<String, PerCalendar>,
    #[serde(default)]
    synced_at: Option<u64>,
}

impl Cache {
    fn empty() -> Cache {
        Cache { version: CACHE_VERSION, ..Cache::default() }
    }

    fn is_empty(&self) -> bool {
        self.calendars.is_empty() && self.per_calendar.is_empty() && self.synced_at.is_none()
    }

    /// The same, but for when it was read.
    fn same_as(&self, other: &Cache) -> bool {
        self.calendars == other.calendars && self.per_calendar == other.per_calendar
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PerCalendar {
    /// The default calendar's delta link, for the next read of its changes.
    #[serde(default)]
    delta: Option<String>,
    /// When the calendar was last read in full, Unix ms.
    #[serde(default)]
    full_at: u64,
    #[serde(default)]
    events: Vec<StoredEvent>,
}

/// The cache as it was written; anything missing, unreadable or of another version is an empty one.
fn load_cache(path: &Path) -> Cache {
    let Ok(text) = fs::read_to_string(path) else {
        return Cache::empty();
    };
    match serde_json::from_str::<Cache>(&text) {
        Ok(cache) if cache.version == CACHE_VERSION => cache,
        Ok(_) => Cache::empty(),
        Err(_) => {
            eprintln!("outlook calendar: ignoring a calendar cache that could not be read");
            Cache::empty()
        }
    }
}

fn save_cache(path: &Path, cache: &Cache) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string(cache).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

fn forget_cache(path: &Path) -> io::Result<()> {
    let _ = fs::remove_file(path.with_extension("json.tmp"));
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// How the last read went, while there is something to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Syncing,
    Ok,
    Offline,
    Error,
    /// Microsoft refused the sign-in itself (its refresh token): nothing is
    /// read until the next sign-in. Graph refusing an access token while the
    /// sign-in stands is an `Error`, tried again.
    SignedOut,
}

struct Inner {
    /// The calendars chosen in Settings, in the order chosen.
    chosen: Vec<String>,
    cache: Cache,
    phase: Phase,
    /// Why, for offline and error.
    message: Option<String>,
    failures: u32,
    /// The next read is a full one: of every chosen calendar and of the list.
    full_wanted: bool,
    /// The list has been read since the start or the last sign-in.
    listed: bool,
    /// Goes up at each sign-in and sign-out: what was read for an earlier one is dropped.
    era: u64,
    /// Goes up with `era` and whenever calendars are chosen: a read for an earlier choice is dropped.
    generation: u64,
    /// Chosen calendars Graph said are not there, and when; asked again with the next full read.
    gone: HashMap<String, u64>,
    /// When the last read began, for Refresh's limit.
    read_started: Option<Instant>,
    /// What the pages were sent last.
    sent: Option<CalendarData>,
}

/// What the sign-in allows, read once for each decision.
struct Facts {
    secret: Option<String>,
    calendar: bool,
    signed_in: bool,
    account: Option<Account>,
}

enum Mode {
    Off,
    SignedOut,
    Read(String),
}

fn mode(facts: &Facts, inner: &Inner) -> Mode {
    match &facts.secret {
        None => Mode::Off,
        Some(_) if !facts.calendar || inner.chosen.is_empty() => Mode::Off,
        // Signed out only while Microsoft refuses the sign-in itself, as the sign-in says.
        Some(_) if !facts.signed_in => Mode::SignedOut,
        Some(secret) => Mode::Read(secret.clone()),
    }
}

/// One chosen calendar in a read.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Planned {
    id: String,
    /// Read in full by the hourly measure.
    full: bool,
    /// The delta link of a read of the default calendar's changes; none for a new round.
    delta: Option<String>,
}

/// One read: for whom, and what of each calendar.
struct Plan {
    era: u64,
    generation: u64,
    secret: String,
    account: Option<Account>,
    /// The calendar list is read first.
    list: bool,
    /// A full read was asked for (a sign-in, calendars chosen).
    forced: bool,
    calendars: Vec<Planned>,
}

/// Whether a calendar is read in full: never read, the default calendar
/// without a delta link, read in full an hour ago or on another day by the
/// PC's clock, or the clock went back.
fn full_due(per: Option<&PerCalendar>, tracked: bool, now: u64, every_ms: u64, day_of: impl Fn(u64) -> Option<i64>) -> bool {
    let Some(per) = per else {
        return true;
    };
    (tracked && per.delta.is_none()) || per.full_at > now || now - per.full_at >= every_ms || day_of(per.full_at) != day_of(now)
}

fn plan_of(inner: &Inner, secret: String, account: Option<Account>, now: u64, every_ms: u64, day_of: impl Fn(u64) -> Option<i64>) -> Plan {
    let forced = inner.full_wanted;
    let default = default_calendar(&inner.cache.calendars);
    let (mut calendars, mut any_full) = (Vec::new(), false);
    for id in &inner.chosen {
        if !forced && inner.gone.get(id).is_some_and(|at| now.saturating_sub(*at) < every_ms) {
            continue;
        }
        let per = inner.cache.per_calendar.get(id);
        let full = forced || full_due(per, default == Some(id.as_str()), now, every_ms, &day_of);
        any_full |= full;
        let delta = if full { None } else { per.and_then(|per| per.delta.clone()) };
        calendars.push(Planned { id: id.clone(), full, delta });
    }
    Plan { era: inner.era, generation: inner.generation, secret, account, list: forced || any_full || !inner.listed, forced, calendars }
}

/// The events the pages show and how reading them goes.
fn view(inner: &Inner, mode: &Mode, now: u64) -> CalendarData {
    let (state, message) = match mode {
        Mode::Off => return CalendarData { events: Vec::new(), state: CalendarState::Off, message: None, synced_at: None },
        Mode::SignedOut => (CalendarState::SignedOut, Some(MICROSOFT_SIGNED_OUT.to_string())),
        Mode::Read(_) => match inner.phase {
            Phase::Syncing => (CalendarState::Syncing, None),
            Phase::Ok => (CalendarState::Ok, None),
            Phase::Offline => (CalendarState::Offline, inner.message.clone()),
            Phase::Error => (CalendarState::Error, inner.message.clone()),
            Phase::SignedOut => (CalendarState::SignedOut, Some(MICROSOFT_SIGNED_OUT.to_string())),
        },
    };
    CalendarData { events: assemble(&inner.chosen, &inner.cache, Window::around(now)), state, message, synced_at: inner.cache.synced_at }
}

/// What went wrong, in words for the user.
fn describe(error: &ApiError) -> String {
    match error {
        ApiError::Unauthorized => MICROSOFT_SIGNED_OUT.to_string(),
        ApiError::RateLimited(_) => "Outlook Calendar is limiting requests; trying again shortly.".to_string(),
        ApiError::Rejected { status, message } => sentence(&format!("Outlook Calendar refused the request ({status}): {message}")),
        ApiError::Server(message) => sentence(&format!("Outlook Calendar had a problem: {message}")),
        ApiError::Network(message) => sentence(&format!("Could not reach Outlook Calendar: {message}")),
        ApiError::Setup(message) => message.clone(),
    }
}

/// A word for a failure in the log, which holds nothing of the account.
fn kind_of(error: &ApiError) -> String {
    match error {
        ApiError::Unauthorized => "the sign-in was refused".to_string(),
        ApiError::RateLimited(_) => "limited".to_string(),
        ApiError::Rejected { status, .. } => format!("refused, {status}"),
        ApiError::Server(_) => "a server problem".to_string(),
        ApiError::Network(reason) => format!("offline: {reason}"),
        ApiError::Setup(_) => "something to change in Settings".to_string(),
    }
}

/// The kind of an error in a word, for the log: never its text.
fn error_word(error: &ApiError) -> &'static str {
    match error {
        ApiError::Unauthorized => "unauthorized",
        ApiError::RateLimited(_) => "rate-limited",
        ApiError::Rejected { .. } => "rejected",
        ApiError::Server(_) => "server",
        ApiError::Network(_) => "network",
        ApiError::Setup(_) => "setup",
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

/// The PC's local date at `ms` (Unix ms), as days from 1970-01-01, daylight saving time included.
fn local_day(ms: u64) -> Option<i64> {
    Some(clock::local_date(ms).to_days())
}

pub struct OutlookEngine {
    auth: Arc<MicrosoftAuth>,
    cache_path: PathBuf,
    timings: Timings,
    inner: Mutex<Inner>,
    wake: Notify,
    /// One read of the events at a time.
    reading: tokio::sync::Mutex<()>,
    /// One read of the calendar list at a time.
    listing: tokio::sync::Mutex<()>,
    /// Held while the cache file is written or removed.
    file: Mutex<()>,
    /// Held while the pages are told, so that they hear in order.
    emitting: Mutex<()>,
}

impl OutlookEngine {
    /// `chosen`: the Outlook calendars chosen in Settings. The cache in
    /// `cache_dir` is shown until the first read.
    pub fn new(auth: Arc<MicrosoftAuth>, cache_dir: &Path, chosen: Vec<String>) -> OutlookEngine {
        OutlookEngine::with_timings(auth, cache_dir, chosen, Timings::default())
    }

    fn with_timings(auth: Arc<MicrosoftAuth>, cache_dir: &Path, chosen: Vec<String>, timings: Timings) -> OutlookEngine {
        let cache_path = cache_dir.join(CACHE_FILE);
        let cache = load_cache(&cache_path);
        OutlookEngine {
            auth,
            cache_path,
            timings,
            inner: Mutex::new(Inner {
                chosen,
                cache,
                phase: Phase::Syncing,
                message: None,
                failures: 0,
                full_wanted: false,
                listed: false,
                era: 0,
                generation: 0,
                gone: HashMap::new(),
                read_started: None,
                sent: None,
            }),
            wake: Notify::new(),
            reading: tokio::sync::Mutex::new(()),
            listing: tokio::sync::Mutex::new(()),
            file: Mutex::new(()),
            emitting: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn facts(&self) -> Facts {
        Facts { secret: self.auth.sign_in_secret(), calendar: self.auth.granted().calendar, signed_in: self.auth.status().signed_in, account: self.auth.account() }
    }

    /// What the pages show now.
    pub fn data(&self) -> CalendarData {
        let facts = self.facts();
        let inner = self.lock();
        view(&inner, &mode(&facts, &inner), now_ms())
    }

    /// Tells the pages what they show, when it is not what they were told last.
    /// Never on the main thread (`publish_from_a_task`).
    fn publish<R: Runtime>(&self, app: &AppHandle<R>) {
        let _order = self.emitting.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let facts = self.facts();
        let data = {
            let mut inner = self.lock();
            let data = view(&inner, &mode(&facts, &inner), now_ms());
            if inner.sent.as_ref() == Some(&data) {
                return;
            }
            inner.sent = Some(data.clone());
            data
        };
        if let Err(error) = app.emit(EVENTS_EVENT, data) {
            eprintln!("could not send {EVENTS_EVENT} to the pages: {error}");
        }
    }

    /// `publish`, for the callers on the main thread, which must not send
    /// anything itself. What that thread sends reaches a page at once, and what
    /// any other sends only when the main thread comes to it: so it would go
    /// past older events still on their way from a read, and those would be
    /// what stays on show (`emitting_filter` in `sync.rs`).
    fn publish_from_a_task<R: Runtime>(app: &AppHandle<R>) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { app.state::<OutlookEngine>().publish(&app) });
    }

    /// The widget's Refresh, or a peek: what changed is read now, unless a
    /// read began less than 30 seconds ago. Returns whether one was asked for.
    pub fn refresh(&self) -> bool {
        let recent = self.lock().read_started.is_some_and(|at| at.elapsed() < self.timings.refresh_gap);
        if !recent {
            self.wake.notify_one();
        }
        !recent
    }

    /// The calendars chosen in Settings: they are read in full now.
    pub fn choose<R: Runtime>(&self, app: &AppHandle<R>, ids: Vec<String>) {
        {
            let mut inner = self.lock();
            inner.chosen = ids;
            inner.generation += 1;
            inner.full_wanted = true;
            inner.gone.clear();
            if inner.phase == Phase::Ok {
                inner.phase = Phase::Syncing;
            }
        }
        Self::publish_from_a_task(app);
        self.wake.notify_one();
    }

    /// A sign-in went through: what an earlier one read leaves memory and
    /// the cache file goes (it may have been another account's), and the list
    /// and the chosen calendars are read in full at once.
    pub fn signed_in<R: Runtime>(&self, app: &AppHandle<R>) {
        {
            let mut inner = self.lock();
            inner.era += 1;
            inner.generation += 1;
            inner.cache = Cache::empty();
            inner.full_wanted = true;
            inner.listed = false;
            inner.phase = Phase::Syncing;
            inner.message = None;
            inner.failures = 0;
            inner.gone.clear();
        }
        self.forget_file();
        Self::publish_from_a_task(app);
        self.wake.notify_one();
    }

    /// The sign-in may have changed (`MicrosoftAuth::on_change`), such as
    /// Microsoft signing Tickpane out while To Do was reading: the pages are
    /// told at once what Outlook shows now. Cheap: nothing is asked of
    /// Microsoft and the loop is not woken (a new sign-in's read comes from
    /// `signed_in`), and the pages hear nothing when nothing changed for Outlook.
    pub fn auth_changed<R: Runtime>(&self, app: &AppHandle<R>) {
        Self::publish_from_a_task(app);
    }

    /// Microsoft was signed out of: the events leave memory and the cache
    /// file goes. The chosen calendars stay, for the next sign-in.
    pub fn signed_out<R: Runtime>(&self, app: &AppHandle<R>) {
        {
            let mut inner = self.lock();
            inner.era += 1;
            inner.generation += 1;
            inner.cache = Cache::empty();
            inner.full_wanted = true;
            inner.listed = false;
            inner.phase = Phase::Syncing;
            inner.message = None;
            inner.failures = 0;
            inner.gone.clear();
        }
        self.forget_file();
        Self::publish_from_a_task(app);
    }

    /// The user's Outlook calendars, read from Microsoft now, with which are
    /// chosen. The error is a message for the user.
    pub async fn calendars<R: Runtime>(&self, app: &AppHandle<R>) -> Result<Vec<CalendarInfo>, String> {
        let facts = self.facts();
        let Some(secret) = facts.secret else {
            return Err(SIGN_IN_FIRST.to_string());
        };
        if !facts.signed_in {
            return Err(MICROSOFT_SIGNED_OUT.to_string());
        }
        if !facts.calendar {
            return Err(not_allowed_sentence(Api::Calendar));
        }
        let (era, before) = {
            let inner = self.lock();
            (inner.era, inner.cache.clone())
        };
        self.read_list(&secret, era).await.map_err(|error| describe(&error))?;
        let (infos, to_save) = {
            let inner = self.lock();
            if inner.era != era {
                return Err(SIGN_IN_FIRST.to_string());
            }
            (infos(&inner.cache.calendars, &inner.chosen), (!inner.cache.same_as(&before)).then(|| inner.cache.clone()))
        };
        if let Some(cache) = to_save {
            self.write_file(era, &cache);
        }
        // A calendar's name or colour may have changed.
        self.publish(app);
        Ok(infos)
    }

    /// The Outlook on the web page of an event the widget holds, by its key
    /// (`outlook|<calendarId>|<eventId>`). The error is a message for the user.
    pub fn event_link(&self, key: &str) -> Result<String, String> {
        let facts = self.facts();
        let inner = self.lock();
        if matches!(mode(&facts, &inner), Mode::Off) {
            return Err(NOT_THERE.to_string());
        }
        let Some(rest) = key.strip_prefix(KEY_PREFIX) else {
            return Err(NOT_THERE.to_string());
        };
        for id in &inner.chosen {
            let Some(event_id) = rest.strip_prefix(id.as_str()).and_then(|rest| rest.strip_prefix('|')) else {
                continue;
            };
            let found = inner.cache.per_calendar.get(id).and_then(|per| per.events.iter().find(|event| event.id == event_id));
            if let Some(event) = found {
                return event.link.clone().filter(|link| links::is_outlook_link(link)).ok_or_else(|| NO_LINK.to_string());
            }
        }
        Err(NOT_THERE.to_string())
    }

    /// One turn of the loop. Returns how long to wait before the next one.
    pub(crate) async fn cycle<R: Runtime>(&self, app: &AppHandle<R>) -> Duration {
        let _one = self.reading.lock().await;
        let now = now_ms();
        let facts = self.facts();
        let (plan, forget) = {
            let mut inner = self.lock();
            match mode(&facts, &inner) {
                Mode::Off => {
                    // A sign-in that does not allow Calendar, or none, has no use for what an earlier one read.
                    let forget = (facts.secret.is_none() || !facts.calendar) && !inner.cache.is_empty();
                    if forget {
                        inner.cache = Cache::empty();
                        inner.gone.clear();
                    }
                    (None, forget)
                }
                Mode::SignedOut => (None, false),
                Mode::Read(secret) => {
                    inner.read_started = Some(Instant::now());
                    // A failure stays on show while it is tried again; a refusal of an earlier sign-in does not.
                    if matches!(inner.phase, Phase::Ok | Phase::SignedOut) {
                        inner.phase = Phase::Syncing;
                    }
                    (Some(plan_of(&inner, secret, facts.account, now, self.timings.full_every_ms, local_day)), false)
                }
            }
        };
        if forget {
            self.forget_file();
        }
        self.publish(app);
        let Some(plan) = plan else {
            return self.timings.idle;
        };
        let began = Instant::now();
        let mode = if plan.forced || plan.calendars.iter().any(|planned| planned.full) { "full" } else { "incremental" };
        match self.read(&plan, now).await {
            Ok(true) => {
                let events: usize = self.lock().cache.per_calendar.values().map(|per| per.events.len()).sum();
                diagnostics::info("outlook", &format!("read ok ({mode}) in {} ms: {events} event(s) in {} calendar(s)", began.elapsed().as_millis(), plan.calendars.len()));
                self.publish(app);
                self.timings.changes_every
            }
            // Calendars were chosen, or the sign-in changed, meanwhile: read for them next.
            Ok(false) => Duration::from_secs(1),
            Err(error) => {
                diagnostics::warn("outlook", &format!("read failed ({mode}) after {} ms: {}", began.elapsed().as_millis(), error_word(&error)));
                self.failed(app, &plan, error)
            }
        }
    }

    /// Reads what `plan` says and folds it in. `false` when it is for an
    /// earlier choice or sign-in, and was dropped.
    async fn read(&self, plan: &Plan, now: u64) -> Result<bool, ApiError> {
        let window = Window::around(now);
        let before = self.lock().cache.clone();
        if plan.list {
            self.read_list(&plan.secret, plan.era).await?;
        }
        // Which calendar is the default one is known from the list just read, or the cached one.
        let default = default_calendar(&self.lock().cache.calendars).map(str::to_string);
        let mut results = Vec::with_capacity(plan.calendars.len());
        for planned in &plan.calendars {
            let read = if default.as_deref() == Some(planned.id.as_str()) {
                read_default(&self.auth, &plan.secret, planned.delta.as_deref(), window, plan.account).await?
            } else {
                read_other(&self.auth, &plan.secret, &planned.id, window, plan.account, planned.full).await?
            };
            results.push((planned.id.clone(), read));
        }
        let to_save = {
            let mut inner = self.lock();
            if inner.generation != plan.generation {
                return Ok(false);
            }
            for (id, read) in results {
                match read {
                    EventsRead::Gone => {
                        inner.gone.insert(id.clone(), now);
                        inner.cache.per_calendar.remove(&id);
                    }
                    EventsRead::Full { events, delta, round } => {
                        inner.gone.remove(&id);
                        let full_at = match inner.cache.per_calendar.get(&id) {
                            Some(per) if !round => per.full_at,
                            _ => now,
                        };
                        inner.cache.per_calendar.insert(id, PerCalendar { delta, full_at, events });
                    }
                    EventsRead::Changes { changes, delta } => {
                        let per = inner.cache.per_calendar.entry(id).or_default();
                        merge_events(&mut per.events, changes);
                        per.delta = delta;
                    }
                }
            }
            // What fell out of the window goes, and so do calendars no longer chosen.
            let chosen = inner.chosen.clone();
            inner.cache.per_calendar.retain(|id, _| chosen.contains(id));
            for per in inner.cache.per_calendar.values_mut() {
                per.events.retain(|event| window.holds(event));
            }
            inner.cache.synced_at = Some(now_ms());
            if plan.forced {
                inner.full_wanted = false;
            }
            inner.failures = 0;
            let gone = chosen.iter().any(|id| inner.gone.contains_key(id));
            inner.phase = if gone { Phase::Error } else { Phase::Ok };
            inner.message = gone.then(|| GONE.to_string());
            (!inner.cache.same_as(&before)).then(|| inner.cache.clone())
        };
        if let Some(cache) = to_save {
            self.write_file(plan.era, &cache);
        }
        Ok(true)
    }

    /// Reads the calendar list into the cache.
    async fn read_list(&self, secret: &str, era: u64) -> Result<(), ApiError> {
        let _one = self.listing.lock().await;
        let calendars = read_list(&self.auth, secret).await?;
        let mut inner = self.lock();
        if inner.era == era {
            inner.cache.calendars = calendars;
            inner.listed = true;
        }
        Ok(())
    }

    /// A read failed: what the pages are told, and how long until the next try.
    fn failed<R: Runtime>(&self, app: &AppHandle<R>, plan: &Plan, error: ApiError) -> Duration {
        // Microsoft refused the sign-in itself (its refresh token), rather than Graph one access token.
        let status = self.auth.status();
        let sign_in_refused = !status.signed_in || status.problem.as_deref() == Some(MICROSOFT_SIGNED_OUT);
        let wait = {
            let mut inner = self.lock();
            if inner.generation != plan.generation {
                return Duration::from_secs(1);
            }
            // Nothing of the account in the log: no calendar, no event, no message from Microsoft.
            eprintln!("outlook calendar: the events could not be read ({})", kind_of(&error));
            inner.failures += 1;
            let backoff = self.timings.backoff[(inner.failures as usize - 1).min(self.timings.backoff.len() - 1)];
            inner.message = Some(describe(&error));
            match error {
                // Nothing more is read until the next sign-in.
                ApiError::Unauthorized if sign_in_refused => {
                    inner.phase = Phase::SignedOut;
                    self.timings.idle
                }
                // Graph refused a fresh access token, but the sign-in stands: tried again like any error.
                ApiError::Unauthorized => {
                    inner.phase = Phase::Error;
                    inner.message = Some(ACCESS_REFUSED.to_string());
                    backoff
                }
                ApiError::Network(_) => {
                    inner.phase = Phase::Offline;
                    backoff
                }
                ApiError::RateLimited(seconds) => {
                    inner.phase = Phase::Error;
                    backoff.max(Duration::from_secs(seconds.unwrap_or(0)))
                }
                _ => {
                    inner.phase = Phase::Error;
                    backoff
                }
            }
        };
        self.publish(app);
        wait
    }

    fn write_file(&self, era: u64, cache: &Cache) {
        let _file = self.file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // Not after a sign-out has removed it.
        if self.lock().era != era {
            return;
        }
        if let Err(error) = save_cache(&self.cache_path, cache) {
            eprintln!("outlook calendar: could not save the calendar cache ({error})");
        }
    }

    fn forget_file(&self) {
        let _file = self.file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Err(error) = forget_cache(&self.cache_path) {
            eprintln!("outlook calendar: could not delete the calendar cache ({error})");
        }
    }
}

/// The user's Outlook calendars, read from Microsoft now, with which are
/// chosen. The error is a message for the user.
#[tauri::command]
pub async fn microsoft_calendars(app: AppHandle) -> Result<Vec<CalendarInfo>, String> {
    let engine = app.state::<OutlookEngine>();
    engine.calendars(&app).await
}

/// The Outlook events the widget shows, and how reading them goes.
#[tauri::command]
pub fn get_outlook_calendar_events(app: AppHandle) -> CalendarData {
    app.state::<OutlookEngine>().data()
}

/// Starts the loop: read, wait for the timer or a wake-up, again.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let engine = app.state::<OutlookEngine>();
        loop {
            let wait = engine.cycle(&app).await;
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = engine.wake.notified() => {}
            }
        }
    });
}

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
