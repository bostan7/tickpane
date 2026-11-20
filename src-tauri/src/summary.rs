//! The morning summary: once a day, at the time the user set, a quiet
//! notification saying what the day holds ("Today: 4 tasks, 2 events").
//!
//! The widget's page counts the day with the rules of its Today view and the
//! day's events, and hands the summary over (`set_summary`), as it hands over
//! the reminders' schedule. This module only keeps time, with a thread of its
//! own like the reminders' and the focus timer's: WebView2 slows down the
//! timers of a page that is hidden or covered.
//!
//! It shows once per local day: when it is switched on, not yet shown today
//! (`summary.json` in the cache folder says for which day it was last shown),
//! the PC's local time is at or after the set time and less than four hours
//! after it, and the page's summary is for today and made from a sync of this
//! run, or of this waking after sleep (or, after two minutes of waiting, from
//! the copy on disk). Should the four hours go by without one (the PC asleep,
//! Tickpane not running, no tasks read), today counts as shown, silently. The
//! thread looks at the clock at least every 30 seconds, so sleep and late
//! starts are caught.
//!
//! Nothing here logs a task's name or an event's title: counts only.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::Time::{GetDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx, DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_ID_INVALID};

use crate::app;
use crate::diagnostics;
use crate::settings;
use crate::source::model::{civil_from_days, days_from_civil};
use crate::toasts::{self, Look, Toast, ToastEvent, Toaster};

const MINUTE: u64 = 60_000;
const DAY_MS: u64 = 24 * 60 * MINUTE;
/// The thread looks at the clock at least this often.
const TICK: Duration = Duration::from_secs(30);
/// The clock jumping on by this much more than the thread slept means the PC
/// was asleep (or its clock was put forward).
const GAP: u64 = 90_000;
/// From the set time, how long the summary may still come, in minutes.
const WINDOW_MINUTES: u16 = 4 * 60;
/// After a start or a waking, how long a summary made from a sync of this run
/// is waited for before the one in hand, made from the copy on disk, will do.
const FRESH_WAIT: u64 = 2 * MINUTE;
/// The summary's notifications are in a group of their own.
const GROUP: &str = "summary";
/// There is only ever one a day. A reminder's tag is a task id, which never has a "~".
const TAG: &str = "~summary";
/// The one "Show it now" sends from the settings screen.
const TEST_TAG: &str = "~summary-test";
const STORE_VERSION: u32 = 1;
/// The most items taken from the page, and the longest one, in characters.
const MAX_ITEMS: usize = 4;
const MAX_ITEM: usize = 80;
/// About how long the line of items may be, in characters.
const MAX_LINE: usize = 120;
/// What "Show it now" says before the page has sent a summary.
const NOTHING_YET: (&str, &str) = ("Nothing to sum up yet", "Tickpane has not read your tasks today.");

// ---------------------------------------------------------------------------
// The PC's local clock and dates, shared with the done history (history.rs).

/// The PC's wall clock at a moment: the local date, as days from 1970-01-01,
/// and the time of day in milliseconds. Daylight saving time included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LocalTime {
    pub(crate) day: i64,
    pub(crate) ms_of_day: u64,
}

impl LocalTime {
    fn minute(&self) -> u16 {
        (self.ms_of_day / MINUTE) as u16
    }
}

/// Reads local times through Windows' time-zone rules, asking Windows for
/// the zone once (`local_clock`), for many moments in a row.
pub(crate) struct LocalClock {
    zone: Option<DYNAMIC_TIME_ZONE_INFORMATION>,
}

/// The PC's time zone as it is now. The one place that asks Windows for it:
/// the calendar's day (calendar.rs) and the done history read it here too.
pub(crate) fn local_clock() -> LocalClock {
    // SAFETY: a plain structure Windows fills in; zeroed is a valid value for it.
    let mut zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `zone` is a valid, writable DYNAMIC_TIME_ZONE_INFORMATION for the
    // length of the call, which only fills it in; nothing is kept of the pointer.
    let known = unsafe { GetDynamicTimeZoneInformation(&mut zone) } != TIME_ZONE_ID_INVALID;
    LocalClock { zone: known.then_some(zone) }
}

impl LocalClock {
    /// The local time at `ms` (Unix ms); `None` should Windows not say.
    pub(crate) fn at(&self, ms: u64) -> Option<LocalTime> {
        let zone = self.zone.as_ref()?;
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
            wMilliseconds: (ms % 1_000) as u16,
        };
        // SAFETY: a plain structure Windows fills in; zeroed is a valid value for it.
        let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: valid pointers to initialised structures, for the length of the call.
        if unsafe { SystemTimeToTzSpecificLocalTimeEx(zone, &utc, &mut local) } == 0 {
            return None;
        }
        let ms_of_day = u64::from(local.wHour) * 3_600_000 + u64::from(local.wMinute) * MINUTE + u64::from(local.wSecond) * 1_000 + u64::from(local.wMilliseconds);
        Some(LocalTime { day: days_from_civil(local.wYear.into(), local.wMonth.into(), local.wDay.into()), ms_of_day })
    }

    /// The local date at `ms`, as days from 1970-01-01; the UTC date should Windows not say.
    pub(crate) fn day(&self, ms: u64) -> i64 {
        self.at(ms).map_or((ms / DAY_MS) as i64, |local| local.day)
    }
}

