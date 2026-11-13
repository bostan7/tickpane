//! Google Calendar's events beside the tasks: a read-only engine of its own,
//! whatever task source is in use. Events are never tasks.
//!
//! It reads the calendars chosen in Settings as a window around now: all of
//! it every hour, when the PC's date changes, when calendars are chosen and
//! after a sign-in; in between, every five minutes and on Refresh (at most
//! every 30 seconds), only what changed. What it read is kept in
//! `calendar-google.json` in the cache folder, shown at start for offline use,
//! and removed at sign-out. With Calendar not allowed, nobody signed in, or
//! no calendar chosen, it is "off": nothing shown and nothing asked of Google.
//!
//! Calendar ids are often email addresses and events are the user's own, so
//! neither is ever logged; the messages name no account.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::Notify;
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::Time::{GetDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx, DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_ID_INVALID};

use crate::diagnostics;
use crate::google::calendar::{self as wire, CalendarEvent, CalendarInfo, EventsRead, KnownCalendar, Shown, StoredEvent, Window};
use crate::google::http::{not_allowed_sentence, Api};
use crate::google::{sentence, GoogleAuth, GOOGLE_SIGNED_OUT};
use crate::links;
use crate::source::model::{civil_from_days, days_from_civil, ApiError};

/// The cache, in the cache folder (the mock folder in a test run).
pub const CACHE_FILE: &str = "calendar-google.json";
const CACHE_VERSION: u32 = 1;
/// Tells the pages what to show (`CalendarData`).
pub const EVENTS_EVENT: &str = "calendar-events";
pub const GONE: &str = "A calendar chosen in Settings is no longer available.";
pub const SIGN_IN_FIRST: &str = "Sign in with Google first (Settings → Google).";
pub const NO_LINK: &str = "This event has no Google Calendar link.";
pub const NOT_THERE: &str = "That event is no longer in Google Calendar.";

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

/// The cache file: `{"version":1,"calendars":[…],"listSyncToken":…,"perCalendar":{"<id>":{"syncToken":…,"fullAt":<ms>,"events":[…]}},"syncedAt":<ms>}`.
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

/// The events the pages show and how reading them goes.
fn view(inner: &Inner, mode: &Mode, now: u64) -> CalendarData {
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
    let order = wire::precedence(&inner.chosen, &inner.cache.calendars);
    let shown: Vec<Shown<'_>> = order
        .iter()
        .filter_map(|&id| {
            let per = inner.cache.per_calendar.get(id)?;
            Some(Shown { id, calendar: inner.cache.calendars.iter().find(|calendar| calendar.id == id), events: &per.events })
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

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

/// The PC's local date at `ms` (Unix ms), as days from 1970-01-01, daylight saving time included.
fn local_day(ms: u64) -> Option<i64> {
    let seconds = i64::try_from(ms / 1_000).ok()?;
    let (days, of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    if !(1601..=30827).contains(&year) {
        return None;
    }
    let utc = SYSTEMTIME {
        wYear: year as u16,
        wMonth: month as u16,
        wDayOfWeek: 0,
        wDay: day as u16,
        wHour: (of_day / 3_600) as u16,
        wMinute: (of_day % 3_600 / 60) as u16,
        wSecond: (of_day % 60) as u16,
        wMilliseconds: 0,
    };
    // SAFETY: plain structures that Windows fills in; zeroed is a valid value for both.
    let mut zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetDynamicTimeZoneInformation(&mut zone) } == TIME_ZONE_ID_INVALID {
        return None;
    }
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: valid pointers to initialised structures, for the length of the call.
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(&zone, &utc, &mut local) } == 0 {
        return None;
    }
    Some(days_from_civil(local.wYear.into(), local.wMonth.into(), local.wDay.into()))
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
        Facts { calendar: self.auth.granted().calendar, signed_in: self.auth.status().signed_in, secret }
    }

    /// What the pages show now.
    pub fn data(&self) -> CalendarData {
        let facts = self.facts();
        let inner = self.lock();
        view(&inner, &mode(&facts, &inner), now_ms())
    }

    /// Tells the pages what they show, when it is not what they were told last.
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
        self.publish(app);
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
        self.publish(app);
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
        self.publish(app);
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
            (wire::infos(&inner.cache.calendars, &inner.chosen), (!inner.cache.same_as(&before)).then(|| inner.cache.clone()))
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
    use crate::google::http::script::{self, Script};
    use crate::google::http::{query_value, Method, Reply};
    use crate::google::{testing, TASKS_SCOPE};
    use crate::source::model::format_instant;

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
        assert_eq!(written["version"], 1);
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
        assert_eq!(rig.heard().last().unwrap()["state"], "off");
        assert!(rig.engine().lock().cache.is_empty());
        // What a read begun before the sign-out would write is dropped.
        rig.engine().write_file(account, &cache);
        assert!(!rig.cache_file().exists());
        // The chosen calendars stay for the next sign-in.
        assert_eq!(rig.engine().lock().chosen, [ME]);
        assert_eq!(rig.cycle(), Timings::default().idle);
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

        // A cache of another version, or unreadable, is not used.
        let dir = folder("odd-cache");
        fs::write(dir.join(CACHE_FILE), r#"{"version":2,"calendars":[],"perCalendar":{}}"#).unwrap();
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
                { "id": WORK, "name": "Work", "color": "#f83a22", "primary": false, "chosen": false },
                { "id": ME, "name": "Personal", "color": "#9fe1e7", "primary": true, "chosen": true }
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
