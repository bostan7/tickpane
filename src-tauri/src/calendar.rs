//! Google Calendar's events beside the tasks: an engine of its own, whatever
//! task source is in use. Events are never tasks.
//!
//! It reads the calendars chosen in Settings as a window around now: all of
//! it every hour, when the PC's date changes, when calendars are chosen and
//! after a sign-in; in between, every five minutes and on Refresh (at most
//! every 30 seconds), only what changed. What it read is kept in
//! `calendar-google.json` in the cache folder, shown at start for offline use,
//! and removed at sign-out. With Calendar not allowed, nobody signed in, or
//! no calendar chosen, it is "off": nothing shown and nothing asked of Google.
//!
//! With the write permission (`calendar.events.owned`) it also adds, changes
//! and deletes the user's own events (`add_event`, `change_event`,
//! `delete_event`): only on calendars they own that the widget shows, only
//! events they organize without guests, never sending anyone an update. Every
//! check is made here, before anything is sent; what the page says an event
//! allows is never taken. A change or delete goes with the etag the event was
//! read with (`If-Match`): one changed elsewhere since is left as it is, and
//! read again at once. There is no queue: what cannot reach Google is
//! refused. Google's answer goes into the cache at once.
//!
//! Calendar ids are often email addresses and events are the user's own, so
//! neither is ever logged, nor a title or Google's own message; the messages
//! name no account.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::Notify;

use serde_json::Value;

use crate::diagnostics;
use crate::google::calendar::{self as wire, CalendarEvent, CalendarInfo, CalendarProvider, EventChange, EventTime, EventsRead, KnownCalendar, Shown, StoredEvent, Window};
use crate::google::http::{not_allowed_sentence, Api, GoogleFailure};
use crate::google::{sentence, GoogleAuth, CLIENT_REFUSED, GOOGLE_SIGNED_OUT};
use crate::links;
use crate::source::model::{civil_from_days, parse_instant, ApiError};

/// The cache, in the cache folder (the mock folder in a test run).
pub const CACHE_FILE: &str = "calendar-google.json";
/// 2 since milestone 15: calendars keep their access role and owner, events
/// who organizes them and whether they have guests. An older cache lacks
/// those, so the first start reads everything again.
const CACHE_VERSION: u32 = 2;
/// Tells the pages what to show (`CalendarData`).
pub const EVENTS_EVENT: &str = "calendar-events";
pub const GONE: &str = "A calendar chosen in Settings is no longer available.";
pub const SIGN_IN_FIRST: &str = "Sign in with Google first (Settings → Google).";
pub const NO_LINK: &str = "This event has no Google Calendar link.";
pub const NOT_THERE: &str = "That event is no longer in Google Calendar.";

// What a write of an event is refused with, before anything is sent or after Google's answer.
pub const ONLY_GOOGLE: &str = "Only Google Calendar events can be changed from Tickpane.";
pub const WRITE_NOT_ALLOWED: &str =
    "Changing events was not allowed when you signed in. Sign in with Google again and tick “Add and change events” (Settings → Google).";
pub const NOT_YOURS: &str = "Tickpane changes only your own events without guests, on calendars you own. Change this one in Google Calendar.";
pub const NOT_ADDABLE: &str = "Tickpane can add events only to calendars you own that the widget shows.";
pub const NO_NAME: &str = "Give the event a name.";
pub const NAME_TOO_LONG: &str = "That name is too long.";
pub const END_FIRST: &str = "The end must be after the start.";
pub const MIXED_TIMES: &str = "The start and the end must both be all-day or both have a time.";
pub const UNREADABLE_TIME: &str = "Tickpane could not read that date or time.";
pub const UNREADABLE_ZONE: &str = "Tickpane could not read that time zone.";
pub const TOO_LONG_EVENT: &str = "An event can last at most 366 days.";
pub const START_AND_END: &str = "Change the start and the end together.";
pub const WRITE_REFUSED: &str = "Google Calendar did not let Tickpane change this event.";
/// Any other refusal of a write (400, 409 and the like). Google's own message
/// is never shown: it can quote what was sent.
pub const WRITE_NOT_ACCEPTED: &str = "Google Calendar did not accept that change.";
/// The event's etag is no longer the one read (412): it was changed elsewhere
/// since, and nothing was changed here. What Google holds is read at once.
pub const CHANGED_ELSEWHERE: &str = "This event was changed in Google Calendar meanwhile. Look at it again after the refresh.";
/// A write Google answered with something that could not be read: it may
/// well have gone through, so what Google holds is read at once.
pub const ANSWER_UNREADABLE: &str = "Google Calendar had a problem: its answer could not be read.";
/// Said whenever the answer did not come back, though the request may have
/// reached Google: the next read shows what Google holds.
pub const WRITE_OFFLINE: &str = "Could not reach Google Calendar, so the change may not have been made. It shows after the next refresh if it was.";
/// Google still limits the write after `http::call` has sent it three more
/// times (waiting as Retry-After says, else 1, 2 and 4 seconds): only then is
/// the user told. Nothing tries it again after that.
pub const WRITE_LIMITED: &str = "Google Calendar is limiting requests. Try again in a moment.";
/// The longest name of an event, in characters.
const MAX_TITLE: usize = 1024;
/// The longest time zone name taken, in characters.
const MAX_ZONE: usize = 100;
/// The longest `dateTime` taken, in bytes.
const MAX_DATE_TIME: usize = 64;
/// The longest event, in days.
const MAX_DAYS: i64 = 366;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// How reading the calendar goes. Mirrored by `CalendarState` in src/lib/backend.ts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CalendarState {
    /// Calendar not allowed, nobody signed in, or no calendar chosen.
    Off,
    Ok,
    Syncing,
    /// Google could not be reached; the events read last stay.
    Offline,
    /// Google answered with a failure, or a chosen calendar is gone.
    Error,
    /// Google refused the sign-in: nothing is read until the next one.
    SignedOut,
}

/// What the pages show. Mirrored by `CalendarData` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarData {
    /// In the window, sorted by start; declined, cancelled and working-location events left out.
    pub events: Vec<CalendarEvent>,
    pub state: CalendarState,
    /// Why, as a sentence, for offline, error and signedOut; none otherwise.
    pub message: Option<String>,
    /// When the events were last read, Unix ms.
    pub synced_at: Option<u64>,
}

/// How long the engine waits for one thing or another.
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

/// The cache file: `{"version":2,"calendars":[…],"listSyncToken":…,"perCalendar":{"<id>":{"syncToken":…,"fullAt":<ms>,"events":[…]}},"syncedAt":<ms>}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cache {
    version: u32,
    #[serde(default)]
    calendars: Vec<KnownCalendar>,
    #[serde(default)]
    list_sync_token: Option<String>,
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
        self.calendars.is_empty() && self.list_sync_token.is_none() && self.per_calendar.is_empty() && self.synced_at.is_none()
    }

    /// The same, but for when it was read.
    fn same_as(&self, other: &Cache) -> bool {
        self.calendars == other.calendars && self.list_sync_token == other.list_sync_token && self.per_calendar == other.per_calendar
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PerCalendar {
    #[serde(default)]
    sync_token: Option<String>,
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
            eprintln!("calendar: ignoring a calendar cache that could not be read");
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
    /// Google refused the sign-in (or a fresh access token): nothing is read until the next sign-in.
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
    account: u64,
    /// Goes up with `account` and whenever calendars are chosen: a read for an earlier choice is dropped.
    generation: u64,
    /// Chosen calendars Google said are not there, and when; asked again with the next full read.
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
    /// Events may be added and changed on the user's own calendars.
    calendar_write: bool,
    signed_in: bool,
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
        Some(_) if !facts.signed_in || inner.phase == Phase::SignedOut => Mode::SignedOut,
        Some(secret) => Mode::Read(secret.clone()),
    }
}

/// One read: for whom, and what of each calendar.
struct Plan {
    account: u64,
    generation: u64,
    secret: String,
    /// The calendar list is read first.
    list: bool,
    /// A full read was asked for (a sign-in, calendars chosen).
    forced: bool,
    /// Each calendar with the sync token of a read of changes, or none for a full read.
    calendars: Vec<(String, Option<String>)>,
}

/// Whether a calendar is read in full: never read, no sync token, read in
/// full an hour ago or on another day by the PC's clock, or the clock went back.
fn full_due(per: Option<&PerCalendar>, now: u64, every_ms: u64, day_of: impl Fn(u64) -> Option<i64>) -> bool {
    let Some(per) = per else {
        return true;
    };
    per.sync_token.is_none() || per.full_at > now || now - per.full_at >= every_ms || day_of(per.full_at) != day_of(now)
}

fn plan_of(inner: &Inner, secret: String, now: u64, every_ms: u64, day_of: impl Fn(u64) -> Option<i64>) -> Plan {
    let forced = inner.full_wanted;
    let (mut calendars, mut any_full) = (Vec::new(), false);
    for id in &inner.chosen {
        if !forced && inner.gone.get(id).is_some_and(|at| now.saturating_sub(*at) < every_ms) {
            continue;
        }
        let per = inner.cache.per_calendar.get(id);
        let full = forced || full_due(per, now, every_ms, &day_of);
        any_full |= full;
        let token = if full { None } else { per.and_then(|per| per.sync_token.clone()) };
        calendars.push((id.clone(), token));
    }
    Plan { account: inner.account, generation: inner.generation, secret, list: forced || any_full || !inner.listed, forced, calendars }
}

/// The events the pages show and how reading them goes. `write`: the write
/// permission is granted; events are editable only while they are read.
fn view(inner: &Inner, mode: &Mode, write: bool, now: u64) -> CalendarData {
    let (state, message) = match mode {
        Mode::Off => return CalendarData { events: Vec::new(), state: CalendarState::Off, message: None, synced_at: None },
        Mode::SignedOut => (CalendarState::SignedOut, Some(GOOGLE_SIGNED_OUT.to_string())),
        Mode::Read(_) => match inner.phase {
            Phase::Syncing => (CalendarState::Syncing, None),
            Phase::Ok => (CalendarState::Ok, None),
            Phase::Offline => (CalendarState::Offline, inner.message.clone()),
            Phase::Error => (CalendarState::Error, inner.message.clone()),
            Phase::SignedOut => (CalendarState::SignedOut, Some(GOOGLE_SIGNED_OUT.to_string())),
        },
    };
    let write = write && matches!(mode, Mode::Read(_));
    let order = wire::precedence(&inner.chosen, &inner.cache.calendars);
    let shown: Vec<Shown<'_>> = order
        .iter()
        .filter_map(|&id| {
            let per = inner.cache.per_calendar.get(id)?;
            let calendar = inner.cache.calendars.iter().find(|calendar| calendar.id == id);
            Some(Shown { id, calendar, events: &per.events, writable: write && writable(inner, id) })
        })
        .collect();
    CalendarData { events: wire::assemble(&shown, Window::around(now)), state, message, synced_at: inner.cache.synced_at }
}

/// What went wrong, in words for the user.
pub fn describe(error: &ApiError) -> String {
    match error {
        ApiError::Unauthorized => GOOGLE_SIGNED_OUT.to_string(),
        ApiError::RateLimited(_) => "Google Calendar is limiting requests; trying again shortly.".to_string(),
        ApiError::Rejected { status, message } => sentence(&format!("Google Calendar refused the request ({status}): {message}")),
        ApiError::Server(message) => sentence(&format!("Google Calendar had a problem: {message}")),
        ApiError::Network(message) => sentence(&format!("Could not reach Google Calendar: {message}")),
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

/// Whether Tickpane may change events on calendar `id`, the write permission
/// granted: it is chosen for the widget, and the user owns it.
fn writable(inner: &Inner, id: &str) -> bool {
    let calendars = &inner.cache.calendars;
    inner.chosen.iter().any(|chosen| chosen == id) && calendars.iter().find(|calendar| calendar.id == id).is_some_and(|calendar| wire::owned(calendar, wire::primary_id(calendars)))
}

/// The chosen calendar and the event that `key` (`<calendarId>|<eventId>`) names, from what was read.
fn held(inner: &Inner, key: &str) -> Option<(String, StoredEvent)> {
    inner.chosen.iter().find_map(|id| {
        let event_id = key.strip_prefix(id.as_str())?.strip_prefix('|')?;
        let event = inner.cache.per_calendar.get(id)?.events.iter().find(|event| event.id == event_id)?;
        Some((id.clone(), event.clone()))
    })
}

/// A new event from the page. Mirrored by `NewEvent` in src/lib/backend.ts.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewEvent {
    pub calendar_id: String,
    pub title: String,
    /// `date` for an all-day event (with the end the day after its last day), else `dateTime` with its offset.
    pub start: EventTime,
    pub end: EventTime,
}

/// A change to one event from the page; what is left out stays. Mirrored by
/// `EventEdit` in src/lib/backend.ts.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventEdit {
    #[serde(default)]
    pub title: Option<String>,
    /// Comes with `end`.
    #[serde(default)]
    pub start: Option<EventTime>,
    #[serde(default)]
    pub end: Option<EventTime>,
}

/// A name for a new event: trimmed, 1 to 1024 characters. The error is a sentence.
fn checked_title(title: &str) -> Result<String, String> {
    match checked_new_title(title)? {
        title if title.is_empty() => Err(NO_NAME.to_string()),
        title => Ok(title),
    }
}

/// A new name for an event: trimmed, at most 1024 characters. Empty takes
/// the name away (the Undo of naming an event that had none sends that).
fn checked_new_title(title: &str) -> Result<String, String> {
    let title = title.trim();
    if title.chars().count() > MAX_TITLE {
        return Err(NAME_TOO_LONG.to_string());
    }
    Ok(title.to_string())
}

/// A start or end the page gave, read.
enum Moment {
    /// A day, as days from 1970-01-01, and as it was written.
    Day(i64, String),
    /// An instant in Unix ms, as it was written, and the zone it is in.
    At(i64, String, Option<String>),
}

fn present(text: &Option<String>) -> Option<&str> {
    text.as_deref().map(str::trim).filter(|text| !text.is_empty())
}

/// `YYYY-MM-DD` of a day there is, as days from 1970-01-01.
fn day_number(date: &str) -> Option<i64> {
    let days = wire::day_ms(date)? / DAY_MS;
    let (year, month, day) = civil_from_days(days);
    (format!("{year:04}-{month:02}-{day:02}") == date).then_some(days)
}