/// "2026-11-15" for a date given as days from 1970-01-01.
pub(crate) fn format_day(day: i64) -> String {
    let (year, month, date) = civil_from_days(day);
    format!("{year:04}-{month:02}-{date:02}")
}

/// A date written "YYYY-MM-DD", as days from 1970-01-01; `None` for anything
/// else, a date that is not on the calendar included.
pub(crate) fn parse_day(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10 && bytes[4] == b'-' && bytes[7] == b'-' && bytes.iter().enumerate().all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit());
    if !shaped {
        return None;
    }
    let (year, month, day) = (text[..4].parse::<i64>().ok()?, text[5..7].parse::<i64>().ok()?, text[8..].parse::<i64>().ok()?);
    let days = days_from_civil(year, month, day);
    // 2026-02-30 would come out as 2026-03-02.
    (civil_from_days(days) == (year, month, day)).then_some(days)
}

// ---------------------------------------------------------------------------
// What the page sends

/// What today holds, as the page reads it. Mirrors `DaySummary` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaySummary {
    /// The page's today, "YYYY-MM-DD".
    pub day: String,
    /// Tasks due today (not the overdue ones).
    pub tasks: u32,
    pub overdue: u32,
    /// Calendar events on that day, all-day ones included.
    pub events: u32,
    /// At most four short lines in the day's order, such as "09:00 Stand-up".
    #[serde(default)]
    pub items: Vec<String>,
}

impl DaySummary {
    /// As it is kept: a day that is a date, at most four items of at most 80
    /// characters each, every one a single trimmed line. `None` when the day
    /// is not a date.
    fn tidied(self) -> Option<DaySummary> {
        parse_day(&self.day)?;
        let items = self.items.iter().map(|item| clip(&one_line(item), MAX_ITEM)).filter(|item| !item.is_empty()).take(MAX_ITEMS).collect();
        Some(DaySummary { items, ..self })
    }
}

/// Control characters (a line break among them) become spaces, and the ends are trimmed.
fn one_line(text: &str) -> String {
    text.chars().map(|character| if character.is_control() { ' ' } else { character }).collect::<String>().trim().to_string()
}

/// At most `most` characters, the last of them "…" when some had to go.
fn clip(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let kept: String = text.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

// ---------------------------------------------------------------------------
// When to show it

/// What the clock says about today's summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    /// Nothing more today: switched off, or shown already.
    Idle,
    /// Not yet: before the set time, or no summary for today in hand.
    Wait,
    Show,
    /// The four hours went by without one: today counts as shown, silently.
    PassOver,
}

/// Decides about today's summary at `now`. `at` is the set time in minutes
/// after midnight, `shown_for` the day the last one was shown for, `fresh`
/// whether the summary in hand may be used (made from a sync of this run or
/// waking, or the waiting for one is over). The four hours do not reach past
/// midnight: a new day has a summary of its own, at its own set time.
fn decide(now: LocalTime, enabled: bool, at: u16, shown_for: Option<&str>, summary: Option<&DaySummary>, fresh: bool) -> Decision {
    let today = format_day(now.day);
    if !enabled || shown_for == Some(today.as_str()) {
        return Decision::Idle;
    }
    let minute = now.minute();
    if minute < at {
        return Decision::Wait;
    }
    if minute >= at.saturating_add(WINDOW_MINUTES) {
        return Decision::PassOver;
    }
    match summary {
        Some(summary) if summary.day == today && fresh => Decision::Show,
        _ => Decision::Wait,
    }
}

/// What the thread does about a decision, by whether Windows' notifications
/// can be used at all this run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Nothing,
    /// Shows it, and today counts as shown (also should Windows refuse this one).
    Show,
    /// It is time, but there is no way to show it: said once in the log, and
    /// today counts as shown, rather than deciding the same every 30 seconds
    /// until the four hours are over.
    CannotShow,
    /// Today counts as shown, silently.
    PassOver,
}

fn act(decision: Decision, can_show: bool) -> Act {
    match decision {
        Decision::Show if can_show => Act::Show,
        Decision::Show => Act::CannotShow,
        Decision::PassOver => Act::PassOver,
        Decision::Idle | Decision::Wait => Act::Nothing,
    }
}

/// Whether the summary in hand may be used at `now`: the tasks it was made
/// from were synced `since` the start or the last waking, or two minutes have
/// gone by since then, and the copy on disk will do.
fn is_fresh(synced: Option<u64>, since: u64, now: u64) -> bool {
    synced.is_some_and(|synced| synced >= since) || now >= since + FRESH_WAIT
}

/// How long the thread sleeps: until the set time when it is ahead today, a tick at most.
fn wait_for(now: Option<LocalTime>, at: u16) -> Duration {
    let until = now.and_then(|now| (u64::from(at) * MINUTE).checked_sub(now.ms_of_day)).filter(|until| *until > 0);
    until.map_or(TICK, |until| Duration::from_millis(until).min(TICK)).max(Duration::from_millis(50))
}

// ---------------------------------------------------------------------------
// What it says

/// "1 task", "4 tasks".
fn counted(count: u32, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// "Today: 4 tasks, 2 events", "Today: 3 tasks", "Today: 1 event", or "Nothing due today".
fn title(summary: &DaySummary) -> String {
    match (summary.tasks, summary.events) {
        (0, 0) => "Nothing due today".to_string(),
        (tasks, 0) => format!("Today: {}", counted(tasks, "task")),
        (0, events) => format!("Today: {}", counted(events, "event")),
        (tasks, events) => format!("Today: {}, {}", counted(tasks, "task"), counted(events, "event")),
    }
}

/// The items in one line, then how many are overdue, when any are.
fn lines(summary: &DaySummary) -> Vec<String> {
    let mut lines = Vec::new();
    if !summary.items.is_empty() {
        lines.push(clip(&summary.items.join(" · "), MAX_LINE));
    }
    if summary.overdue > 0 {
        lines.push(format!("{} overdue", summary.overdue));
    }
    lines
}

/// Quiet and not staying: it goes to the notification centre after a few
/// seconds, and it is not a reminder. A click on it shows the day.
fn summary_toast(summary: &DaySummary, tag: &str, look: Look) -> Toast {
    Toast {
        tag: tag.into(),
        title: look.title(title(summary)),
        lines: lines(summary),
        attribution: look.attribution(),
        launch: "open".into(),
        buttons: Vec::new(),
        stays: false,
        quiet: true,
    }
}

/// "Show it now" before the page has sent a summary.
fn nothing_yet_toast(look: Look) -> Toast {
    Toast {
        tag: TEST_TAG.into(),
        title: look.title(NOTHING_YET.0.to_string()),
        lines: vec![NOTHING_YET.1.to_string()],
        attribution: look.attribution(),
        launch: "open".into(),
        buttons: Vec::new(),
        stays: false,
        quiet: true,
    }
}

// ---------------------------------------------------------------------------
// What is kept on disk

/// `summary.json` in the cache folder: `{"version":1,"shownFor":"2026-11-15"}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Store {
    version: u32,
    /// The day the last summary was shown for, or passed over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shown_for: Option<String>,
}

/// What `summary.json` says. No file: nothing shown yet. A file that cannot
/// be read, or of another version, is kept aside under another name
/// (`summary.unreadable.json`, as the settings file is), so that the next
/// save does not write over it, and today's summary may come again.
fn load(path: &Path) -> Store {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Store::default(),
        Err(error) => return set_aside(path, &format!("could not be read ({})", error.kind())),
    };
    match serde_json::from_str::<Store>(text.trim_start_matches('\u{feff}')) {
        // A day that is no date is no day shown for: the file itself is fine.
        Ok(store) if store.version == STORE_VERSION => Store { shown_for: store.shown_for.filter(|day| parse_day(day).is_some()), ..store },
        Ok(store) => set_aside(path, &format!("is of version {}", store.version)),
        Err(_) => set_aside(path, "is not valid"),
    }
}

/// Moves a `summary.json` that cannot be used out of the way and starts
/// afresh. `why` names the kind of the problem only.
fn set_aside(path: &Path, why: &str) -> Store {
    match settings::keep_aside(path) {
        Ok(kept) => {
            let name = kept.file_name().unwrap_or_default().to_string_lossy();
            eprintln!("summary: {} {why}; kept as {}", path.display(), kept.display());
            diagnostics::warn("summary", &format!("summary.json {why}; kept as {name}, starting afresh"));
        }
        Err(error) => {
            eprintln!("summary: {} {why}, and could not be kept aside: {error}", path.display());
            diagnostics::warn("summary", &format!("summary.json {why}, and could not be kept aside ({}); starting afresh", error.kind()));
        }
    }
    Store::default()
}

/// Written to a file beside it first and then put in its place.
fn save(path: &Path, store: &Store) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string(store).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

// ---------------------------------------------------------------------------
// The thread

/// Asked of the thread from elsewhere.
enum Request {
    Toast(ToastEvent),
    /// The settings screen's "Show it now".
    Test,
}

struct State {
    enabled: bool,
    /// The set time, in minutes after midnight.
    at: u16,
    summary: Option<DaySummary>,
    /// When the tasks the summary was made from were last synced (Unix ms), as the page says.
    synced: Option<u64>,
    store: Store,
    path: PathBuf,
    requests: Vec<Request>,
    /// Something changed: look again now.
    stirred: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn ask(&self, request: Request) {
        self.lock().requests.push(request);
        self.wake.notify_one();
    }

    fn stir(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        change(&mut state);
        state.stirred = true;
        drop(state);
        self.wake.notify_one();
    }
}

/// The morning summary, as the rest of the app sees it.
pub struct Summary {
    shared: Arc<Shared>,
}