/// Written exactly as RFC 3339 has it, as Google takes it:
/// `YYYY-MM-DDTHH:MM:SS`, a fraction if any, then `Z` or `±hh:mm`; an
/// uppercase `T` and `Z`, nothing before or after. The values themselves are
/// `parse_instant`'s to check, which the other sources share and which takes
/// more ways of writing a time than Google does.
fn is_strict_rfc3339(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digits = |from: usize, to: usize| bytes.get(from..to).is_some_and(|part| part.iter().all(u8::is_ascii_digit));
    let shaped = bytes.len() >= 20
        && digits(0, 4)
        && bytes[4] == b'-'
        && digits(5, 7)
        && bytes[7] == b'-'
        && digits(8, 10)
        && bytes[10] == b'T'
        && digits(11, 13)
        && bytes[13] == b':'
        && digits(14, 16)
        && bytes[16] == b':'
        && digits(17, 19);
    if !shaped {
        return false;
    }
    let mut rest = &bytes[19..];
    if let Some(fraction) = rest.strip_prefix(b".") {
        let count = fraction.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if count == 0 {
            return false;
        }
        rest = &fraction[count..];
    }
    match rest {
        [b'Z'] => true,
        [b'+' | b'-', h1, h2, b':', m1, m2] => {
            [h1, h2, m1, m2].iter().all(|byte| byte.is_ascii_digit()) && (h1 - b'0') * 10 + (h2 - b'0') <= 23 && (m1 - b'0') * 10 + (m2 - b'0') <= 59
        }
        _ => false,
    }
}

/// One of `date` (all day) or `dateTime` (strict RFC 3339 with its offset),
/// readable, and a time zone of at most 100 characters without control characters.
fn moment(time: &EventTime) -> Result<Moment, String> {
    let unreadable = || UNREADABLE_TIME.to_string();
    match (present(&time.date), present(&time.date_time)) {
        (Some(date), None) => day_number(date).map(|day| Moment::Day(day, date.to_string())).ok_or_else(unreadable),
        (None, Some(at)) => {
            let ms = Some(at)
                .filter(|at| at.len() <= MAX_DATE_TIME && is_strict_rfc3339(at))
                .and_then(parse_instant)
                .and_then(|ms| i64::try_from(ms).ok())
                .ok_or_else(unreadable)?;
            let zone = present(&time.time_zone);
            if zone.is_some_and(|zone| zone.chars().count() > MAX_ZONE || zone.chars().any(char::is_control)) {
                return Err(UNREADABLE_ZONE.to_string());
            }
            Ok(Moment::At(ms, at.to_string(), zone.map(str::to_string)))
        }
        _ => Err(unreadable()),
    }
}

/// The length of an event, which must be more than nothing and at most `most`.
fn length_fits(length: i64, most: i64) -> Result<(), String> {
    if length <= 0 {
        Err(END_FIRST.to_string())
    } else if length > most {
        Err(TOO_LONG_EVENT.to_string())
    } else {
        Ok(())
    }
}

/// The start and end of an event as they are sent: both all-day or both
/// timed, readable, the end after the start, at most 366 days apart. An
/// all-day event's zone is left out. The error is a sentence.
fn checked_times(start: &EventTime, end: &EventTime) -> Result<(EventTime, EventTime), String> {
    match (moment(start)?, moment(end)?) {
        (Moment::Day(from, start), Moment::Day(to, end)) => {
            length_fits(to - from, MAX_DAYS)?;
            let day = |date: String| EventTime { date: Some(date), date_time: None, time_zone: None };
            Ok((day(start), day(end)))
        }
        (Moment::At(from, start, start_zone), Moment::At(to, end, end_zone)) => {
            length_fits(to - from, MAX_DAYS * DAY_MS)?;
            Ok((EventTime { date: None, date_time: Some(start), time_zone: start_zone }, EventTime { date: None, date_time: Some(end), time_zone: end_zone }))
        }
        _ => Err(MIXED_TIMES.to_string()),
    }
}

/// What a write Google refused means.
#[derive(Debug, PartialEq)]
enum Refusal {
    /// 404 or 410: the event, or its calendar, is not there.
    Gone,
    /// A sentence for the user.
    Said(String),
    /// A sentence for the user, and what Google holds is read now: the event
    /// changed meanwhile (412), or the write may have gone through though its
    /// answer could not be read.
    Reread(String),
}

/// A refused write, for the user, and a word for the log that holds nothing
/// of the account. Every sentence is Tickpane's own: none quotes Google's
/// message, which can hold what was sent.
fn refusal(failure: GoogleFailure) -> (Refusal, &'static str) {
    if failure.is_scope_refusal() {
        return (Refusal::Said(WRITE_NOT_ALLOWED.to_string()), "not allowed");
    }
    match failure {
        GoogleFailure::Status { status: 403, .. } => (Refusal::Said(WRITE_REFUSED.to_string()), "refused, 403"),
        GoogleFailure::Status { status: 404 | 410, .. } => (Refusal::Gone, "not there"),
        GoogleFailure::Status { status: 412, .. } => (Refusal::Reread(CHANGED_ELSEWHERE.to_string()), "changed elsewhere, 412"),
        // Still 401 with a fresh access token.
        GoogleFailure::Status { status: 401, .. } | GoogleFailure::SignedOut => (Refusal::Said(GOOGLE_SIGNED_OUT.to_string()), "unauthorized"),
        GoogleFailure::Status { status: 400..=499, .. } => (Refusal::Said(WRITE_NOT_ACCEPTED.to_string()), "rejected"),
        GoogleFailure::Status { status, .. } => (Refusal::Said(describe(&ApiError::Server(format!("it answered {status}")))), "server"),
        GoogleFailure::RateLimited { .. } => (Refusal::Said(WRITE_LIMITED.to_string()), "rate-limited"),
        GoogleFailure::Network(_) | GoogleFailure::NoMock => (Refusal::Said(WRITE_OFFLINE.to_string()), "offline"),
        GoogleFailure::Client => (Refusal::Said(CLIENT_REFUSED.to_string()), "setup"),
        GoogleFailure::Unreadable(_) => (Refusal::Reread(ANSWER_UNREADABLE.to_string()), "its answer could not be read"),
    }
}

/// A write went through: `what` is add, change, delete or occurrence cancel.
fn noted(what: &str) {
    diagnostics::info("calendar", &format!("event {what}: done"));
}