impl Summary {
    /// Reads `summary.json` and starts the thread. `app_id` is the app ID
    /// Windows knows Tickpane by, as for the reminders.
    pub fn start(app: &AppHandle, path: PathBuf, app_id: String, enabled: bool, minutes: u16) -> Summary {
        let store = load(&path);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                enabled,
                at: crate::settings::summary_minutes(minutes),
                summary: None,
                synced: None,
                store,
                path,
                requests: Vec::new(),
                stirred: false,
            }),
            wake: Condvar::new(),
        });
        let (thread_app, thread_shared) = (app.clone(), shared.clone());
        let started = std::thread::Builder::new()
            .name("summary".into())
            .spawn(move || run(thread_app, thread_shared, app_id, now_ms(), Look::of_this_run()));
        if let Err(error) = started {
            eprintln!("summary: could not start: {error}");
            diagnostics::warn("summary", &format!("the morning summary could not start ({error})"));
        }
        Summary { shared }
    }

    /// The switch and the time from the settings.
    pub fn configure(&self, enabled: bool, minutes: u16) {
        let at = crate::settings::summary_minutes(minutes);
        self.shared.stir(|state| {
            state.enabled = enabled;
            state.at = at;
        });
    }

    /// Today's summary as the page reads it, and when the tasks it was made
    /// from were synced. Without one but with a sync time (or with one whose
    /// day is not a date), the summary in hand stays, and is known to be as
    /// new as `synced_at`. Without either (no source connected, nothing read
    /// yet), the summary in hand is forgotten: it may be of a source no longer
    /// in use, and none is shown until the page sends one again.
    pub fn set_summary(&self, summary: Option<DaySummary>, synced_at: Option<u64>) {
        let forget = summary.is_none() && synced_at.is_none();
        let summary = summary.and_then(DaySummary::tidied);
        self.shared.stir(|state| {
            if forget {
                state.summary = None;
            } else if let Some(summary) = summary {
                state.summary = Some(summary);
            }
            state.synced = synced_at;
        });
    }

    /// Shows the summary in hand now, for a try, from the settings screen.
    pub fn test(&self) {
        self.shared.ask(Request::Test);
    }
}

/// The thread: everything Windows' notifications need is made and used here.
fn run(app: AppHandle, shared: Arc<Shared>, app_id: String, started: u64, look: Look) {
    toasts::init_thread();
    let events = shared.clone();
    let mut toaster = match Toaster::new(&app_id, GROUP, move |event| events.ask(Request::Toast(event))) {
        Ok(mut toaster) => {
            // An earlier run's summary can no longer be answered.
            toaster.clear();
            Some(toaster)
        }
        Err(error) => {
            eprintln!("summary: Windows notifications could not be used: {error}");
            None
        }
    };
    // Since when a summary counts as fresh: the start, or the last waking.
    let mut since = started;
    let mut last_tick = started;

    loop {
        let now = now_ms();
        if now > last_tick + TICK.as_millis() as u64 + GAP {
            // Asleep, or the clock put forward: what the page counted before may be old news.
            since = now;
        }
        last_tick = now;
        let clock = local_clock().at(now);

        let (requests, decision, summary, at) = {
            let mut state = shared.lock();
            state.stirred = false;
            let fresh = is_fresh(state.synced, since, now);
            let decision = clock.map_or(Decision::Wait, |clock| decide(clock, state.enabled, state.at, state.store.shown_for.as_deref(), state.summary.as_ref(), fresh));
            (std::mem::take(&mut state.requests), decision, state.summary.clone(), state.at)
        };

        for request in requests {
            match request {
                Request::Toast(ToastEvent::Activated { tag, .. }) => {
                    if let Some(toaster) = &mut toaster {
                        toaster.forget(&tag);
                    }
                    show_day(&app);
                }
                Request::Toast(ToastEvent::Failed { tag, error }) => {
                    eprintln!("summary: Windows could not show the notification {tag}: {error}");
                    if let Some(toaster) = &mut toaster {
                        toaster.forget(&tag);
                    }
                }
                Request::Test => {
                    let toast = summary.as_ref().map_or_else(|| nothing_yet_toast(look), |summary| summary_toast(summary, TEST_TAG, look));
                    let result = match &mut toaster {
                        Some(toaster) => toaster.show(&toast),
                        None => Err("Windows notifications could not be used.".to_string()),
                    };
                    if let Err(error) = result {
                        eprintln!("summary: the summary could not be shown for a try: {error}");
                    }
                }
            }
        }

        let mark = match (act(decision, toaster.is_some()), &mut toaster, &summary) {
            (Act::Show, Some(toaster), Some(summary)) => {
                match toaster.show(&summary_toast(summary, TAG, look)) {
                    Ok(()) => diagnostics::info("summary", &format!("shown: {} tasks, {} events, {} overdue", summary.tasks, summary.events, summary.overdue)),
                    // Once a day all the same: not tried again every half minute.
                    Err(error) => {
                        eprintln!("summary: could not show the morning summary: {error}");
                        diagnostics::warn("summary", &format!("the morning summary could not be shown ({error})"));
                    }
                }
                true
            }
            (Act::CannotShow, _, _) => {
                diagnostics::warn("summary", "the morning summary could not be shown: Windows notifications could not be used");
                true
            }
            (Act::PassOver, _, _) => {
                diagnostics::info("summary", "not shown today: its four hours went by without a summary of the day");
                true
            }
            _ => false,
        };

        let mut state = shared.lock();
        if let (true, Some(clock)) = (mark, clock) {
            state.store = Store { version: STORE_VERSION, shown_for: Some(format_day(clock.day)) };
            if let Err(error) = save(&state.path, &state.store) {
                eprintln!("summary: could not save {}: {error}", state.path.display());
            }
        }
        let wait = wait_for(clock, at);
        if state.requests.is_empty() && !state.stirred {
            drop(shared.wake.wait_timeout_while(state, wait, |state| state.requests.is_empty() && !state.stirred));
        }
    }
}

/// The widget in front of the windows, showing the day. The window belongs to the main thread.
fn show_day(app: &AppHandle) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || app::show_day(&handle)) {
        eprintln!("summary: could not bring the widget to the front: {error}");
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// The commands

/// The widget's page hands over today's summary, and when the tasks it was
/// made from were synced. No `summary` with a sync time: the one handed over
/// last stays. Neither: it is forgotten (`Summary::set_summary`).
#[tauri::command]
pub fn set_day_summary(app: AppHandle, summary: Option<DaySummary>, synced_at: Option<u64>) {
    app.state::<Summary>().set_summary(summary, synced_at);
}

/// Switches the morning summary on or off and sets its time, in minutes after midnight.
#[tauri::command]
pub fn set_morning_summary(app: AppHandle, enabled: bool, minutes: u16) {
    app::set_morning_summary(&app, enabled, minutes);
}

/// Shows the morning summary now, for a try, from the settings screen.
#[tauri::command]
pub fn test_morning_summary(app: AppHandle) {
    app.state::<Summary>().test();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-15.
    fn today() -> i64 {
        parse_day("2026-11-15").unwrap()
    }

    /// Today at hh:mm.
    fn clock(hour: u64, minute: u64) -> LocalTime {
        LocalTime { day: today(), ms_of_day: hour * 3_600_000 + minute * MINUTE }
    }

    fn summary(day: &str, tasks: u32, events: u32, overdue: u32, items: &[&str]) -> DaySummary {
        DaySummary { day: day.into(), tasks, overdue, events, items: items.iter().map(|item| item.to_string()).collect() }
    }

    fn of_today() -> DaySummary {
        summary("2026-11-15", 4, 2, 1, &["09:00 Stand-up", "Buy milk"])
    }

    const EIGHT: u16 = 480;

    #[test]
    fn before_the_time_it_waits_and_at_the_time_it_shows() {
        let ready = of_today();
        assert_eq!(decide(clock(7, 59), true, EIGHT, None, Some(&ready), true), Decision::Wait);
        assert_eq!(decide(clock(8, 0), true, EIGHT, None, Some(&ready), true), Decision::Show);
        // Shown yesterday: today is another day.
        assert_eq!(decide(clock(8, 0), true, EIGHT, Some("2026-11-14"), Some(&ready), true), Decision::Show);
    }

    #[test]
    fn within_four_hours_of_the_time_it_still_shows_and_after_them_today_is_passed_over() {
        let ready = of_today();
        // Woken at 11:59, or Tickpane started then: still in time.
        assert_eq!(decide(clock(11, 59), true, EIGHT, None, Some(&ready), true), Decision::Show);
        assert_eq!(decide(clock(12, 0), true, EIGHT, None, Some(&ready), true), Decision::PassOver);
        // Passed over too with no summary in hand.
        assert_eq!(decide(clock(15, 30), true, EIGHT, None, None, false), Decision::PassOver);
        // The four hours do not reach past midnight: a late time has only the rest of its day.
        let late = 23 * 60;
        assert_eq!(decide(clock(23, 59), true, late, None, Some(&ready), true), Decision::Show);
        assert_eq!(decide(LocalTime { day: today() + 1, ms_of_day: 30 * MINUTE }, true, late, Some("2026-11-14"), None, true), Decision::Wait);
    }

    #[test]
    fn once_shown_or_passed_over_today_nothing_more_comes_and_off_is_off() {
        let ready = of_today();
        assert_eq!(decide(clock(9, 0), true, EIGHT, Some("2026-11-15"), Some(&ready), true), Decision::Idle);
        assert_eq!(decide(clock(13, 0), true, EIGHT, Some("2026-11-15"), None, false), Decision::Idle);
        // Switched off: neither shown nor passed over.
        assert_eq!(decide(clock(9, 0), false, EIGHT, None, Some(&ready), true), Decision::Idle);
        assert_eq!(decide(clock(13, 0), false, EIGHT, None, Some(&ready), true), Decision::Idle);
    }

    #[test]
    fn a_summary_for_another_day_is_waited_past() {
        let yesterday = summary("2026-11-14", 3, 0, 0, &[]);
        assert_eq!(decide(clock(8, 30), true, EIGHT, None, Some(&yesterday), true), Decision::Wait);
        // Until the page sends today's, or the four hours are over.
        assert_eq!(decide(clock(8, 30), true, EIGHT, None, Some(&of_today()), true), Decision::Show);
        assert_eq!(decide(clock(12, 0), true, EIGHT, None, Some(&yesterday), true), Decision::PassOver);
    }

    #[test]
    fn a_summary_made_from_the_copy_on_disk_waits_for_a_sync_or_two_minutes() {
        let ready = of_today();
        // Not fresh yet: no sync of this run, and less than two minutes since the start.
        assert_eq!(decide(clock(8, 1), true, EIGHT, None, Some(&ready), false), Decision::Wait);
        // What the thread counts as fresh: a sync since the start (or the last waking).
        let (started, synced_before) = (1_000_000, 999_000);
        assert!(!is_fresh(Some(synced_before), started, started + MINUTE));
        assert!(!is_fresh(None, started, started + FRESH_WAIT - 1));
        assert!(is_fresh(Some(started + 5_000), started, started + 6_000));
        // The two minutes are over: the one in hand will do.
        assert!(is_fresh(Some(synced_before), started, started + FRESH_WAIT));
        assert!(is_fresh(None, started, started + FRESH_WAIT));
        assert_eq!(decide(clock(8, 2), true, EIGHT, None, Some(&ready), true), Decision::Show);
    }

    #[test]
    fn the_thread_sleeps_until_the_time_a_tick_at_most() {
        assert_eq!(wait_for(Some(clock(7, 59)), EIGHT), Duration::from_secs(30));
        let almost = LocalTime { day: today(), ms_of_day: 8 * 3_600_000 - 12_000 };
        assert_eq!(wait_for(Some(almost), EIGHT), Duration::from_secs(12));
        // At or after the time, and without a clock: a tick.
        assert_eq!(wait_for(Some(clock(8, 0)), EIGHT), TICK);
        assert_eq!(wait_for(Some(clock(9, 0)), EIGHT), TICK);
        assert_eq!(wait_for(None, EIGHT), TICK);
    }

    #[test]
    fn the_title_counts_tasks_and_events_in_words() {
        assert_eq!(title(&summary("2026-11-15", 4, 2, 0, &[])), "Today: 4 tasks, 2 events");
        assert_eq!(title(&summary("2026-11-15", 1, 1, 0, &[])), "Today: 1 task, 1 event");
        assert_eq!(title(&summary("2026-11-15", 3, 0, 0, &[])), "Today: 3 tasks");
        assert_eq!(title(&summary("2026-11-15", 0, 2, 0, &[])), "Today: 2 events");
        assert_eq!(title(&summary("2026-11-15", 0, 1, 0, &[])), "Today: 1 event");
        assert_eq!(title(&summary("2026-11-15", 0, 0, 5, &[])), "Nothing due today");
    }

    #[test]
    fn the_notification_names_the_items_and_the_overdue_quietly() {
        let toast = summary_toast(&of_today(), TAG, Look::default());
        assert_eq!((toast.tag.as_str(), toast.title.as_str()), ("~summary", "Today: 4 tasks, 2 events"));
        assert_eq!(toast.lines, ["09:00 Stand-up · Buy milk", "1 overdue"]);
        // Quiet and not staying, also in a release build, and without buttons.
        assert!(toast.quiet && !toast.stays && toast.buttons.is_empty() && toast.attribution.is_none());
        assert_eq!(toast.launch, "open");
        // No items, nothing overdue: the title alone.
        assert!(summary_toast(&summary("2026-11-15", 0, 0, 0, &[]), TAG, Look::default()).lines.is_empty());
        assert_eq!(summary_toast(&summary("2026-11-15", 0, 0, 2, &[]), TAG, Look::default()).lines, ["2 overdue"]);
        // A test run says so.
        let labelled = summary_toast(&of_today(), TEST_TAG, Look { labelled: true, quiet: true });
        assert_eq!((labelled.tag.as_str(), labelled.title.as_str()), ("~summary-test", "[Test] Today: 4 tasks, 2 events"));
        assert!(labelled.attribution.is_some());
        // Before the page has sent one.
        let nothing = nothing_yet_toast(Look::default());
        assert_eq!(nothing.title, "Nothing to sum up yet");
        assert_eq!(nothing.lines, ["Tickpane has not read your tasks today."]);
        assert!(nothing.quiet && !nothing.stays && nothing.tag == TEST_TAG);
    }

    #[test]
    fn the_line_of_items_is_cut_to_about_120_characters() {
        let long = "x".repeat(70);
        let many = summary("2026-11-15", 3, 0, 0, &[&long, &long, "short"]);
        let line = &lines(&many)[0];
        assert_eq!(line.chars().count(), 120);
        assert!(line.ends_with('…'));
        assert_eq!(lines(&summary("2026-11-15", 1, 0, 0, &["Buy milk"])), ["Buy milk"]);
    }

    #[test]
    fn what_the_page_sends_is_checked_and_trimmed() {
        let page: DaySummary = serde_json::from_str(
            r#"{"day":"2026-11-15","tasks":5,"overdue":0,"events":1,"items":["  09:00 Stand-up ","Call\nthe bank","","four","five","six"]}"#,
        )
        .unwrap();
        let kept = page.tidied().unwrap();
        assert_eq!(kept.items, ["09:00 Stand-up", "Call the bank", "four", "five"]);
        // Each item at most 80 characters.
        let long = summary("2026-11-15", 1, 0, 0, &[&"y".repeat(200)]).tidied().unwrap();
        assert_eq!(long.items[0].chars().count(), 80);
        assert!(long.items[0].ends_with('…'));
        // A day that is not a date is not kept; nor are items left out by the page an error.
        for odd in ["", "today", "2026-11-31", "2026-1-15", "15-11-2026", "2026-11-15T00:00"] {
            assert!(summary(odd, 1, 0, 0, &[]).tidied().is_none(), "{odd}");
        }
        let bare: DaySummary = serde_json::from_str(r#"{"day":"2026-11-15","tasks":0,"overdue":0,"events":0}"#).unwrap();
        assert!(bare.items.is_empty());
    }

    #[test]
    fn a_summary_without_one_keeps_the_last_and_takes_the_sync_time() {
        let shared = Arc::new(Shared {
            state: Mutex::new(State { enabled: true, at: EIGHT, summary: None, synced: None, store: Store::default(), path: PathBuf::new(), requests: Vec::new(), stirred: false }),
            wake: Condvar::new(),
        });
        let summaries = Summary { shared: shared.clone() };
        let held = || {
            let state = shared.lock();
            (state.summary.clone(), state.synced)
        };
        summaries.set_summary(Some(of_today()), Some(10));
        summaries.set_summary(None, Some(20));
        assert_eq!(held(), (Some(of_today()), Some(20)));
        // One whose day is not a date changes nothing but the sync time.
        summaries.set_summary(Some(summary("someday", 9, 9, 9, &[])), Some(30));
        assert_eq!(held(), (Some(of_today()), Some(30)));
        summaries.set_summary(Some(summary("someday", 9, 9, 9, &[])), None);
        assert_eq!(held(), (Some(of_today()), None));
        // Neither a summary nor a sync time: no source in use, or nothing read
        // yet. The one in hand may be of another source: it is forgotten.
        summaries.set_summary(None, None);
        assert_eq!(held(), (None, None));
        // And none comes back until the page sends one.
        summaries.set_summary(None, Some(40));
        assert_eq!(held(), (None, Some(40)));
        summaries.set_summary(Some(of_today()), Some(50));
        assert_eq!(held(), (Some(of_today()), Some(50)));
        summaries.configure(false, 2_000);
        let state = shared.lock();
        assert_eq!((state.enabled, state.at, state.stirred), (false, 480, true));
    }

    #[test]
    fn the_day_shown_for_is_kept_on_disk_and_an_unreadable_file_is_kept_aside() {
        let folder = std::env::temp_dir().join(format!("tickpane-summary-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = folder.join("summary.json");
        assert_eq!(load(&path), Store::default());
        let store = Store { version: STORE_VERSION, shown_for: Some("2026-11-15".into()) };
        save(&path, &store).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"version":1,"shownFor":"2026-11-15"}"#);
        assert_eq!(load(&path), store);
        assert!(!folder.join("summary.json.tmp").exists());
        // Not JSON, another version, or not this shape: kept aside under a name of its own each, not written over.
        let odd = ["not json", r#"{"version":2,"shownFor":"2026-11-15"}"#, r#"{"version":1,"shownFor":7}"#, "[]"];
        for text in odd {
            fs::write(&path, text).unwrap();
            assert_eq!(load(&path), Store::default(), "{text}");
            assert!(!path.exists(), "{text} was kept aside");
        }
        for (number, text) in odd.iter().enumerate() {
            let name = if number == 0 { "summary.unreadable.json".to_string() } else { format!("summary.unreadable-{}.json", number + 1) };
            assert_eq!(fs::read_to_string(folder.join(&name)).unwrap(), *text, "{name}");
        }
        // A day that is no date: the file is fine, and says nothing was shown.
        fs::write(&path, r#"{"version":1,"shownFor":"yesterday"}"#).unwrap();
        assert_eq!(load(&path).shown_for, None);
        assert!(path.exists());
        // One written with a byte order mark reads as it is.
        fs::write(&path, "\u{feff}{\"version\":1,\"shownFor\":\"2026-11-15\"}").unwrap();
        assert_eq!(load(&path), store);
        // One that cannot be read at all (here: a folder by its name) is not taken for none.
        let blocked = folder.join("blocked");
        fs::create_dir_all(blocked.join("summary.json")).unwrap();
        assert_eq!(load(&blocked.join("summary.json")), Store::default());
        assert!(blocked.join("summary.unreadable.json").is_dir(), "kept aside as well");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn without_windows_notifications_the_day_is_marked_once_rather_than_decided_again() {
        assert_eq!(act(Decision::Show, true), Act::Show);
        assert_eq!(act(Decision::Show, false), Act::CannotShow);
        assert_eq!(act(Decision::PassOver, false), Act::PassOver);
        assert_eq!(act(Decision::Wait, false), Act::Nothing);
        assert_eq!(act(Decision::Idle, true), Act::Nothing);
        // Marked, the next look at the clock is idle for the rest of the day.
        let ready = of_today();
        let marked = format_day(clock(8, 0).day);
        assert_eq!(decide(clock(8, 0), true, EIGHT, None, Some(&ready), true), Decision::Show);
        assert_eq!(decide(clock(8, 1), true, EIGHT, Some(&marked), Some(&ready), true), Decision::Idle);
    }

    /// Europe/Bucharest's wall clock at a UTC instant in 2026: +02:00, and
    /// +03:00 from 29 March 01:00 UTC to 25 October 01:00 UTC.
    fn bucharest(ms: u64) -> LocalTime {
        let spring = parse_day("2026-03-29").unwrap() as u64 * DAY_MS + 3_600_000;
        let autumn = parse_day("2026-10-25").unwrap() as u64 * DAY_MS + 3_600_000;
        let offset = if (spring..autumn).contains(&ms) { 3 } else { 2 } * 3_600_000;
        let local = ms + offset;
        LocalTime { day: (local / DAY_MS) as i64, ms_of_day: local % DAY_MS }
    }

    /// Looks at the clock every 30 seconds from `from` to `to` (UTC ms), as the
    /// thread does, with a summary of each day in hand; returns the local
    /// times it was shown or passed over at.
    fn run_through(from: u64, to: u64, at: u16) -> Vec<(String, u64, Decision)> {
        let mut shown_for: Option<String> = None;
        let mut marked = Vec::new();
        let mut now = from;
        while now < to {
            let local = bucharest(now);
            let ready = summary(&format_day(local.day), 1, 0, 0, &[]);
            let decision = decide(local, true, at, shown_for.as_deref(), Some(&ready), true);
            if matches!(decision, Decision::Show | Decision::PassOver) {
                shown_for = Some(format_day(local.day));
                marked.push((format_day(local.day), local.ms_of_day / MINUTE, decision));
            }
            now += TICK.as_millis() as u64;
        }
        marked
    }

    #[test]
    fn on_the_days_the_clocks_change_it_shows_once_at_the_wall_clock_s_time() {
        let day = |date: &str| parse_day(date).unwrap() as u64 * DAY_MS;
        // Spring forward (29 March: 03:00 becomes 04:00). At 08:00 as any day, once a day.
        let marked = run_through(day("2026-03-28"), day("2026-03-31"), EIGHT);
        assert_eq!(marked, [("2026-03-28".to_string(), 480, Decision::Show), ("2026-03-29".to_string(), 480, Decision::Show), ("2026-03-30".to_string(), 480, Decision::Show)]);
        // Set inside the hour that does not happen (03:30): shown as the clock leaves it, at 04:00.
        let skipped = run_through(day("2026-03-28"), day("2026-03-30"), 210);
        assert_eq!(skipped, [("2026-03-28".to_string(), 210, Decision::Show), ("2026-03-29".to_string(), 240, Decision::Show)]);
        // Fall back (25 October: 04:00 becomes 03:00 again). Set inside the hour that happens twice: once only.
        let twice = run_through(day("2026-10-24"), day("2026-10-27"), 210);
        assert_eq!(twice, [("2026-10-24".to_string(), 210, Decision::Show), ("2026-10-25".to_string(), 210, Decision::Show), ("2026-10-26".to_string(), 210, Decision::Show)]);
        let eight = run_through(day("2026-10-24"), day("2026-10-27"), EIGHT);
        assert_eq!(eight.iter().map(|(day, minute, _)| (day.as_str(), *minute)).collect::<Vec<_>>(), [("2026-10-24", 480), ("2026-10-25", 480), ("2026-10-26", 480)]);
        // The four hours are counted on the wall clock: on the short day too, a summary set for 03:30 may come until 07:30.
        assert_eq!(decide(LocalTime { day: parse_day("2026-03-29").unwrap(), ms_of_day: 7 * 3_600_000 + 29 * MINUTE }, true, 210, None, None, true), Decision::Wait);
        assert_eq!(decide(LocalTime { day: parse_day("2026-03-29").unwrap(), ms_of_day: 7 * 3_600_000 + 30 * MINUTE }, true, 210, None, None, true), Decision::PassOver);
    }

    #[test]
    fn dates_are_written_and_read_as_the_page_writes_them() {
        assert_eq!(format_day(0), "1970-01-01");
        assert_eq!(parse_day("1970-01-01"), Some(0));
        assert_eq!(format_day(today()), "2026-11-15");
        assert_eq!(parse_day("2024-02-29").map(format_day).as_deref(), Some("2024-02-29"));
        assert_eq!(parse_day("2025-02-29"), None);
        // The PC's clock says some day for now, and the UTC day stands in should it not.
        let clock = local_clock();
        let now = now_ms();
        let day = clock.day(now);
        assert!((day - (now / DAY_MS) as i64).abs() <= 1);
        assert_eq!(LocalClock { zone: None }.day(now), (now / DAY_MS) as i64);
    }
}