/// A write did not go through, by the kind of its failure only.
fn not_done(what: &str, word: &str) {
    eprintln!("google calendar: an event {what} did not go through ({word})");
    diagnostics::warn("calendar", &format!("event {what} failed: {word}"));
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

/// The PC's local date at `ms` (Unix ms), as days from 1970-01-01, daylight
/// saving time included; `None` should Windows not say. Windows is asked
/// through the one copy of that code, `summary::LocalClock`.
fn local_day(ms: u64) -> Option<i64> {
    crate::summary::local_clock().at(ms).map(|local| local.day)
}

pub struct CalendarEngine {
    auth: Arc<GoogleAuth>,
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

impl CalendarEngine {
    /// `chosen`: the calendars chosen in Settings. The cache in `cache_dir` is
    /// shown until the first read.
    pub fn new(auth: Arc<GoogleAuth>, cache_dir: &Path, chosen: Vec<String>) -> CalendarEngine {
        CalendarEngine::with_timings(auth, cache_dir, chosen, Timings::default())
    }

    fn with_timings(auth: Arc<GoogleAuth>, cache_dir: &Path, chosen: Vec<String>, timings: Timings) -> CalendarEngine {
        let cache_path = cache_dir.join(CACHE_FILE);
        let cache = load_cache(&cache_path);
        CalendarEngine {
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
                account: 0,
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
        let secret = self.auth.sign_in_secret();
        let granted = self.auth.granted();
        Facts { calendar: granted.calendar, calendar_write: granted.calendar_write, signed_in: self.auth.status().signed_in, secret }
    }

    /// What the pages show now.
    pub fn data(&self) -> CalendarData {
        let facts = self.facts();
        let inner = self.lock();
        view(&inner, &mode(&facts, &inner), facts.calendar_write, now_ms())
    }

    /// Tells the pages what they show, when it is not what they were told last.
    /// Never on the main thread (`publish_from_a_task`).
    fn publish<R: Runtime>(&self, app: &AppHandle<R>) {
        let _order = self.emitting.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let facts = self.facts();
        let data = {
            let mut inner = self.lock();
            let data = view(&inner, &mode(&facts, &inner), facts.calendar_write, now_ms());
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
        tauri::async_runtime::spawn(async move { app.state::<CalendarEngine>().publish(&app) });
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

    /// A sign-in went through: the list and the chosen calendars are read in full.
    pub fn signed_in<R: Runtime>(&self, app: &AppHandle<R>) {
        {
            let mut inner = self.lock();
            inner.account += 1;
            inner.generation += 1;
            inner.full_wanted = true;
            inner.listed = false;
            inner.phase = Phase::Syncing;
            inner.message = None;
            inner.failures = 0;
            inner.gone.clear();
        }
        Self::publish_from_a_task(app);
        self.wake.notify_one();
    }

    /// Google was signed out of: the events leave memory and the cache file
    /// goes. The chosen calendars stay, for the next sign-in.
    pub fn signed_out<R: Runtime>(&self, app: &AppHandle<R>) {
        {
            let mut inner = self.lock();
            inner.account += 1;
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

    /// The user's calendars, read from Google now, with which are chosen. The
    /// error is a message for the user.
    pub async fn calendars<R: Runtime>(&self, app: &AppHandle<R>) -> Result<Vec<CalendarInfo>, String> {
        let facts = self.facts();
        let Some(secret) = facts.secret else {
            return Err(SIGN_IN_FIRST.to_string());
        };
        if !facts.signed_in {
            return Err(GOOGLE_SIGNED_OUT.to_string());
        }
        if !facts.calendar {
            return Err(not_allowed_sentence(Api::Calendar));
        }
        let (account, before) = {
            let inner = self.lock();
            (inner.account, inner.cache.clone())
        };
        self.read_list(&secret, account).await.map_err(|error| describe(&error))?;
        let (infos, to_save) = {
            let inner = self.lock();
            if inner.account != account {
                return Err(SIGN_IN_FIRST.to_string());
            }
            (wire::infos(&inner.cache.calendars, &inner.chosen, facts.calendar_write), (!inner.cache.same_as(&before)).then(|| inner.cache.clone()))
        };
        if let Some(cache) = to_save {
            self.write_file(account, &cache);
        }
        // A calendar's name or colour may have changed.
        self.publish(app);
        Ok(infos)
    }

    /// The Google Calendar page of an event the widget holds. The error is a message for the user.
    pub fn event_link(&self, key: &str) -> Result<String, String> {
        let facts = self.facts();
        let inner = self.lock();
        if matches!(mode(&facts, &inner), Mode::Off) {
            return Err(NOT_THERE.to_string());
        }
        for id in &inner.chosen {
            let Some(event_id) = key.strip_prefix(id.as_str()).and_then(|rest| rest.strip_prefix('|')) else {
                continue;
            };
            let found = inner.cache.per_calendar.get(id).and_then(|per| per.events.iter().find(|event| event.id == event_id));
            if let Some(event) = found {
                return event.link.clone().filter(|link| links::is_calendar_link(link)).ok_or_else(|| NO_LINK.to_string());
            }
        }
        Err(NOT_THERE.to_string())
    }

    /// The calendars an event can be added to, from memory: chosen for the
    /// widget, owned by the user, with the write permission granted; the
    /// primary calendar first, then as they were chosen. None without the
    /// write permission.
    pub fn event_calendars(&self) -> Vec<CalendarInfo> {
        let facts = self.facts();
        if facts.secret.is_none() || !facts.calendar_write {
            return Vec::new();
        }
        let inner = self.lock();
        wire::precedence(&inner.chosen, &inner.cache.calendars)
            .into_iter()
            .filter(|id| writable(&inner, id))
            .filter_map(|id| inner.cache.calendars.iter().find(|calendar| calendar.id == id))
            .map(|calendar| wire::info(calendar, true, true))
            .collect()
    }

    /// Adds an event to a calendar the user owns that the widget shows, and
    /// returns it as the pages show it. The error is a sentence for the user.
    pub async fn add_event<R: Runtime>(&self, app: &AppHandle<R>, event: NewEvent) -> Result<CalendarEvent, String> {
        // One read or write at a time: a read that began before would not have it.
        let _one = self.reading.lock().await;
        let (secret, account) = self.writer()?;
        let addable = writable(&self.lock(), &event.calendar_id);
        if !addable {
            return Err(NOT_ADDABLE.to_string());
        }
        let title = checked_title(&event.title)?;
        let (start, end) = checked_times(&event.start, &event.end)?;
        match wire::insert_event(&self.auth, &secret, &event.calendar_id, wire::insert_body(&title, &start, &end)).await {
            Ok(answer) => self.took(app, account, &event.calendar_id, &answer, "add"),
            Err(failure) => {
                let (refusal, word) = refusal(failure);
                not_done("add", word);
                Err(match refusal {
                    Refusal::Gone => GONE.to_string(),
                    Refusal::Said(sentence) => sentence,
                    Refusal::Reread(sentence) => self.read_soon(sentence),
                })
            }
        }
    }

    /// Has what Google holds read now, past Refresh's limit, and gives back
    /// `sentence`: a write was refused for an out-of-date copy of the event,
    /// or may have gone through without an answer that could be read.
    fn read_soon(&self, sentence: String) -> String {
        self.wake.notify_one();
        sentence
    }

    /// Renames, moves or retimes one of the user's own events (one occurrence
    /// of a repeating one), and returns it as it is now. The error is a
    /// sentence for the user.
    pub async fn change_event<R: Runtime>(&self, app: &AppHandle<R>, key: &str, edit: EventEdit) -> Result<CalendarEvent, String> {
        if CalendarProvider::of_key(key) != CalendarProvider::Google {
            return Err(ONLY_GOOGLE.to_string());
        }
        let _one = self.reading.lock().await;
        let (secret, account) = self.writer()?;
        let (calendar_id, event) = self.changeable(key)?;
        // An empty name takes the event's name away, as Google Calendar allows.
        let title = edit.title.as_deref().map(checked_new_title).transpose()?;
        let times = match (&edit.start, &edit.end) {
            (Some(start), Some(end)) => Some(checked_times(start, end)?),
            (None, None) => None,
            _ => return Err(START_AND_END.to_string()),
        };
        if title.is_none() && times.is_none() {
            // Nothing to change: the event as it is.
            let inner = self.lock();
            return Ok(wire::shown(&calendar_id, inner.cache.calendars.iter().find(|calendar| calendar.id == calendar_id), true, &event));
        }
        let body = wire::edit_body(title.as_deref(), times.as_ref().map(|(start, end)| (start, end)));
        // Only the event as it was read: changed elsewhere since, Google answers 412.
        match wire::patch_event(&self.auth, &secret, &calendar_id, &event.id, event.etag.as_deref(), body).await {
            Ok(answer) => self.took(app, account, &calendar_id, &answer, "change"),
            Err(failure) => {
                let (refusal, word) = refusal(failure);
                not_done("change", word);
                match refusal {
                    Refusal::Gone => {
                        self.forget_event(app, account, &calendar_id, &event.id);
                        Err(NOT_THERE.to_string())
                    }
                    Refusal::Said(sentence) => Err(sentence),
                    Refusal::Reread(sentence) => Err(self.read_soon(sentence)),
                }
            }
        }
    }

    /// Deletes one of the user's own events; of a repeating one, only the
    /// occurrence is cancelled. One already gone (410, or 404) counts as
    /// deleted. Only the event as it was read: one changed elsewhere since is
    /// left as it is (412). The error is a sentence for the user.
    pub async fn delete_event<R: Runtime>(&self, app: &AppHandle<R>, key: &str) -> Result<(), String> {
        if CalendarProvider::of_key(key) != CalendarProvider::Google {
            return Err(ONLY_GOOGLE.to_string());
        }
        let _one = self.reading.lock().await;
        let (secret, account) = self.writer()?;
        // Gone from what was read, as when a read during the Undo time found it
        // deleted elsewhere: there is nothing left to delete, so nothing is sent
        // and it counts as done, as a 404 or 410 from Google would.
        if held(&self.lock(), key).is_none() {
            noted("delete of an event already gone");
            return Ok(());
        }
        let (calendar_id, event) = self.changeable(key)?;
        let etag = event.etag.as_deref();
        let (what, sent) = match &event.series {
            // One occurrence: cancelled by its own id, as Google's guide does it.
            Some(_) => ("occurrence cancel", wire::patch_event(&self.auth, &secret, &calendar_id, &event.id, etag, wire::cancel_body()).await.map(|_| ())),
            None => ("delete", wire::delete_event(&self.auth, &secret, &calendar_id, &event.id, etag).await),
        };
        let refused = match sent {
            Ok(()) => None,
            // An occurrence already cancelled, or no longer there: deleted all the same.
            Err(failure) if matches!(failure.status(), Some(404 | 410)) => None,
            Err(failure) => Some(refusal(failure)),
        };
        match refused {
            None => {
                if !self.forget_event(app, account, &calendar_id, &event.id) {
                    return Err(SIGN_IN_FIRST.to_string());
                }
                noted(what);
                Ok(())
            }
            Some((Refusal::Gone, word)) => {
                not_done(what, word);
                self.forget_event(app, account, &calendar_id, &event.id);
                Err(NOT_THERE.to_string())
            }
            Some((Refusal::Said(sentence), word)) => {
                not_done(what, word);
                Err(sentence)
            }
            Some((Refusal::Reread(sentence), word)) => {
                not_done(what, word);
                Err(self.read_soon(sentence))
            }
        }
    }

    /// The sign-in a write goes with, and the account it is for: signed in,
    /// not refused by Google, and with the write permission. The error is a sentence.
    fn writer(&self) -> Result<(String, u64), String> {
        let facts = self.facts();
        let inner = self.lock();
        let Some(secret) = facts.secret else {
            return Err(SIGN_IN_FIRST.to_string());
        };
        if !facts.signed_in || inner.phase == Phase::SignedOut {
            return Err(GOOGLE_SIGNED_OUT.to_string());
        }
        if !facts.calendar_write {
            return Err(WRITE_NOT_ALLOWED.to_string());
        }
        Ok((secret, inner.account))
    }

    /// The calendar and the event `key` names, when Tickpane may change it:
    /// worked out here from what was read, never taken from the page.
    fn changeable(&self, key: &str) -> Result<(String, StoredEvent), String> {
        let inner = self.lock();
        let (calendar_id, event) = held(&inner, key).ok_or_else(|| NOT_THERE.to_string())?;
        if !(writable(&inner, &calendar_id) && wire::may_change(&event)) {
            return Err(NOT_YOURS.to_string());
        }
        Ok((calendar_id, event))
    }

    /// Puts the event Google answered a write with into its calendar's
    /// events, saves the cache and tells the pages; returns the event as the
    /// pages show it. Nothing is kept when the account changed meanwhile.
    fn took<R: Runtime>(&self, app: &AppHandle<R>, account: u64, calendar_id: &str, answer: &Value, what: &str) -> Result<CalendarEvent, String> {
        let Some(event) = wire::stored_event(answer) else {
            not_done(what, "its answer could not be read");
            // It may well have gone through: the next read shows it.
            return Err(self.read_soon(ANSWER_UNREADABLE.to_string()));
        };
        let change = wire::event_change(answer, Window::around(now_ms()));
        let (shown, to_save) = {
            let mut inner = self.lock();
            if inner.account != account {
                return Err(SIGN_IN_FIRST.to_string());
            }
            let writable = writable(&inner, calendar_id);
            let changed = match change {
                // An event outside the window is not kept, as a read would not keep it.
                Some(change) if inner.chosen.iter().any(|id| id == calendar_id) => {
                    let per = inner.cache.per_calendar.entry(calendar_id.to_string()).or_default();
                    wire::merge_events(&mut per.events, vec![change])
                }
                _ => false,
            };
            let calendar = inner.cache.calendars.iter().find(|calendar| calendar.id == calendar_id);
            (wire::shown(calendar_id, calendar, writable, &event), changed.then(|| inner.cache.clone()))
        };
        if let Some(cache) = to_save {
            self.write_file(account, &cache);
        }
        self.publish(app);
        noted(what);
        Ok(shown)
    }

    /// An event deleted, or one Google says is not there, leaves its
    /// calendar's events. `false` when the account changed meanwhile: then
    /// nothing is touched.
    fn forget_event<R: Runtime>(&self, app: &AppHandle<R>, account: u64, calendar_id: &str, event_id: &str) -> bool {
        let to_save = {
            let mut inner = self.lock();
            if inner.account != account {
                return false;
            }
            let changed = inner.cache.per_calendar.get_mut(calendar_id).is_some_and(|per| wire::merge_events(&mut per.events, vec![EventChange::Remove(event_id.to_string())]));
            changed.then(|| inner.cache.clone())
        };
        if let Some(cache) = to_save {
            self.write_file(account, &cache);
        }
        self.publish(app);
        true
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
                    // A failure stays on show while it is tried again.
                    if inner.phase == Phase::Ok {
                        inner.phase = Phase::Syncing;
                    }
                    (Some(plan_of(&inner, secret, now, self.timings.full_every_ms, local_day)), false)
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
        let mode = if plan.forced || plan.calendars.iter().any(|(_, token)| token.is_none()) { "full" } else { "incremental" };
        match self.read(&plan, now).await {
            Ok(true) => {
                let events: usize = self.lock().cache.per_calendar.values().map(|per| per.events.len()).sum();
                diagnostics::info("calendar", &format!("read ok ({mode}) in {} ms: {events} event(s) in {} calendar(s)", began.elapsed().as_millis(), plan.calendars.len()));
                self.publish(app);
                self.timings.changes_every
            }
            // Calendars were chosen, or the account changed, meanwhile: read for them next.
            Ok(false) => Duration::from_secs(1),
            Err(error) => {
                diagnostics::warn("calendar", &format!("read failed ({mode}) after {} ms: {}", began.elapsed().as_millis(), error_word(&error)));
                self.failed(app, &plan, error)
            }
        }
    }

    /// Reads what `plan` says and folds it in. `false` when it is for an
    /// earlier choice or account, and was dropped.
    async fn read(&self, plan: &Plan, now: u64) -> Result<bool, ApiError> {
        let window = Window::around(now);
        let before = self.lock().cache.clone();
        if plan.list {
            self.read_list(&plan.secret, plan.account).await?;
        }
        let mut results = Vec::with_capacity(plan.calendars.len());
        for (id, token) in &plan.calendars {
            let read = wire::read_events(&self.auth, &plan.secret, id, token.as_deref(), window).await?;
            results.push((id.clone(), read));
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
                    EventsRead::Full { events, sync_token } => {
                        inner.gone.remove(&id);
                        inner.cache.per_calendar.insert(id, PerCalendar { sync_token, full_at: now, events });
                    }
                    EventsRead::Changes { changes, sync_token } => {
                        let per = inner.cache.per_calendar.entry(id).or_default();
                        wire::merge_events(&mut per.events, changes);
                        per.sync_token = sync_token;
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
            self.write_file(plan.account, &cache);
        }
        Ok(true)
    }

    /// Reads the calendar list (what changed, when there is a sync token) into the cache.
    async fn read_list(&self, secret: &str, account: u64) -> Result<(), ApiError> {
        let _one = self.listing.lock().await;
        let token = self.lock().cache.list_sync_token.clone();
        let answer = wire::read_list(&self.auth, secret, token.as_deref()).await?;
        let mut inner = self.lock();
        if inner.account == account {
            inner.cache.list_sync_token = answer.sync_token.clone();
            answer.apply(&mut inner.cache.calendars);
            inner.listed = true;
        }
        Ok(())
    }

    /// A read failed: what the pages are told, and how long until the next try.
    fn failed<R: Runtime>(&self, app: &AppHandle<R>, plan: &Plan, error: ApiError) -> Duration {
        let wait = {
            let mut inner = self.lock();
            if inner.generation != plan.generation {
                return Duration::from_secs(1);
            }
            // Nothing of the account in the log: no calendar, no event, no message from Google.
            eprintln!("google calendar: the events could not be read ({})", kind_of(&error));
            inner.failures += 1;
            let backoff = self.timings.backoff[(inner.failures as usize - 1).min(self.timings.backoff.len() - 1)];
            inner.message = Some(describe(&error));
            match error {
                ApiError::Unauthorized => {
                    inner.phase = Phase::SignedOut;
                    self.timings.idle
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

    fn write_file(&self, account: u64, cache: &Cache) {
        let _file = self.file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // Not after a sign-out has removed it.
        if self.lock().account != account {
            return;
        }
        if let Err(error) = save_cache(&self.cache_path, cache) {
            eprintln!("calendar: could not save the calendar cache ({error})");
        }
    }

    fn forget_file(&self) {
        let _file = self.file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Err(error) = forget_cache(&self.cache_path) {
            eprintln!("calendar: could not delete the calendar cache ({error})");
        }
    }
}

/// Starts the loop: read, wait for the timer or a wake-up, again.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let engine = app.state::<CalendarEngine>();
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
mod tests {
    use std::sync::Mutex as StdMutex;

    use serde_json::{json, Value};
    use tauri::test::{mock_app, MockRuntime};
    use tauri::{App, Listener};

    use super::*;
    use crate::credentials::MemoryStore;
    use crate::google::calendar::CalendarProvider;
    use crate::google::http::script::{self, Script, BASE, QUICK};
    use crate::google::http::{query_value, Method, Reply, Request, Transport};
    use crate::google::{testing, GoogleUrls, TASKS_SCOPE};
    use crate::source::model::format_instant;
    use crate::source::Fut;

    const ME: &str = "me@example.com";
    const WORK: &str = "work@example.com";
    const LIST: &str = "/calendar/v3/users/me/calendarList";
    const ME_EVENTS: &str = "/calendar/v3/calendars/me%40example.com/events";
    const WORK_EVENTS: &str = "/calendar/v3/calendars/work%40example.com/events";
    const HOUR: u64 = 60 * 60 * 1000;

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    struct Rig {
        app: App<MockRuntime>,
        script: Arc<Script>,
        auth: Arc<GoogleAuth>,
        dir: PathBuf,
        heard: Arc<StdMutex<Vec<Value>>>,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    impl Rig {
        fn engine(&self) -> &CalendarEngine {
            self.app.state::<CalendarEngine>().inner()
        }

        fn handle(&self) -> &AppHandle<MockRuntime> {
            self.app.handle()
        }

        fn cycle(&self) -> Duration {
            run(self.engine().cycle(self.handle()))
        }

        fn data(&self) -> CalendarData {
            self.engine().data()
        }

        fn titles(&self) -> Vec<String> {
            self.data().events.iter().map(|event| event.title.clone()).collect()
        }

        /// The calendar requests so far, as "Get /path?query".
        fn requests(&self) -> Vec<String> {
            self.script.paths().into_iter().filter(|path| path.contains("/calendar/v3/")).collect()
        }

        fn asked(&self, path: &str) -> usize {
            self.requests().iter().filter(|each| each.starts_with(&format!("Get {path}?"))).count()
        }

        fn heard(&self) -> Vec<Value> {
            self.heard.lock().unwrap().clone()
        }

        /// Waits until `done` holds, five seconds at most: another thread tells the pages.
        fn until(&self, what: &str, done: impl Fn() -> bool) {
            let began = Instant::now();
            while !done() {
                assert!(began.elapsed() < Duration::from_secs(5), "waited in vain: {what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn cache_file(&self) -> PathBuf {
            self.dir.join(CACHE_FILE)
        }

        fn written(&self) -> Value {
            serde_json::from_str(&fs::read_to_string(self.cache_file()).unwrap()).unwrap()
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tickpane-calendar-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An engine with `chosen` calendars, signed in with `scope` (none: not signed in).
    fn rigged(name: &str, script: Script, scope: Option<&str>, chosen: &[&str]) -> Rig {
        rig_in(folder(name), Arc::new(script), scope, chosen)
    }

    fn rig_in(dir: PathBuf, script: Arc<Script>, scope: Option<&str>, chosen: &[&str]) -> Rig {
        let store: Arc<MemoryStore> = testing::store(scope.map(|scope| ("refresh-1", scope)));
        let auth = testing::auth(&store, &script);
        let chosen = chosen.iter().map(|id| id.to_string()).collect();
        let app = mock_app();
        app.manage(CalendarEngine::with_timings(auth.clone(), &dir, chosen, Timings::default()));
        let heard: Arc<StdMutex<Vec<Value>>> = Arc::default();
        let sink = heard.clone();
        app.listen_any(EVENTS_EVENT, move |event| sink.lock().unwrap().push(serde_json::from_str(event.payload()).unwrap_or(Value::Null)));
        Rig { app, script, auth, dir, heard }
    }

    fn event(id: &str, title: &str, start: u64) -> Value {
        json!({
            "id": id, "status": "confirmed", "summary": title,
            "start": { "dateTime": format_instant(start) }, "end": { "dateTime": format_instant(start + HOUR) },
            "iCalUID": format!("{id}@example.com"), "htmlLink": format!("https://www.google.com/calendar/event?eid={id}")
        })
    }

    /// The same event on two calendars.
    fn shared(id: &str, start: u64) -> Value {
        let mut event = event(id, "Quarterly planning", start);
        event["iCalUID"] = json!("quarterly@example.com");
        event
    }

    fn page(items: Vec<Value>, token: &str) -> Reply {
        script::ok(json!({ "items": items, "nextSyncToken": token }))
    }

    fn list() -> Reply {
        script::ok(json!({
            "items": [
                { "id": WORK, "summary": "Work", "backgroundColor": "#f83a22", "accessRole": "owner" },
                { "id": ME, "summary": "Personal", "backgroundColor": "#9fe1e7", "primary": true, "accessRole": "owner" }
            ],
            "nextSyncToken": "list-1"
        }))
    }

    /// The hour now began, so that the events of a test stay well inside the window.
    fn now() -> u64 {
        now_ms() / HOUR * HOUR
    }

    fn off() -> CalendarData {
        CalendarData { events: Vec::new(), state: CalendarState::Off, message: None, synced_at: None }
    }

    #[test]
    fn it_is_off_and_asks_nothing_without_calendar_a_sign_in_or_a_chosen_calendar() {
        let every = testing::every_scope();
        for (name, scope, chosen) in [("tasks-only", Some(TASKS_SCOPE), &[ME][..]), ("nobody", None, &[ME][..]), ("none-chosen", Some(every.as_str()), &[][..])] {
            let rig = rigged(name, Script::new(), scope, chosen);
            assert_eq!(rig.cycle(), Timings::default().idle, "{name}");
            assert_eq!(rig.data(), off(), "{name}");
            assert!(rig.script.sent().is_empty(), "{name}");
            assert_eq!(rig.heard(), [json!({ "events": [], "state": "off", "message": null, "syncedAt": null })], "{name}");
            assert_eq!(rig.engine().event_link(&format!("{ME}|x")).unwrap_err(), NOT_THERE);
        }
    }

    #[test]
    fn a_full_read_then_changes_and_the_cache_shows_at_the_next_start() {
        let now = now();
        let script = Arc::new(
            Script::new()
                .on(Method::Post, "/token", vec![script::access("access-1")])
                .on(Method::Get, LIST, vec![list()])
                .on(
                    Method::Get,
                    ME_EVENTS,
                    vec![
                        page(vec![event("m1", "Dentist", now + 2 * HOUR), shared("qm", now + 26 * HOUR)], "me-1"),
                        page(vec![event("m1", "Dentist, moved", now + 3 * HOUR), json!({ "id": "qm", "status": "cancelled" })], "me-2"),
                    ],
                )
                .on(Method::Get, WORK_EVENTS, vec![page(vec![shared("qw", now + 26 * HOUR), event("w1", "Stand-up", now + 4 * HOUR)], "work-1"), page(vec![], "work-2")]),
        );
        let every = testing::every_scope();
        let rig = rig_in(folder("full-then-changes"), script, Some(&every), &[WORK, ME]);
        // Before any read: nothing yet, and reading.
        assert_eq!(rig.data().state, CalendarState::Syncing);

        assert_eq!(rig.cycle(), Duration::from_secs(5 * 60));
        let data = rig.data();
        assert_eq!(data.state, CalendarState::Ok);
        assert!(data.message.is_none() && data.synced_at.is_some());
        // Quarterly planning once, the primary calendar's copy, though Work was chosen first.
        assert_eq!(rig.titles(), ["Dentist", "Stand-up", "Quarterly planning"]);
        let quarterly = &data.events[2];
        assert_eq!((quarterly.key.as_str(), quarterly.calendar_name.as_str(), quarterly.color.as_deref()), ("me@example.com|qm", "Personal", Some("#9fe1e7")));
        let requests = rig.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0], format!("Get {LIST}?minAccessRole=reader&maxResults=250"));
        for (request, path) in requests[1..].iter().zip([WORK_EVENTS, ME_EVENTS]) {
            assert!(request.starts_with(&format!("Get {path}?singleEvents=true&timeMin=")), "{request}");
            assert!(request.contains("&timeMax=") && request.ends_with("&maxResults=250") && !request.contains("syncToken"), "{request}");
        }

        // The cache, as the contract has it.
        let written = rig.written();
        assert_eq!(written["version"], 2);
        assert_eq!(written["listSyncToken"], "list-1");
        assert_eq!(written["calendars"].as_array().unwrap().len(), 2);
        assert_eq!(written["perCalendar"][ME]["syncToken"], "me-1");
        assert_eq!(written["perCalendar"][WORK]["syncToken"], "work-1");
        assert!(written["perCalendar"][ME]["fullAt"].as_u64().unwrap() >= now);
        assert_eq!(written["perCalendar"][ME]["events"].as_array().unwrap().len(), 2);
        assert!(written["syncedAt"].is_u64());

        // Then only what changed, by each calendar's sync token, without the list.
        assert_eq!(rig.cycle(), Duration::from_secs(5 * 60));
        let requests = rig.requests();
        assert_eq!(
            requests[3..],
            [format!("Get {WORK_EVENTS}?singleEvents=true&syncToken=work-1&maxResults=250"), format!("Get {ME_EVENTS}?singleEvents=true&syncToken=me-1&maxResults=250")]
        );
        // Moved, and the primary's copy cancelled: Work's copy shows now.
        assert_eq!(rig.titles(), ["Dentist, moved", "Stand-up", "Quarterly planning"]);
        assert_eq!(rig.data().events[2].key, "work@example.com|qw");
        assert_eq!(rig.written()["perCalendar"][ME]["syncToken"], "me-2");

        // The pages heard each change once, the last being what they show.
        let heard = rig.heard();
        assert_eq!(heard.iter().map(|each| each["state"].as_str().unwrap()).collect::<Vec<_>>(), ["syncing", "ok", "syncing", "ok"]);
        assert_eq!(heard.last().unwrap(), &serde_json::to_value(rig.data()).unwrap());

        // A new start shows what was read, before reading anything.
        let again = rig_in(rig.dir.clone(), Arc::new(Script::new()), Some(&every), &[WORK, ME]);
        assert_eq!(again.data().state, CalendarState::Syncing);
        assert_eq!(again.titles(), ["Dentist, moved", "Stand-up", "Quarterly planning"]);
        assert!(again.data().synced_at.is_some());
    }

    #[test]
    fn a_refused_sync_token_reads_everything_and_a_missing_calendar_is_said() {
        let now = now();
        let script = Script::new()
            .on(Method::Post, "/token", vec![script::access("a")])
            .on(Method::Get, LIST, vec![list()])
            .on(
                Method::Get,
                ME_EVENTS,
                vec![
                    page(vec![event("m1", "Dentist", now + 2 * HOUR)], "me-1"),
                    script::error(410, "fullSyncRequired", "Sync token is no longer valid, a full sync is required."),
                    page(vec![event("m1", "Dentist", now + 2 * HOUR), event("m2", "Lunch", now + 5 * HOUR)], "me-2"),
                ],
            )
            .on(Method::Get, WORK_EVENTS, vec![page(vec![event("w1", "Stand-up", now + 4 * HOUR)], "work-1"), script::error(404, "notFound", "Not Found")]);
        let rig = rigged("gone", script, Some(&testing::every_scope()), &[ME, WORK]);
        rig.cycle();
        assert_eq!(rig.titles(), ["Dentist", "Stand-up"]);

        rig.cycle();
        let data = rig.data();
        assert_eq!((data.state, data.message.as_deref()), (CalendarState::Error, Some(GONE)));
        // My calendar was read again in full after the 410; Work's events went with it.
        assert_eq!(rig.titles(), ["Dentist", "Lunch"]);
        let mine: Vec<String> = rig.requests().into_iter().filter(|each| each.contains(ME_EVENTS)).collect();
        assert!(mine[1].contains("syncToken=me-1") && mine[2].contains("timeMin="), "{mine:?}");
        assert_eq!(rig.asked(WORK_EVENTS), 2);

        // Not asked again within the hour…
        rig.cycle();
        assert_eq!(rig.asked(WORK_EVENTS), 2);
        assert_eq!(rig.data().state, CalendarState::Error);
        // …but when calendars are chosen, all of them are read in full.
        rig.engine().choose(rig.handle(), vec![ME.to_string(), WORK.to_string()]);
        rig.cycle();
        assert_eq!(rig.asked(WORK_EVENTS), 3);
        assert!(rig.requests().last().unwrap().contains("timeMin="));
        // Choosing only the calendars that are there puts it right.
        rig.engine().choose(rig.handle(), vec![ME.to_string()]);
        rig.cycle();
        let data = rig.data();
        assert_eq!((data.state, data.message), (CalendarState::Ok, None));
        assert_eq!(rig.titles(), ["Dentist", "Lunch"]);
        assert!(rig.written()["perCalendar"].get(WORK).is_none());
    }

    #[test]
    fn failures_back_off_keep_the_events_and_say_why() {
        let now = now();
        let script = Script::new()
            .on(Method::Post, "/token", vec![script::access("a")])
            .on(Method::Get, LIST, vec![list()])
            .on_results(Method::Get, ME_EVENTS, vec![Ok(page(vec![event("m1", "Dentist", now + 2 * HOUR)], "me-1")), Err("no connection".to_string())]);
        let rig = rigged("offline", script, Some(&testing::every_scope()), &[ME]);
        rig.cycle();
        assert_eq!(rig.cycle(), Duration::from_secs(30));
        let data = rig.data();
        assert_eq!((data.state, data.message.as_deref()), (CalendarState::Offline, Some("Could not reach Google Calendar: no connection.")));
        assert_eq!(rig.titles(), ["Dentist"]);
        assert_eq!(rig.cycle(), Duration::from_secs(60));
        assert_eq!(rig.cycle(), Duration::from_secs(120));
        assert_eq!(rig.cycle(), Duration::from_secs(300));
        assert_eq!(rig.cycle(), Duration::from_secs(300));
        // A failure stays on show while it is tried again: no "syncing" in between.
        let states: Vec<String> = rig.heard().iter().map(|each| each["state"].as_str().unwrap().to_string()).collect();
        assert_eq!(states, ["syncing", "ok", "syncing", "offline"]);

        // Something to change in Settings is said as it is.
        let script = Script::new()
            .on(Method::Post, "/token", vec![script::access("a")])
            .on(Method::Get, LIST, vec![script::error(403, "insufficientPermissions", "Insufficient Permission")]);
        let setup = rigged("setup", script, Some(&testing::every_scope()), &[ME]);
        assert_eq!(setup.cycle(), Duration::from_secs(30));
        let data = setup.data();
        assert_eq!(data.state, CalendarState::Error);
        assert_eq!(data.message.as_deref(), Some("Google Calendar was not allowed when you signed in. Sign in with Google again and leave Calendar ticked."));
    }

    #[test]
    fn a_refused_sign_in_stops_the_reads_until_the_next_sign_in() {
        let now = now();
        // A 401 even with a fresh access token.
        let script = Script::new()
            .on(Method::Post, "/token", vec![script::access("a"), script::access("b"), script::access("c")])
            .on(Method::Get, LIST, vec![list()])
            .on(
                Method::Get,
                ME_EVENTS,
                vec![
                    script::error(401, "authError", "Invalid Credentials"),
                    script::error(401, "authError", "Invalid Credentials"),
                    page(vec![event("m1", "Dentist", now + 2 * HOUR)], "me-1"),
                ],
            );
        let rig = rigged("unauthorized", script, Some(&testing::every_scope()), &[ME]);
        assert_eq!(rig.cycle(), Timings::default().idle);
        let data = rig.data();
        assert_eq!((data.state, data.message.as_deref()), (CalendarState::SignedOut, Some(GOOGLE_SIGNED_OUT)));
        let asked = rig.requests().len();
        assert_eq!(rig.cycle(), Timings::default().idle);
        assert_eq!(rig.requests().len(), asked, "nothing is asked until the next sign-in");
        rig.engine().signed_in(rig.handle());
        assert_eq!(rig.data().state, CalendarState::Syncing);
        rig.cycle();
        assert_eq!((rig.data().state, rig.titles()), (CalendarState::Ok, vec!["Dentist".to_string()]));

        // Google refusing the refresh token signs Google out: the events read stay on show.
        let script = Script::new()
            .on(Method::Post, "/token", vec![script::access("a"), script::oauth(400, "invalid_grant")])
            .on(Method::Get, LIST, vec![list()])
            .on(Method::Get, ME_EVENTS, vec![page(vec![event("m1", "Dentist", now + 2 * HOUR)], "me-1")]);
        let refused = rigged("invalid-grant", script, Some(&testing::every_scope()), &[ME]);
        refused.cycle();
        refused.auth.forget_access(&refused.auth.sign_in_secret().unwrap());
        assert_eq!(refused.cycle(), Timings::default().idle);
        let data = refused.data();
        assert_eq!((data.state, data.message.as_deref()), (CalendarState::SignedOut, Some(GOOGLE_SIGNED_OUT)));
        assert_eq!(refused.titles(), ["Dentist"]);
        let asked = refused.script.sent().len();
        refused.cycle();
        assert_eq!(refused.script.sent().len(), asked);
        assert_eq!(run(refused.engine().calendars(refused.handle())).unwrap_err(), GOOGLE_SIGNED_OUT);
    }

    #[test]
    fn signing_out_clears_the_events_and_the_cache_and_a_late_read_writes_nothing() {
        let now = now();
        let script = Script::new()
            .on(Method::Post, "/token", vec![script::access("a")])
            .on(Method::Get, LIST, vec![list()])
            .on(Method::Get, ME_EVENTS, vec![page(vec![event("m1", "Dentist", now + 2 * HOUR)], "me-1")]);
        let rig = rigged("sign-out", script, Some(&testing::every_scope()), &[ME]);
        rig.cycle();
        assert!(rig.cache_file().exists());
        let (account, cache) = {
            let inner = rig.engine().lock();
            (inner.account, inner.cache.clone())
        };

        rig.auth.sign_out_local().unwrap();
        rig.engine().signed_out(rig.handle());
        assert!(!rig.cache_file().exists());
        assert_eq!(rig.data(), off());
        rig.until("the pages to be told", || rig.heard().last().unwrap()["state"] == "off");
        assert!(rig.engine().lock().cache.is_empty());
        // What a read begun before the sign-out would write is dropped.
        rig.engine().write_file(account, &cache);
        assert!(!rig.cache_file().exists());
        // The chosen calendars stay for the next sign-in.
        assert_eq!(rig.engine().lock().chosen, [ME]);
        assert_eq!(rig.cycle(), Timings::default().idle);
    }

    #[test]
    fn what_changes_on_the_main_thread_is_told_to_the_pages_from_another() {
        let rig = rigged("told-from", Script::new(), Some(&testing::every_scope()), &[ME]);
        // Which threads tell the pages: a listener runs in the one that sends.
        let told: Arc<StdMutex<Vec<std::thread::ThreadId>>> = Arc::default();
        let sink = told.clone();
        rig.app.listen_any(EVENTS_EVENT, move |_| sink.lock().unwrap().push(std::thread::current().id()));
        let (engine, app) = (rig.engine(), rig.handle());
        let changes: [(&str, &dyn Fn()); 3] = [
            ("calendars chosen", &|| engine.choose(app, vec![ME.to_string(), WORK.to_string()])),
            ("signed in", &|| engine.signed_in(app)),
            ("signed out", &|| {
                rig.auth.sign_out_local().unwrap();
                engine.signed_out(app);
            }),
        ];
        for (what, change) in changes {
            // Whatever they heard last, there is something to tell.
            engine.lock().sent = None;
            told.lock().unwrap().clear();
            change();
            rig.until(what, || !told.lock().unwrap().is_empty());
            assert_ne!(told.lock().unwrap()[0], std::thread::current().id(), "{what}");
        }
        rig.until("the pages to have it as it is", || rig.heard().last() == Some(&serde_json::to_value(rig.data()).unwrap()));
    }

    #[test]
    fn a_sign_in_without_calendar_has_no_use_for_an_old_cache() {
        let dir = folder("old-cache");
        let mut cache = Cache::empty();
        cache.per_calendar.insert(ME.to_string(), PerCalendar { sync_token: Some("t".into()), full_at: 1, events: Vec::new() });
        cache.synced_at = Some(1);
        save_cache(&dir.join(CACHE_FILE), &cache).unwrap();
        assert_eq!(load_cache(&dir.join(CACHE_FILE)), cache);
        let rig = rig_in(dir, Arc::new(Script::new()), Some(TASKS_SCOPE), &[ME]);
        rig.cycle();
        assert!(!rig.cache_file().exists());
        assert!(rig.script.sent().is_empty());

        // A cache of another version (the one before milestone 15), or unreadable, is not used.
        let dir = folder("odd-cache");
        fs::write(dir.join(CACHE_FILE), r#"{"version":1,"calendars":[],"perCalendar":{}}"#).unwrap();
        assert!(load_cache(&dir.join(CACHE_FILE)).is_empty());
        fs::write(dir.join(CACHE_FILE), "not json").unwrap();
        assert_eq!(load_cache(&dir.join(CACHE_FILE)), Cache::empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refresh_asks_for_a_read_at_most_every_30_seconds() {
        let script = Script::new().on(Method::Post, "/token", vec![script::access("a")]).on(Method::Get, LIST, vec![list()]).on(Method::Get, ME_EVENTS, vec![page(vec![], "me-1")]);
        let rig = rigged("refresh", script, Some(&testing::every_scope()), &[ME]);
        assert!(rig.engine().refresh());
        rig.cycle();
        assert!(!rig.engine().refresh());
        if let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(31)) {
            rig.engine().lock().read_started = Some(long_ago);
            assert!(rig.engine().refresh());
        }
    }

    #[test]
    fn an_event_opens_only_at_its_google_calendar_page() {
        let now = now();
        let mut elsewhere = event("m2", "Elsewhere", now + 3 * HOUR);
        elsewhere["htmlLink"] = json!("https://evil.example/calendar/event?eid=m2");
        let script = Script::new()
            .on(Method::Post, "/token", vec![script::access("a")])
            .on(Method::Get, LIST, vec![list()])
            .on(Method::Get, ME_EVENTS, vec![page(vec![event("m1", "Dentist", now + 2 * HOUR), elsewhere], "me-1")]);
        let rig = rigged("links", script, Some(&testing::every_scope()), &[ME]);
        rig.cycle();
        let data = rig.data();
        assert!(data.events[0].has_link && !data.events[1].has_link);
        assert_eq!(rig.engine().event_link("me@example.com|m1").unwrap(), "https://www.google.com/calendar/event?eid=m1");
        assert_eq!(rig.engine().event_link("me@example.com|m2").unwrap_err(), NO_LINK);
        assert_eq!(rig.engine().event_link("me@example.com|m3").unwrap_err(), NOT_THERE);
        assert_eq!(rig.engine().event_link("work@example.com|m1").unwrap_err(), NOT_THERE);
        assert_eq!(rig.engine().event_link("m1").unwrap_err(), NOT_THERE);
        // A link changed in the cache by hand is checked again.
        rig.engine().lock().cache.per_calendar.get_mut(ME).unwrap().events[0].link = Some("https://evil.example/".into());
        assert_eq!(rig.engine().event_link("me@example.com|m1").unwrap_err(), NO_LINK);
    }

    #[test]
    fn settings_reads_the_list_now_and_is_told_what_stands_in_the_way() {
        let script = Script::new().on(Method::Post, "/token", vec![script::access("a")]).on(
            Method::Get,
            LIST,
            vec![list(), script::ok(json!({ "items": [{ "id": WORK, "summary": "Office", "backgroundColor": "#f83a22" }], "nextSyncToken": "list-2" }))],
        );
        let rig = rigged("settings", script, Some(&testing::every_scope()), &[ME]);
        let infos = run(rig.engine().calendars(rig.handle())).unwrap();
        assert_eq!(
            serde_json::to_value(&infos).unwrap(),
            json!([
                { "id": WORK, "name": "Work", "color": "#f83a22", "primary": false, "chosen": false, "writable": false },
                { "id": ME, "name": "Personal", "color": "#9fe1e7", "primary": true, "chosen": true, "writable": false }
            ])
        );
        let infos = run(rig.engine().calendars(rig.handle())).unwrap();
        assert_eq!(infos[0].name, "Office");
        assert_eq!(rig.requests()[1], format!("Get {LIST}?syncToken=list-1&maxResults=250"));
        assert_eq!(rig.written()["listSyncToken"], "list-2");

        let tasks_only = rigged("settings-no-calendar", Script::new(), Some(TASKS_SCOPE), &[ME]);
        assert_eq!(
            run(tasks_only.engine().calendars(tasks_only.handle())).unwrap_err(),
            "Google Calendar was not allowed when you signed in. Sign in with Google again and leave Calendar ticked."
        );
        let nobody = rigged("settings-nobody", Script::new(), None, &[ME]);
        assert_eq!(run(nobody.engine().calendars(nobody.handle())).unwrap_err(), SIGN_IN_FIRST);
        assert!(nobody.script.sent().is_empty() && tasks_only.script.sent().is_empty());
    }

    #[test]
    fn a_full_read_comes_every_hour_on_a_new_day_and_without_a_token() {
        let day_of = |ms: u64| Some((ms / (24 * HOUR)) as i64);
        let fresh = PerCalendar { sync_token: Some("t".into()), full_at: 10 * HOUR, events: Vec::new() };
        assert!(!full_due(Some(&fresh), 10 * HOUR + 59 * 60 * 1000, HOUR, day_of));
        assert!(full_due(Some(&fresh), 11 * HOUR, HOUR, day_of));
        assert!(full_due(None, 10 * HOUR, HOUR, day_of));
        assert!(full_due(Some(&PerCalendar { sync_token: None, ..fresh.clone() }), 10 * HOUR, HOUR, day_of));
        // The clock went back.
        assert!(full_due(Some(&fresh), 9 * HOUR, HOUR, day_of));
        // Midnight passed (by the PC's date), though less than an hour ago.
        let late = PerCalendar { full_at: 24 * HOUR - 10 * 60 * 1000, ..fresh.clone() };
        assert!(full_due(Some(&late), 24 * HOUR + 60 * 1000, HOUR, day_of));
        assert!(!full_due(Some(&late), 24 * HOUR - 60 * 1000, HOUR, day_of));
        // The PC's own date is read, within a day of UTC's.
        let today = local_day(now_ms()).unwrap();
        assert!((today - (now_ms() / (24 * HOUR)) as i64).abs() <= 1);

        // A plan: a forced one reads everything and the list; a gone calendar waits for the hour.
        let inner = |full_wanted: bool| Inner {
            chosen: vec![ME.to_string(), WORK.to_string()],
            cache: Cache { per_calendar: [(ME.to_string(), fresh.clone())].into_iter().collect(), ..Cache::empty() },
            phase: Phase::Ok,
            message: None,
            failures: 0,
            full_wanted,
            listed: true,
            account: 0,
            generation: 0,
            gone: [(WORK.to_string(), 10 * HOUR)].into_iter().collect(),
            read_started: None,
            sent: None,
        };
        let plan = plan_of(&inner(false), "s".into(), 10 * HOUR + 60 * 1000, HOUR, day_of);
        assert_eq!(plan.calendars, [(ME.to_string(), Some("t".to_string()))]);
        assert!(!plan.list && !plan.forced);
        let plan = plan_of(&inner(true), "s".into(), 10 * HOUR + 60 * 1000, HOUR, day_of);
        assert_eq!(plan.calendars, [(ME.to_string(), None), (WORK.to_string(), None)]);
        assert!(plan.list && plan.forced);
        let plan = plan_of(&inner(false), "s".into(), 11 * HOUR + 60 * 1000, HOUR, day_of);
        assert_eq!(plan.calendars, [(ME.to_string(), None), (WORK.to_string(), None)]);
        assert!(plan.list);
    }

    // ------------------------------------------------------------ writing events

    const TEAM: &str = "team@group.calendar.google.com";
    const TEAM_EVENTS: &str = "/calendar/v3/calendars/team%40group.calendar.google.com/events";

    /// Personal (primary), Work (the user's own: its data is theirs) and Team
    /// (owner access to a colleague's calendar: not the user's).
    fn owned_list() -> Reply {
        script::ok(json!({
            "items": [
                { "id": WORK, "summary": "Work", "backgroundColor": "#f83a22", "accessRole": "owner", "dataOwner": ME },
                { "id": ME, "summary": "Personal", "backgroundColor": "#9fe1e7", "primary": true, "accessRole": "owner" },
                { "id": TEAM, "summary": "Team", "accessRole": "owner", "dataOwner": "colleague@example.com" }
            ],
            "nextSyncToken": "list-1"
        }))
    }

    /// An event the user organizes, without guests, with the etag `"<id>-1"`.
    fn own(id: &str, title: &str, start: u64) -> Value {
        let mut event = event(id, title, start);
        event["organizer"] = json!({ "email": ME, "self": true });
        event["etag"] = json!(format!("\"{id}-1\""));
        event
    }

    /// The same, with another etag: as Google answers a change of it.
    fn tagged(mut event: Value, etag: &str) -> Value {
        event["etag"] = json!(etag);
        event
    }

    /// An occurrence of the user's own weekly series `s`.
    fn occurrence(id: &str, start: u64) -> Value {
        let mut event = own(id, "Weekly review", start);
        event["recurringEventId"] = json!("s");
        event
    }

    /// The reads of the three calendars: on Personal an own event, one with a
    /// guest and two occurrences; on Work an own event; on Team an event the
    /// user organized on a calendar that is not theirs.
    fn reads(now: u64) -> Script {
        let mut guest = own("m2", "Design sync", now + 3 * HOUR);
        guest["attendees"] = json!([{ "email": ME, "self": true, "organizer": true }, { "email": "alex@example.com", "responseStatus": "needsAction" }]);
        Script::new()
            .on(Method::Post, "/token", vec![script::access("a")])
            .on(Method::Get, LIST, vec![owned_list()])
            .on(Method::Get, ME_EVENTS, vec![page(vec![own("m1", "Dentist", now + 2 * HOUR), guest, occurrence("s_1", now + 5 * HOUR), occurrence("s_2", now + 29 * HOUR)], "me-1")])
            .on(Method::Get, WORK_EVENTS, vec![page(vec![own("w1", "Stand-up", now + 4 * HOUR)], "work-1")])
            .on(Method::Get, TEAM_EVENTS, vec![page(vec![own("t1", "Retro", now + 6 * HOUR)], "team-1")])
    }

    /// Signed in with the write permission, the three calendars chosen and read once.
    fn writing(name: &str, script: Script) -> Rig {
        let rig = rigged(name, script, Some(&testing::write_scope()), &[ME, WORK, TEAM]);
        rig.cycle();
        rig
    }

    fn at(ms: u64) -> EventTime {
        EventTime { date: None, date_time: Some(format_instant(ms)), time_zone: None }
    }

    fn day(date: &str) -> EventTime {
        EventTime { date: Some(date.to_string()), date_time: None, time_zone: None }
    }

    fn renamed(title: &str) -> EventEdit {
        EventEdit { title: Some(title.to_string()), start: None, end: None }
    }

    fn moved(start: EventTime, end: EventTime) -> EventEdit {
        EventEdit { title: None, start: Some(start), end: Some(end) }
    }

    fn new(calendar: &str, title: &str, start: EventTime, end: EventTime) -> NewEvent {
        NewEvent { calendar_id: calendar.to_string(), title: title.to_string(), start, end }
    }

    impl Rig {
        fn add(&self, event: NewEvent) -> Result<CalendarEvent, String> {
            run(self.engine().add_event(self.handle(), event))
        }

        fn change(&self, key: &str, edit: EventEdit) -> Result<CalendarEvent, String> {
            run(self.engine().change_event(self.handle(), key, edit))
        }

        fn delete(&self, key: &str) -> Result<(), String> {
            run(self.engine().delete_event(self.handle(), key))
        }

        /// The writes sent so far: "Method /path?query" and the body.
        fn writes(&self) -> Vec<(String, Option<Value>)> {
            self.script.sent().into_iter().filter(|sent| sent.method != Method::Get && sent.path != "/token").map(|sent| (format!("{:?} {}", sent.method, sent.path), sent.json)).collect()
        }

        fn keys(&self) -> Vec<String> {
            self.data().events.iter().map(|event| event.key.clone()).collect()
        }

        /// The writes sent so far: "Method /path" (without the query) and the `If-Match` they carried.
        fn matched(&self) -> Vec<(String, Option<String>)> {
            self.script
                .sent()
                .into_iter()
                .filter(|sent| sent.method != Method::Get && sent.path != "/token")
                .map(|sent| (format!("{:?} {}", sent.method, sent.path.split('?').next().unwrap_or_default()), sent.if_match))
                .collect()
        }

        /// The event `id` of `calendar` as the engine holds it.
        fn held(&self, calendar: &str, id: &str) -> Option<StoredEvent> {
            self.engine().lock().cache.per_calendar.get(calendar)?.events.iter().find(|event| event.id == id).cloned()
        }

        /// Whether the engine was woken for a read since this was last asked; takes the wake-up.
        fn woken(&self) -> bool {
            run(async { tokio::time::timeout(Duration::from_millis(20), self.engine().wake.notified()).await.is_ok() })
        }

        fn cached(&self, calendar: &str) -> Vec<String> {
            let written = self.written();
            written["perCalendar"][calendar]["events"].as_array().map(|events| events.iter().map(|event| event["id"].as_str().unwrap().to_string()).collect()).unwrap_or_default()
        }
    }

    fn key(calendar: &str, id: &str) -> String {
        format!("{calendar}|{id}")
    }

    #[test]
    fn events_are_editable_only_when_their_own_on_an_owned_calendar_with_the_write_permission() {
        let now = now();
        let rig = writing("editable", reads(now));
        let editable: Vec<(String, bool)> = rig.data().events.iter().map(|event| (event.key.clone(), event.editable)).collect();
        assert_eq!(
            editable,
            [
                (key(ME, "m1"), true),
                (key(ME, "m2"), false),
                (key(WORK, "w1"), true),
                (key(ME, "s_1"), true),
                (key(TEAM, "t1"), false),
                (key(ME, "s_2"), true)
            ]
        );
        let heard = rig.heard();
        let last = heard.last().unwrap();
        assert_eq!((&last["events"][0]["provider"], &last["events"][0]["editable"]), (&json!("google"), &json!(true)));
        assert!(rig.data().events.iter().all(|event| event.provider == CalendarProvider::Google));

        // Signed in without the write permission: nothing is editable.
        let read_only = rigged("editable-read-only", reads(now), Some(&testing::every_scope()), &[ME, WORK, TEAM]);
        read_only.cycle();
        assert!(read_only.data().events.iter().all(|event| !event.editable));
        // Refused by Google: nothing is, until the next sign-in.
        rig.engine().lock().phase = Phase::SignedOut;
        assert!(rig.data().events.iter().all(|event| !event.editable));
    }

    #[test]
    fn every_refusal_comes_before_anything_is_sent() {
        let now = now();
        let rig = writing("refusals", reads(now));
        let asked = rig.script.sent().len();
        let (m1, hour) = (key(ME, "m1"), |hours: u64| at(now + hours * HOUR));
        let today = format_instant(now)[..10].to_string();

        // Only Google's events.
        assert_eq!(rig.change("outlook|AAMkAGI2", renamed("x")).unwrap_err(), ONLY_GOOGLE);
        assert_eq!(rig.delete("outlook|AAMkAGI2").unwrap_err(), ONLY_GOOGLE);
        // Not held, or not the user's own without guests on a calendar they own.
        assert_eq!(rig.change(&key(ME, "unknown"), renamed("x")).unwrap_err(), NOT_THERE);
        // A delete of an event that is not among what was read (gone since, or
        // never one of the calendars shown) has nothing to delete: done, and nothing sent.
        assert_eq!(rig.delete("m1"), Ok(()));
        assert_eq!(rig.delete(&key("holidays@example.com", "m1")), Ok(()));
        assert_eq!(rig.delete(&key(ME, "unknown")), Ok(()));
        assert_eq!(rig.change(&key(ME, "m2"), renamed("x")).unwrap_err(), NOT_YOURS);
        assert_eq!(rig.delete(&key(ME, "m2")).unwrap_err(), NOT_YOURS);
        assert_eq!(rig.change(&key(TEAM, "t1"), renamed("x")).unwrap_err(), NOT_YOURS);
        assert_eq!(rig.delete(&key(TEAM, "t1")).unwrap_err(), NOT_YOURS);
        // What the cache says decides, whatever the page believes.
        rig.engine().lock().cache.per_calendar.get_mut(ME).unwrap().events[0].guests = true;
        assert_eq!(rig.change(&m1, renamed("x")).unwrap_err(), NOT_YOURS);
        rig.engine().lock().cache.per_calendar.get_mut(ME).unwrap().events[0].guests = false;
        // Adding only to the user's own calendars that the widget shows.
        assert_eq!(rig.add(new(TEAM, "x", hour(1), hour(2))).unwrap_err(), NOT_ADDABLE);
        assert_eq!(rig.add(new("other@example.com", "x", hour(1), hour(2))).unwrap_err(), NOT_ADDABLE);
        // A name, of at most 1024 characters.
        assert_eq!(rig.add(new(ME, " \n ", hour(1), hour(2))).unwrap_err(), NO_NAME);
        assert_eq!(rig.add(new(ME, &"é".repeat(1025), hour(1), hour(2))).unwrap_err(), NAME_TOO_LONG);
        assert_eq!(rig.change(&m1, renamed(&"é".repeat(1025))).unwrap_err(), NAME_TOO_LONG);
        // Times of one kind, readable, the end after the start, at most 366 days.
        assert_eq!(rig.add(new(ME, "x", hour(2), hour(1))).unwrap_err(), END_FIRST);
        assert_eq!(rig.add(new(ME, "x", hour(1), hour(1))).unwrap_err(), END_FIRST);
        assert_eq!(rig.add(new(ME, "x", day(&today), day(&today))).unwrap_err(), END_FIRST);
        assert_eq!(rig.add(new(ME, "x", day(&today), hour(1))).unwrap_err(), MIXED_TIMES);
        assert_eq!(rig.add(new(ME, "x", hour(1), at(now + HOUR + 367 * 24 * HOUR))).unwrap_err(), TOO_LONG_EVENT);
        assert_eq!(rig.change(&m1, moved(day("2026-02-30"), day("2026-03-01"))).unwrap_err(), UNREADABLE_TIME);
        assert_eq!(rig.change(&m1, moved(EventTime { date: Some(today.clone()), ..hour(1) }, hour(2))).unwrap_err(), UNREADABLE_TIME);
        assert_eq!(rig.change(&m1, moved(EventTime::default(), hour(2))).unwrap_err(), UNREADABLE_TIME);
        let local = EventTime { date: None, date_time: Some("2026-11-16T09:00:00".into()), time_zone: Some("Europe/Bucharest".into()) };
        assert_eq!(rig.change(&m1, moved(local, hour(2))).unwrap_err(), UNREADABLE_TIME);
        // Strict RFC 3339 only, though the other sources read these.
        let loosen: [fn(String) -> String; 4] = [|at| at.replace('T', "t"), |at| at.replace('T', " "), |at| at.replace('Z', "z"), |at| at.replace('Z', "+0000")];
        for loosen in loosen {
            let loose = |ms: u64| EventTime { date: None, date_time: Some(loosen(format_instant(ms))), time_zone: None };
            let shown = loose(now + HOUR).date_time.unwrap();
            assert!(parse_instant(&shown).is_some(), "{shown}");
            assert_eq!(rig.change(&m1, moved(loose(now + HOUR), hour(2))).unwrap_err(), UNREADABLE_TIME, "{shown}");
            assert_eq!(rig.add(new(ME, "x", hour(1), loose(now + 2 * HOUR))).unwrap_err(), UNREADABLE_TIME, "{shown}");
        }
        assert_eq!(rig.change(&m1, moved(EventTime { time_zone: Some("Europe/\u{1}Bucharest".into()), ..hour(1) }, hour(2))).unwrap_err(), UNREADABLE_ZONE);
        assert_eq!(rig.change(&m1, moved(hour(1), EventTime { time_zone: Some("x".repeat(101)), ..hour(2) })).unwrap_err(), UNREADABLE_ZONE);
        // The start and the end together.
        assert_eq!(rig.change(&m1, EventEdit { title: None, start: Some(hour(1)), end: None }).unwrap_err(), START_AND_END);
        assert_eq!(rig.change(&m1, EventEdit { title: Some("x".into()), start: None, end: Some(hour(1)) }).unwrap_err(), START_AND_END);
        // Nothing to change: the event as it is, and no request.
        let unchanged = rig.change(&m1, EventEdit::default()).unwrap();
        assert_eq!(unchanged, rig.data().events.into_iter().find(|event| event.key == m1).unwrap());
        assert_eq!(rig.script.sent().len(), asked, "nothing was sent: {:?}", rig.writes());

        // Without the write permission, signed out, or refused by Google.
        let read_only = rigged("refusals-read-only", reads(now), Some(&testing::every_scope()), &[ME, WORK, TEAM]);
        read_only.cycle();
        let nobody = rigged("refusals-nobody", Script::new(), None, &[ME]);
        for (rig, sentence) in [(&read_only, WRITE_NOT_ALLOWED), (&nobody, SIGN_IN_FIRST)] {
            let asked = rig.script.sent().len();
            assert_eq!(rig.change(&m1, renamed("x")).unwrap_err(), sentence);
            assert_eq!(rig.delete(&m1).unwrap_err(), sentence);
            assert_eq!(rig.add(new(ME, "x", hour(1), hour(2))).unwrap_err(), sentence);
            // An Outlook event is said to be one first.
            assert_eq!(rig.delete("outlook|x").unwrap_err(), ONLY_GOOGLE);
            assert_eq!(rig.script.sent().len(), asked);
        }
        rig.engine().lock().phase = Phase::SignedOut;
        assert_eq!(rig.change(&m1, renamed("x")).unwrap_err(), GOOGLE_SIGNED_OUT);
        assert_eq!(rig.add(new(ME, "x", hour(1), hour(2))).unwrap_err(), GOOGLE_SIGNED_OUT);
        assert_eq!(rig.script.sent().len(), asked);
    }

    #[test]
    fn outlook_events_and_calendars_are_refused_with_a_sentence_before_anything_is_sent() {
        let now = now();
        let rig = writing("outlook-refused", reads(now));
        let asked = rig.script.sent().len();
        let hour = |hours: u64| at(now + hours * HOUR);
        // Keys as the Outlook engine makes them (`outlook|<calendarId>|<eventId>`),
        // even one whose rest is the key of an editable Google event held here.
        let outlook = format!("{}{}", crate::microsoft::calendar::KEY_PREFIX, key(ME, "m1"));
        assert!(rig.data().events.iter().any(|event| event.key == key(ME, "m1") && event.editable));
        for key in ["outlook|AAMkCalendar=|AAMkE1=", outlook.as_str(), "outlook|"] {
            assert_eq!(rig.change(key, renamed("x")).unwrap_err(), ONLY_GOOGLE, "{key}");
            // Nothing to change is refused too, not answered with an event.
            assert_eq!(rig.change(key, EventEdit::default()).unwrap_err(), ONLY_GOOGLE, "{key}");
            assert_eq!(rig.change(key, moved(hour(1), hour(2))).unwrap_err(), ONLY_GOOGLE, "{key}");
            assert_eq!(rig.delete(key).unwrap_err(), ONLY_GOOGLE, "{key}");
        }
        // An Outlook calendar is none Tickpane adds to.
        assert_eq!(rig.add(new("AAMkCalendar=", "x", hour(1), hour(2))).unwrap_err(), NOT_ADDABLE);
        assert_eq!(rig.add(new("outlook|AAMkCalendar=", "x", hour(1), hour(2))).unwrap_err(), NOT_ADDABLE);
        assert!(rig.engine().event_calendars().iter().all(|calendar| !calendar.id.starts_with("outlook|") && calendar.id != "AAMkCalendar="));
        assert_eq!(rig.script.sent().len(), asked, "nothing was sent: {:?}", rig.writes());
        // The Google event is still there, unchanged.
        assert!(rig.data().events.iter().any(|event| event.key == key(ME, "m1") && event.title == "Dentist"));
    }

    #[test]
    fn names_and_times_are_checked_and_sent_tidied() {
        assert_eq!(checked_title("  Dentist \n").unwrap(), "Dentist");
        assert_eq!(checked_title(&"é".repeat(1024)).unwrap().chars().count(), 1024);
        assert_eq!(checked_title(&"é".repeat(1025)).unwrap_err(), NAME_TOO_LONG);
        // All day: the zone left out; 366 days at most.
        let zoned = EventTime { date: Some("2026-11-16".into()), date_time: None, time_zone: Some("Europe/Bucharest".into()) };
        assert_eq!(checked_times(&zoned, &day("2026-11-17")).unwrap(), (day("2026-11-16"), day("2026-11-17")));
        assert!(checked_times(&day("2026-01-01"), &day("2027-01-02")).is_ok());
        assert_eq!(checked_times(&day("2026-01-01"), &day("2027-01-03")).unwrap_err(), TOO_LONG_EVENT);
        assert_eq!(checked_times(&day("2024-02-29"), &day("2024-03-01")).unwrap().0, day("2024-02-29"));
        assert_eq!(checked_times(&day("2026-02-29"), &day("2026-03-01")).unwrap_err(), UNREADABLE_TIME);
        assert_eq!(checked_times(&day("2026-11-16 "), &day("2026-11-17")).unwrap().0, day("2026-11-16"));
        // Timed: as written, with its zone; blank zones are none.
        let start = EventTime { date: Some(" ".into()), date_time: Some("2026-11-16T09:00:00+02:00".into()), time_zone: Some("Europe/Bucharest".into()) };
        let end = EventTime { date: None, date_time: Some("2026-11-16T07:30:00Z".into()), time_zone: Some(" ".into()) };
        let (start, end) = checked_times(&start, &end).unwrap();
        assert_eq!(start, EventTime { date: None, date_time: Some("2026-11-16T09:00:00+02:00".into()), time_zone: Some("Europe/Bucharest".into()) });
        assert_eq!(end, EventTime { date: None, date_time: Some("2026-11-16T07:30:00Z".into()), time_zone: None });
        // 09:00 at +02:00 is 07:00Z: an end at 06:59Z is before it.
        assert_eq!(checked_times(&start, &at(parse_instant("2026-11-16T06:59:00Z").unwrap())).unwrap_err(), END_FIRST);
        assert!(checked_times(&at(0), &at(366 * 24 * 3_600_000)).is_ok());
        assert_eq!(checked_times(&at(0), &at(366 * 24 * 3_600_000 + 1_000)).unwrap_err(), TOO_LONG_EVENT);
        let long = EventTime { date: None, date_time: Some(format!("2026-11-16T09:00:00.{}Z", "0".repeat(60))), time_zone: None };
        assert_eq!(checked_times(&long, &at(parse_instant("2026-11-16T10:00:00Z").unwrap())).unwrap_err(), UNREADABLE_TIME);
        assert!(checked_times(&EventTime { time_zone: Some("z".repeat(100)), ..start.clone() }, &end).is_ok());
        // What Google takes as a dateTime, and nothing looser.
        for strict in ["2026-11-16T09:00:00Z", "2026-11-16T09:00:00+02:00", "2026-11-16T09:00:00-05:30", "2026-11-16T09:00:00.5Z", "2026-11-16T09:00:00.123456+23:59"] {
            assert!(is_strict_rfc3339(strict), "{strict}");
        }
        for loose in [
            "2026-11-16t09:00:00Z",
            "2026-11-16 09:00:00Z",
            "2026-11-16T09:00:00z",
            "2026-11-16T09:00:00+0200",
            "2026-11-16T09:00:00+02",
            "2026-11-16T09:00:00+24:00",
            "2026-11-16T09:00:00+02:60",
            "2026-11-16T09:00:00.Z",
            "2026-11-16T09:00:00",
            "2026-11-16T09:00Z",
            " 2026-11-16T09:00:00Z",
            "2026-11-16T09:00:00Z ",
            "2026-11-16T09:00:00+0:200",
            "２026-11-16T09:00:00Z",
        ] {
            assert!(!is_strict_rfc3339(loose), "{loose}");
        }
        let loose = EventTime { date: None, date_time: Some("2026-11-16 09:00:00+02:00".into()), time_zone: None };
        assert_eq!(checked_times(&loose, &end).unwrap_err(), UNREADABLE_TIME);
    }

    #[test]
    fn an_add_is_posted_as_it_is_and_shows_at_once() {
        let now = now();
        let mut made = own("new1", "Planning", now + 7 * HOUR);
        made["start"]["timeZone"] = json!("Europe/Bucharest");
        let far = own("far1", "Next year", now + 400 * 24 * HOUR);
        let rig = writing(
            "add",
            reads(now).on(Method::Post, ME_EVENTS, vec![script::ok(made.clone()), script::ok(far)]).on(Method::Post, WORK_EVENTS, vec![script::ok(own("new2", "Review", now + 8 * HOUR))]),
        );
        let start = EventTime { time_zone: Some("Europe/Bucharest".into()), ..at(now + 7 * HOUR) };
        let added = rig.add(new(ME, "  Planning ", start.clone(), at(now + 8 * HOUR))).unwrap();
        assert_eq!(
            rig.writes(),
            [(
                format!("Post {ME_EVENTS}?sendUpdates=none"),
                Some(json!({
                    "summary": "Planning",
                    "start": { "date": null, "dateTime": format_instant(now + 7 * HOUR), "timeZone": "Europe/Bucharest" },
                    "end": { "date": null, "dateTime": format_instant(now + 8 * HOUR), "timeZone": null }
                }))
            )]
        );
        assert_eq!((added.key.as_str(), added.provider, added.editable, added.title.as_str()), ("me@example.com|new1", CalendarProvider::Google, true, "Planning"));
        assert_eq!(added.calendar_name, "Personal");
        // In the events, the cache and what the pages heard, without a read.
        let reads_before = rig.requests().iter().filter(|request| request.starts_with("Get ")).count();
        assert_eq!(rig.data().events.iter().find(|event| event.key == added.key), Some(&added));
        assert!(rig.cached(ME).contains(&"new1".to_string()));
        assert_eq!(rig.heard().last().unwrap(), &serde_json::to_value(rig.data()).unwrap());
        // To Work, the user's own by its data owner.
        let review = rig.add(new(WORK, "Review", at(now + 8 * HOUR), at(now + 9 * HOUR))).unwrap();
        assert_eq!((review.key.as_str(), review.editable), ("work@example.com|new2", true));
        assert_eq!(rig.writes()[1].0, format!("Post {WORK_EVENTS}?sendUpdates=none"));
        // Far ahead: made and returned, but not kept, as a read would not keep it.
        let next_year = rig.add(new(ME, "Next year", at(now + 400 * 24 * HOUR), at(now + 400 * 24 * HOUR + HOUR))).unwrap();
        assert_eq!(next_year.key, "me@example.com|far1");
        assert!(!rig.keys().contains(&next_year.key) && !rig.cached(ME).contains(&"far1".to_string()));
        assert_eq!(rig.requests().iter().filter(|request| request.starts_with("Get ")).count(), reads_before);
    }

    #[test]
    fn an_edit_sends_only_what_changed_and_a_move_to_all_day_clears_the_time() {
        let now = now();
        let (today, tomorrow) = (format_instant(now)[..10].to_string(), format_instant(now + 24 * HOUR)[..10].to_string());
        let one = format!("{ME_EVENTS}/m1");
        let mut all_day = own("m1", "Dentist, moved", now);
        all_day["start"] = json!({ "date": today });
        all_day["end"] = json!({ "date": tomorrow });
        let mut cancelled_time = occurrence("s_1", now + 6 * HOUR);
        cancelled_time["summary"] = json!("Weekly review, later");
        let rig = writing(
            "edit",
            reads(now)
                .on(Method::Patch, &one, vec![script::ok(own("m1", "Dentist, moved", now + 2 * HOUR)), script::ok(own("m1", "Dentist, moved", now + 3 * HOUR)), script::ok(all_day)])
                .on(Method::Patch, &format!("{ME_EVENTS}/s_1"), vec![script::ok(cancelled_time)]),
        );
        let m1 = key(ME, "m1");
        let changed = rig.change(&m1, renamed(" Dentist, moved ")).unwrap();
        assert_eq!((changed.title.as_str(), changed.editable), ("Dentist, moved", true));
        let later = rig.change(&m1, moved(at(now + 3 * HOUR), at(now + 4 * HOUR))).unwrap();
        assert_eq!(later.start, at(now + 3 * HOUR));
        let whole_day = rig.change(&m1, moved(day(&today), day(&tomorrow))).unwrap();
        assert!(whole_day.all_day);
        let time = |date_time: u64| json!({ "date": null, "dateTime": format_instant(date_time), "timeZone": null });
        let patch = format!("Patch {one}?sendUpdates=none");
        assert_eq!(
            rig.writes(),
            [
                (patch.clone(), Some(json!({ "summary": "Dentist, moved" }))),
                (patch.clone(), Some(json!({ "start": time(now + 3 * HOUR), "end": time(now + 4 * HOUR) }))),
                (patch, Some(json!({ "start": { "date": today, "dateTime": null, "timeZone": null }, "end": { "date": tomorrow, "dateTime": null, "timeZone": null } }))),
            ]
        );
        // The widget shows the answer, and the cache keeps it.
        let shown = rig.data().events.into_iter().find(|event| event.key == m1).unwrap();
        assert_eq!(shown, whole_day);
        assert_eq!(rig.written()["perCalendar"][ME]["events"].as_array().unwrap().iter().find(|event| event["id"] == "m1").unwrap()["allDay"], true);

        // An occurrence is changed by its own id: the others stay as they were.
        let one_week = rig.change(&key(ME, "s_1"), EventEdit { title: Some("Weekly review, later".into()), start: Some(at(now + 6 * HOUR)), end: Some(at(now + 7 * HOUR)) }).unwrap();
        assert!(one_week.recurring && one_week.editable);
        assert_eq!(rig.writes()[3].0, format!("Patch {ME_EVENTS}/s_1?sendUpdates=none"));
        assert_eq!(rig.writes()[3].1.as_ref().unwrap().as_object().unwrap().len(), 3);
        let titles = rig.titles();
        assert!(titles.contains(&"Weekly review, later".to_string()) && titles.contains(&"Weekly review".to_string()));
    }

    #[test]
    fn a_delete_takes_the_event_away_and_of_a_series_only_the_occurrence() {
        let now = now();
        let rig = writing(
            "delete",
            reads(now)
                .on(Method::Delete, &format!("{ME_EVENTS}/m1"), vec![script::empty(204)])
                .on(Method::Patch, &format!("{ME_EVENTS}/s_1"), vec![script::ok(json!({ "id": "s_1", "status": "cancelled", "recurringEventId": "s" }))])
                .on(Method::Delete, &format!("{WORK_EVENTS}/w1"), vec![script::error(410, "deleted", "Resource has been deleted")]),
        );
        rig.delete(&key(ME, "m1")).unwrap();
        rig.delete(&key(ME, "s_1")).unwrap();
        // Already gone from Google: done.
        rig.delete(&key(WORK, "w1")).unwrap();
        assert_eq!(
            rig.writes(),
            [
                (format!("Delete {ME_EVENTS}/m1?sendUpdates=none"), None),
                (format!("Patch {ME_EVENTS}/s_1?sendUpdates=none"), Some(json!({ "status": "cancelled" }))),
                (format!("Delete {WORK_EVENTS}/w1?sendUpdates=none"), None),
            ]
        );
        assert_eq!(rig.keys(), [key(ME, "m2"), key(TEAM, "t1"), key(ME, "s_2")]);
        assert_eq!(rig.cached(ME), ["m2", "s_2"]);
        assert!(rig.cached(WORK).is_empty());
        assert_eq!(rig.heard().last().unwrap(), &serde_json::to_value(rig.data()).unwrap());
        // Deleted: no more to change.
        assert_eq!(rig.change(&key(ME, "m1"), renamed("x")).unwrap_err(), NOT_THERE);
    }

    #[test]
    fn a_refused_write_says_why_and_an_event_google_no_longer_has_leaves() {
        let now = now();
        let rig = writing(
            "refused",
            reads(now)
                .on(
                    Method::Patch,
                    &format!("{ME_EVENTS}/m1"),
                    vec![
                        script::error(403, "insufficientPermissions", "Insufficient Permission"),
                        script::error(403, "forbidden", "You need to have writer access to this calendar."),
                        script::error(400, "invalid", "Invalid start time."),
                        script::error(404, "notFound", "Not Found"),
                    ],
                )
                .on(Method::Patch, &format!("{WORK_EVENTS}/w1"), vec![script::error(410, "deleted", "Resource has been deleted")])
                .on_results(Method::Post, ME_EVENTS, vec![Err("no connection".to_string())])
                .on(Method::Post, WORK_EVENTS, vec![script::error(404, "notFound", "Not Found")])
                .on(Method::Patch, &format!("{ME_EVENTS}/s_2"), vec![script::error(410, "deleted", "Resource has been deleted")])
                .on(Method::Patch, &format!("{ME_EVENTS}/s_1"), vec![script::error(500, "backendError", "Backend Error"), script::error(404, "notFound", "Not Found")]),
        );
        let m1 = key(ME, "m1");
        assert_eq!(rig.change(&m1, renamed("x")).unwrap_err(), WRITE_NOT_ALLOWED);
        assert_eq!(rig.change(&m1, renamed("x")).unwrap_err(), WRITE_REFUSED);
        // Google's own message is not shown.
        assert_eq!(rig.change(&m1, renamed("x")).unwrap_err(), WRITE_NOT_ACCEPTED);
        assert!(rig.keys().contains(&m1), "still there after the refusals");
        // Not there any more: it leaves the widget and the cache.
        assert_eq!(rig.change(&m1, renamed("x")).unwrap_err(), NOT_THERE);
        assert!(!rig.keys().contains(&m1) && !rig.cached(ME).contains(&"m1".to_string()));
        assert_eq!(rig.change(&key(WORK, "w1"), renamed("x")).unwrap_err(), NOT_THERE);
        assert!(rig.cached(WORK).is_empty());
        // Unreachable: nothing was changed, nothing is queued.
        assert_eq!(rig.add(new(ME, "Lunch", at(now + 9 * HOUR), at(now + 10 * HOUR))).unwrap_err(), WRITE_OFFLINE);
        assert!(!rig.titles().contains(&"Lunch".to_string()));
        assert_eq!(rig.add(new(WORK, "Lunch", at(now + 9 * HOUR), at(now + 10 * HOUR))).unwrap_err(), GONE);
        // An occurrence already cancelled is deleted; a server problem is said.
        rig.delete(&key(ME, "s_2")).unwrap();
        assert!(!rig.keys().contains(&key(ME, "s_2")));
        assert_eq!(rig.delete(&key(ME, "s_1")).unwrap_err(), "Google Calendar had a problem: it answered 500.");
        assert!(rig.keys().contains(&key(ME, "s_1")));
        // Not there any more: deleted all the same, and it leaves.
        rig.delete(&key(ME, "s_1")).unwrap();
        assert!(!rig.keys().contains(&key(ME, "s_1")) && rig.cached(ME) == ["m2"]);
        // Each was sent once: no queue, no retry.
        let writes: Vec<String> = rig.writes().into_iter().map(|(request, _)| request).collect();
        assert_eq!(writes.len(), 10, "{writes:?}");
        assert_eq!(rig.data().state, CalendarState::Ok, "a refused write does not change how reading goes");
        // The mapping on its own: every sentence is Tickpane's, none quotes Google.
        let status = |status: u16, reason: &str| GoogleFailure::Status { status, reason: reason.into(), message: "Google's own words about Dentist".into() };
        let (gone, word) = refusal(status(410, "deleted"));
        assert_eq!((gone, word), (Refusal::Gone, "not there"));
        assert_eq!(refusal(GoogleFailure::NoMock).0, Refusal::Said(WRITE_OFFLINE.to_string()));
        assert_eq!(refusal(GoogleFailure::SignedOut).0, Refusal::Said(GOOGLE_SIGNED_OUT.to_string()));
        assert_eq!(refusal(status(401, "authError")).0, Refusal::Said(GOOGLE_SIGNED_OUT.to_string()));
        assert_eq!(refusal(status(403, "accessNotConfigured")).0, Refusal::Said(WRITE_REFUSED.to_string()));
        for (code, reason) in [(400, "invalid"), (400, "timeRangeEmpty"), (409, "duplicate"), (413, "tooLarge"), (422, "x")] {
            assert_eq!(refusal(status(code, reason)), (Refusal::Said(WRITE_NOT_ACCEPTED.to_string()), "rejected"), "{code}");
        }
        assert_eq!(refusal(status(412, "conditionNotMet")).0, Refusal::Reread(CHANGED_ELSEWHERE.to_string()));
        assert_eq!(refusal(status(503, "backendError")).0, Refusal::Said("Google Calendar had a problem: it answered 503.".to_string()));
        assert_eq!(refusal(GoogleFailure::RateLimited { seconds: 4 }).0, Refusal::Said(WRITE_LIMITED.to_string()));
        assert_eq!(refusal(GoogleFailure::Client).0, Refusal::Said(CLIENT_REFUSED.to_string()));
        assert_eq!(refusal(GoogleFailure::Unreadable("expected value at line 1 column 1".into())).0, Refusal::Reread(ANSWER_UNREADABLE.to_string()));
        let every = [
            status(400, "invalid"),
            status(401, "authError"),
            status(403, "forbidden"),
            status(404, "notFound"),
            status(409, "duplicate"),
            status(412, "conditionNotMet"),
            status(500, "backendError"),
            GoogleFailure::Unreadable("Google's own words about Dentist".into()),
        ];
        for failure in every {
            let said = match refusal(failure).0 {
                Refusal::Gone => NOT_THERE.to_string(),
                Refusal::Said(sentence) | Refusal::Reread(sentence) => sentence,
            };
            assert!(!said.contains("Google's own words") && !said.contains("Dentist"), "{said}");
        }
    }

    #[test]
    fn a_change_or_a_delete_goes_only_to_the_event_as_it_was_read() {
        let now = now();
        let one = |calendar: &str, id: &str| format!("{calendar}/{id}");
        let rig = writing(
            "if-match",
            reads(now)
                .on(
                    Method::Patch,
                    &one(ME_EVENTS, "m1"),
                    vec![
                        script::ok(tagged(own("m1", "Dentist, renamed", now + 2 * HOUR), "\"m1-2\"")),
                        script::error(412, "conditionNotMet", "Precondition Failed"),
                        script::ok(tagged(own("m1", "Plain", now + 2 * HOUR), "\"m1-3\"")),
                    ],
                )
                .on(Method::Patch, &one(ME_EVENTS, "s_1"), vec![script::error(412, "conditionNotMet", "Precondition Failed"), script::ok(json!({ "id": "s_1", "status": "cancelled", "recurringEventId": "s" }))])
                .on(Method::Delete, &one(WORK_EVENTS, "w1"), vec![script::error(412, "conditionNotMet", "Precondition Failed"), script::empty(204)])
                .on(Method::Post, ME_EVENTS, vec![script::ok(tagged(own("new1", "Planning", now + 7 * HOUR), "\"new1-1\""))]),
        );
        let (m1, s_1, w1) = (key(ME, "m1"), key(ME, "s_1"), key(WORK, "w1"));
        assert!(!rig.woken());
        // Each event keeps the etag it was read with.
        assert_eq!(rig.held(ME, "m1").unwrap().etag.as_deref(), Some("\"m1-1\""));
        // A change sends it; the answer's new etag is kept, in memory and in the cache file.
        assert_eq!(rig.change(&m1, renamed("Dentist, renamed")).unwrap().title, "Dentist, renamed");
        assert_eq!(rig.held(ME, "m1").unwrap().etag.as_deref(), Some("\"m1-2\""));
        let kept = rig.written()["perCalendar"][ME]["events"].as_array().unwrap().iter().find(|event| event["id"] == "m1").unwrap()["etag"].clone();
        assert_eq!(kept, json!("\"m1-2\""));
        assert!(!rig.woken());
        // Changed in Google Calendar since: nothing changes here, it is said, and a read comes now.
        let before = rig.engine().lock().cache.clone();
        let written = rig.written();
        assert_eq!(rig.change(&m1, renamed("Again")).unwrap_err(), CHANGED_ELSEWHERE);
        assert!(rig.woken(), "a read is asked for at once");
        assert_eq!(rig.engine().lock().cache, before);
        assert_eq!(rig.written(), written);
        assert_eq!(rig.data().events.iter().find(|event| event.key == m1).unwrap().title, "Dentist, renamed");
        // An occurrence cancel and a delete carry it too, and are left undone the same way.
        assert_eq!(rig.delete(&s_1).unwrap_err(), CHANGED_ELSEWHERE);
        assert!(rig.woken() && rig.keys().contains(&s_1));
        assert_eq!(rig.delete(&w1).unwrap_err(), CHANGED_ELSEWHERE);
        assert!(rig.woken() && rig.keys().contains(&w1));
        // Once read again (here: as they answer now), they go.
        rig.delete(&s_1).unwrap();
        rig.delete(&w1).unwrap();
        assert!(!rig.keys().contains(&s_1) && !rig.keys().contains(&w1));
        // An event cached without an etag (a cache from before) is changed without one.
        rig.engine().lock().cache.per_calendar.get_mut(ME).unwrap().events.iter_mut().find(|event| event.id == "m1").unwrap().etag = None;
        assert_eq!(rig.change(&m1, renamed("Plain")).unwrap().title, "Plain");
        assert_eq!(rig.held(ME, "m1").unwrap().etag.as_deref(), Some("\"m1-3\""));
        // An add has nothing to match.
        rig.add(new(ME, "Planning", at(now + 7 * HOUR), at(now + 8 * HOUR))).unwrap();
        assert_eq!(rig.held(ME, "new1").unwrap().etag.as_deref(), Some("\"new1-1\""));
        let sent = |what: &str, etag: Option<&str>| (what.to_string(), etag.map(str::to_string));
        assert_eq!(
            rig.matched(),
            [
                sent(&format!("Patch {ME_EVENTS}/m1"), Some("\"m1-1\"")),
                sent(&format!("Patch {ME_EVENTS}/m1"), Some("\"m1-2\"")),
                sent(&format!("Patch {ME_EVENTS}/s_1"), Some("\"s_1-1\"")),
                sent(&format!("Delete {WORK_EVENTS}/w1"), Some("\"w1-1\"")),
                sent(&format!("Patch {ME_EVENTS}/s_1"), Some("\"s_1-1\"")),
                sent(&format!("Delete {WORK_EVENTS}/w1"), Some("\"w1-1\"")),
                sent(&format!("Patch {ME_EVENTS}/m1"), None),
                sent(&format!("Post {ME_EVENTS}"), None),
            ]
        );
        // Reads never carry one.
        assert!(rig.script.sent().iter().filter(|sent| sent.method == Method::Get).all(|sent| sent.if_match.is_none()));
    }

    #[test]
    fn a_name_can_be_taken_away_but_an_event_is_added_with_one() {
        let now = now();
        let mut nameless = own("m1", "", now + 2 * HOUR);
        nameless.as_object_mut().unwrap().remove("summary");
        let rig = writing("no-name", reads(now).on(Method::Patch, &format!("{ME_EVENTS}/m1"), vec![script::ok(nameless)]));
        let m1 = key(ME, "m1");
        let changed = rig.change(&m1, renamed("  ")).unwrap();
        assert_eq!(rig.writes(), [(format!("Patch {ME_EVENTS}/m1?sendUpdates=none"), Some(json!({ "summary": "" })))]);
        assert_eq!(changed.title, "(No title)");
        assert_eq!(rig.data().events.iter().find(|event| event.key == m1).unwrap().title, "(No title)");
        // A new event still needs one, and a name is at most 1024 characters either way.
        assert_eq!(rig.add(new(ME, " ", at(now + HOUR), at(now + 2 * HOUR))).unwrap_err(), NO_NAME);
        assert_eq!(rig.change(&m1, renamed(&"x".repeat(1025))).unwrap_err(), NAME_TOO_LONG);
        assert_eq!(rig.writes().len(), 1);
        assert_eq!(checked_new_title("  "), Ok(String::new()));
        assert_eq!(checked_new_title(" Lunch "), Ok("Lunch".to_string()));
        assert_eq!(checked_title(" "), Err(NO_NAME.to_string()));
    }

    #[test]
    fn deleting_an_event_already_gone_is_done_and_an_answer_that_cannot_be_read_asks_for_a_read() {
        let now = now();
        let unreadable = Reply { status: 200, retry_after: None, date: None, body: "<html>Bad gateway</html>".into() };
        let rig = writing(
            "gone-or-unreadable",
            reads(now)
                .on(Method::Delete, &format!("{ME_EVENTS}/m1"), vec![script::error(404, "notFound", "Not Found")])
                .on(Method::Patch, &format!("{WORK_EVENTS}/w1"), vec![unreadable.clone(), script::ok(json!({ "summary": "no id" })), script::error(404, "notFound", "Not Found")])
                .on(Method::Delete, &format!("{WORK_EVENTS}/w1"), vec![unreadable])
                .on(Method::Post, ME_EVENTS, vec![Reply { status: 200, retry_after: None, date: None, body: "not json".into() }]),
        );
        // 404 on a delete: deleted all the same, and it leaves.
        rig.delete(&key(ME, "m1")).unwrap();
        assert!(!rig.keys().contains(&key(ME, "m1")) && !rig.cached(ME).contains(&"m1".to_string()));
        assert!(!rig.woken());
        // A change whose answer cannot be read may have gone through: said, and read now.
        let w1 = key(WORK, "w1");
        let before = rig.engine().lock().cache.clone();
        assert_eq!(rig.change(&w1, renamed("x")).unwrap_err(), ANSWER_UNREADABLE);
        assert!(rig.woken());
        assert_eq!(rig.engine().lock().cache, before, "nothing is guessed");
        // An answer that is JSON but no event: the same.
        assert_eq!(rig.change(&w1, renamed("x")).unwrap_err(), ANSWER_UNREADABLE);
        assert!(rig.woken());
        // A delete or an add the same way.
        assert_eq!(rig.delete(&w1).unwrap_err(), ANSWER_UNREADABLE);
        assert!(rig.woken() && rig.keys().contains(&w1));
        assert_eq!(rig.add(new(ME, "Lunch", at(now + 9 * HOUR), at(now + 10 * HOUR))).unwrap_err(), ANSWER_UNREADABLE);
        assert!(rig.woken());
        // But a 404 on a change is no success: the event is not there.
        assert_eq!(rig.change(&w1, renamed("x")).unwrap_err(), NOT_THERE);
        assert!(!rig.keys().contains(&w1));
    }

    /// Passes requests on to a script, and runs `hook` as the first write goes out.
    struct Hooked {
        script: Arc<Script>,
        hook: StdMutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl Transport for Hooked {
        fn send<'a>(&'a self, request: Request<'a>) -> Fut<'a, Result<Reply, String>> {
            if request.method != Method::Get && !request.url.ends_with("/token") {
                let hook = self.hook.lock().unwrap().take();
                if let Some(hook) = hook {
                    hook();
                }
            }
            self.script.send(request)
        }
    }

    #[test]
    fn a_write_that_ends_after_a_sign_out_keeps_nothing() {
        let now = now();
        let dir = folder("late-write");
        let script = Arc::new(reads(now).on(Method::Post, ME_EVENTS, vec![script::ok(own("new1", "Planning", now + 7 * HOUR))]));
        let hooked = Arc::new(Hooked { script: script.clone(), hook: StdMutex::new(None) });
        let store = testing::store(Some(("refresh-1", &testing::write_scope())));
        let auth = Arc::new(GoogleAuth::with_transport(store, true, Ok(GoogleUrls::stand_in(BASE)), hooked.clone(), QUICK));
        let app = mock_app();
        app.manage(CalendarEngine::with_timings(auth.clone(), &dir, vec![ME.to_string()], Timings::default()));
        let heard: Arc<StdMutex<Vec<Value>>> = Arc::default();
        let rig = Rig { app, script, auth: auth.clone(), dir, heard };
        rig.cycle();
        assert!(rig.cache_file().exists());
        // The user signs out while the add is on its way.
        let handle = rig.handle().clone();
        *hooked.hook.lock().unwrap() = Some(Box::new(move || {
            auth.sign_out_local().unwrap();
            handle.state::<CalendarEngine>().signed_out(&handle);
        }));
        assert_eq!(rig.add(new(ME, "Planning", at(now + 7 * HOUR), at(now + 8 * HOUR))).unwrap_err(), SIGN_IN_FIRST);
        assert_eq!(rig.writes().len(), 1, "it was sent");
        assert!(!rig.cache_file().exists(), "and nothing was written after the sign-out");
        assert_eq!(rig.data(), off());
        assert!(rig.engine().lock().cache.is_empty());
        // A delete or a refusal that comes back late touches nothing either.
        let stale = rig.engine().lock().account - 1;
        assert!(!rig.engine().forget_event(rig.handle(), stale, ME, "m1"));
        assert!(rig.engine().took(rig.handle(), stale, ME, &own("x", "Late", now + HOUR), "change").is_err());
        assert!(!rig.cache_file().exists());
    }

    #[test]
    fn the_add_form_gets_the_user_s_own_chosen_calendars_primary_first_from_memory() {
        let now = now();
        let rig = rigged("event-calendars", reads(now), Some(&testing::write_scope()), &[WORK, TEAM, ME]);
        // Nothing known yet.
        assert!(rig.engine().event_calendars().is_empty());
        rig.cycle();
        let asked = rig.script.sent().len();
        let calendars = rig.engine().event_calendars();
        assert_eq!(
            serde_json::to_value(&calendars).unwrap(),
            json!([
                { "id": ME, "name": "Personal", "color": "#9fe1e7", "primary": true, "chosen": true, "writable": true },
                { "id": WORK, "name": "Work", "color": "#f83a22", "primary": false, "chosen": true, "writable": true }
            ])
        );
        assert_eq!(rig.script.sent().len(), asked, "from memory");
        // Settings says which may be written to, chosen or not.
        let infos = run(rig.engine().calendars(rig.handle())).unwrap();
        let writable: Vec<(&str, bool)> = infos.iter().map(|info| (info.id.as_str(), info.writable)).collect();
        assert_eq!(writable, [(WORK, true), (ME, true), (TEAM, false)]);
        // Without the write permission, none.
        let read_only = rigged("event-calendars-read-only", reads(now), Some(&testing::every_scope()), &[ME, WORK]);
        read_only.cycle();
        assert!(read_only.engine().event_calendars().is_empty());
        assert!(run(read_only.engine().calendars(read_only.handle())).unwrap().iter().all(|info| !info.writable));
        assert!(rigged("event-calendars-nobody", Script::new(), None, &[ME]).engine().event_calendars().is_empty());
    }

    #[test]
    fn what_the_page_sends_reads_as_the_contract_has_it() {
        let event: NewEvent = serde_json::from_value(json!({
            "calendarId": ME, "title": "Lunch",
            "start": { "date": null, "dateTime": "2026-11-16T12:00:00+02:00", "timeZone": "Europe/Bucharest" },
            "end": { "date": null, "dateTime": "2026-11-16T13:00:00+02:00", "timeZone": "Europe/Bucharest" }
        }))
        .unwrap();
        assert_eq!((event.calendar_id.as_str(), event.title.as_str(), event.start.time_zone.as_deref()), (ME, "Lunch", Some("Europe/Bucharest")));
        let edit: EventEdit = serde_json::from_value(json!({ "title": "Renamed" })).unwrap();
        assert_eq!((edit.title.as_deref(), edit.start.is_none(), edit.end.is_none()), (Some("Renamed"), true, true));
        let edit: EventEdit = serde_json::from_value(json!({ "start": { "date": "2026-11-16" }, "end": { "date": "2026-11-17" } })).unwrap();
        assert_eq!((edit.title, edit.start.unwrap().date.as_deref()), (None, Some("2026-11-16")));
        assert!(serde_json::from_value::<EventEdit>(json!({})).unwrap().title.is_none());
    }

    #[test]
    fn the_pages_get_camel_case_and_the_states_by_their_names() {
        let names: Vec<Value> = [CalendarState::Off, CalendarState::Ok, CalendarState::Syncing, CalendarState::Offline, CalendarState::Error, CalendarState::SignedOut]
            .iter()
            .map(|state| serde_json::to_value(state).unwrap())
            .collect();
        assert_eq!(names, [json!("off"), json!("ok"), json!("syncing"), json!("offline"), json!("error"), json!("signedOut")]);
        let data = CalendarData { events: Vec::new(), state: CalendarState::SignedOut, message: Some(GOOGLE_SIGNED_OUT.into()), synced_at: Some(5) };
        assert_eq!(serde_json::to_value(&data).unwrap(), json!({ "events": [], "state": "signedOut", "message": GOOGLE_SIGNED_OUT, "syncedAt": 5 }));
        assert_eq!(describe(&ApiError::Server("it answered 503".into())), "Google Calendar had a problem: it answered 503.");
        assert_eq!(describe(&ApiError::Rejected { status: 400, message: "Bad Request".into() }), "Google Calendar refused the request (400): Bad Request.");
        assert_eq!(describe(&ApiError::Unauthorized), GOOGLE_SIGNED_OUT);
        assert_eq!(query_value("a b"), "a%20b");
    }
}
