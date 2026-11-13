//! Reminders: a Windows notification when a task with a time of day comes due.
//!
//! The widget's page works out when each task is due, with the rules its
//! lists use (fixed time zones, floating times, daylight saving), and hands
//! that list over (`set_schedule`). This module only keeps time. Its thread
//! wakes when a reminder is due, checks the tasks as they are at that moment,
//! so that one completed or moved meanwhile is not announced, and shows the
//! notification through `toasts`. The page's own timers would not do:
//! WebView2 slows them down in a page that is hidden or covered.
//!
//! Each occurrence is announced once. What was announced is kept on disk, so
//! a restart does not repeat it, and a repeating task's next date is a new
//! occurrence. What came due while the PC slept or Tickpane was not running
//! is not shown one by one afterwards: the reminders of the last three hours
//! are named in one notification, and older ones only show as overdue.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::app;
use crate::diagnostics;
use crate::source;
use crate::sync::{Occurrence, SyncEngine};
use crate::toasts::{self, Status, Toast, ToastEvent, Toaster};
use crate::todoist;

const MINUTE: u64 = 60_000;
/// A reminder still shows when it is this late: a thread woken a moment
/// late, a list of tasks that arrived just after the time.
const GRACE: u64 = 2 * MINUTE;
/// Reminders missed while the PC slept or Tickpane was not running are named
/// together afterwards when they came due this recently.
const MISSED_WINDOW: u64 = 3 * 60 * MINUTE;
/// The thread looks at the clock at least this often.
const TICK: Duration = Duration::from_secs(30);
/// The clock jumping on by this much more than the thread slept means the PC
/// was asleep (or its clock was put forward).
const GAP: u64 = 90_000;
/// After such a time, how long the first sync is waited for before what was
/// missed is decided: a task added meanwhile on the phone counts too.
const SETTLE: u64 = 2 * MINUTE;
/// After Tickpane starts, how long a reminder may wait for the first sync, so
/// that it is not announced from the copy on disk alone.
const FIRST_SYNC_WAIT: u64 = MINUTE;
/// How long "Snooze" puts a reminder off.
const SNOOZE: u64 = 10 * MINUTE;
/// Occurrences announced or passed over are remembered this long.
const SEEN_KEPT: u64 = 3 * 24 * 60 * MINUTE;
/// How often the moment Tickpane was last running is written down.
const ALIVE_EVERY: u64 = 5 * MINUTE;
/// The most tasks taken from the page.
const MAX_ENTRIES: usize = 1_000;
/// Every notification of Tickpane's is in this group.
const GROUP: &str = "reminders";
/// The tag of the notification that names what was missed. A reminder's tag
/// is its task's id, which never has a "~" (`todoist::is_id`).
const MISSED_TAG: &str = "~missed";
/// The tag of the notification the settings screen sends for a try.
const TEST_TAG: &str = "~test";
const STORE_VERSION: u32 = 1;

/// One task with a time of day, as the page hands it over. Mirrors
/// `ReminderEntry` in src/lib/reminders.ts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    /// The due date as Todoist gives it (`todoist::moment_of`), which tells one
    /// occurrence of a repeating task from the next.
    pub due: String,
    /// When it is due, in Unix milliseconds, as the page reads the due date.
    pub at: u64,
    /// The task's name as plain text.
    pub title: String,
    /// The time of day as the page writes it, such as "9:30".
    pub time: String,
    #[serde(default)]
    pub project: Option<String>,
}

impl Entry {
    fn key(&self) -> String {
        format!("{}|{}", self.id, self.due)
    }

    /// The line under the title: when, and in which project.
    fn detail(&self) -> String {
        match self.project.as_deref().map(str::trim) {
            Some(project) if !project.is_empty() => format!("{} · {project}", self.time),
            _ => self.time.clone(),
        }
    }

    /// Whether it can be used at all: a task id fit for a notification's tag, a date, a time.
    fn usable(&self) -> bool {
        todoist::is_id(&self.id) && !self.due.is_empty() && self.due.len() <= 40 && self.at > 0
    }

    fn tidied(self) -> Entry {
        let clip = |text: &str, most: usize| -> String { text.trim().chars().take(most).collect() };
        let title = clip(&self.title, 200);
        Entry {
            title: if title.is_empty() { "A task".to_string() } else { title },
            time: clip(&self.time, 40),
            project: self.project.as_deref().map(|project| clip(project, 120)),
            ..self
        }
    }
}

/// What is kept on disk, next to the cache (`reminders.json`).
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    version: u32,
    /// Occurrences announced or passed over, each with when it was due (Unix ms).
    seen: HashMap<String, u64>,
    /// Reminders put off with "Snooze", to show again.
    snoozed: Vec<Snooze>,
    /// When Tickpane was last known to be running (Unix ms): where a time in
    /// which it could not show reminders begins.
    alive: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Snooze {
    entry: Entry,
    until: u64,
}

fn load(path: &Path) -> Store {
    let Ok(text) = fs::read_to_string(path) else {
        return Store::default();
    };
    match serde_json::from_str::<Store>(&text) {
        Ok(store) if store.version == STORE_VERSION => store,
        Ok(_) => Store::default(),
        Err(error) => {
            eprintln!("reminders: ignoring unreadable {}: {error}", path.display());
            Store::default()
        }
    }
}

fn save(path: &Path, store: &Store) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string(store).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

/// Why nothing could be shown for a while.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Away {
    NotRunning,
    Asleep,
}

/// A time in which no reminder could be shown, from its first moment
/// (excluded) to its last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Downtime {
    from: u64,
    to: u64,
    away: Away,
}

impl Downtime {
    fn covers(&self, moment: u64) -> bool {
        moment > self.from && moment <= self.to
    }
}

/// What to do now, worked out from the clock alone.
#[derive(Debug, Default, PartialEq)]
struct Plan {
    /// To show now, each on its own; `true` for one coming back from a snooze.
    show: Vec<(Entry, bool)>,
    /// Came due while nothing could be shown: named together.
    missed: Vec<Entry>,
    /// Passed over: their moment went by before Tickpane knew of them, or long ago.
    pass: Vec<Entry>,
    /// Snoozes dealt with, shown or not.
    unsnoozed: Vec<String>,
    /// When to look again (Unix ms), if anything is waiting.
    next: Option<u64>,
}

impl Plan {
    fn wake_at(&mut self, at: u64) {
        self.next = Some(self.next.map_or(at, |next| next.min(at)));
    }
}

/// Decides, for every reminder not yet dealt with, whether its moment has
/// come. A reminder `lead` before the time shows from then until a little
/// after the time. One whose moment fell in a downtime is named with the
/// others missed then, once the downtime is `settled`, unless the task's time
/// is still ahead; any other that is late is passed over.
fn plan(now: u64, entries: &[Entry], snoozed: &[Snooze], seen: &HashMap<String, u64>, lead: u64, downtime: Option<(Downtime, bool)>) -> Plan {
    let mut plan = Plan::default();
    let snoozed_keys: HashSet<String> = snoozed.iter().map(|each| each.entry.key()).collect();
    let decide = |plan: &mut Plan, entry: &Entry, fire_at: u64, moment: u64, snooze: bool| -> bool {
        if fire_at > now {
            plan.wake_at(fire_at);
            return false;
        }
        match downtime {
            // Came due while nothing could show it: not one by one afterwards.
            Some((away, settled)) if away.covers(fire_at) && moment <= now => {
                if !settled {
                    plan.wake_at(away.to + SETTLE);
                    return false;
                }
                if now - moment <= MISSED_WINDOW {
                    plan.missed.push(entry.clone());
                } else {
                    plan.pass.push(entry.clone());
                }
            }
            _ if now <= moment + GRACE => plan.show.push((entry.clone(), snooze)),
            _ => plan.pass.push(entry.clone()),
        }
        true
    };
    for entry in entries {
        let key = entry.key();
        if seen.contains_key(&key) || snoozed_keys.contains(&key) {
            continue;
        }
        decide(&mut plan, entry, entry.at.saturating_sub(lead), entry.at, false);
    }
    for snooze in snoozed {
        if decide(&mut plan, &snooze.entry, snooze.until, snooze.until, true) {
            plan.unsnoozed.push(snooze.entry.key());
        }
    }
    plan
}

/// How long the thread sleeps: until the first moment ahead that the plan or
/// a snooze waits for, a tick at most. A snooze whose time has come but that
/// cannot show yet (reminders off, before the first sync, a downtime not yet
/// settled) is not waited for: what lets it show wakes the thread, or the
/// plan names when.
fn wait_for(now: u64, next: Option<u64>, snoozed: &[Snooze]) -> Duration {
    // A snooze made just now is not in the plan yet, but has to be woken for.
    let ahead = snoozed.iter().map(|each| each.until).filter(|until| *until > now);
    let next = next.into_iter().chain(ahead).min();
    next.map_or(TICK, |at| Duration::from_millis(at.saturating_sub(now)).min(TICK)).max(Duration::from_millis(50))
}

/// "Call dentist (9:00), Send invoice (9:30) and 2 more".
fn names(missed: &[Entry]) -> String {
    let shown: Vec<String> = missed.iter().take(3).map(|entry| format!("{} ({})", entry.title, entry.time)).collect();
    match missed.len().saturating_sub(shown.len()) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

fn while_away(away: Away) -> &'static str {
    match away {
        Away::NotRunning => "while Tickpane was not running",
        Away::Asleep => "while your PC was asleep",
    }
}

/// How a test run's notifications differ from a release build's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Look {
    /// "[Test]" before the title, and a line saying where it comes from.
    labelled: bool,
    /// No sound.
    quiet: bool,
}

impl Look {
    /// A test run against the mock API is quiet, and labelled unless
    /// `TICKPANE_PLAIN_TOASTS=1` asks for a release build's look, for the
    /// README's pictures (tools/screenshots.ps1). Release builds never use
    /// the mock, so they are neither.
    fn of_this_run() -> Look {
        let test_run = source::mock_mode();
        let plain = std::env::var("TICKPANE_PLAIN_TOASTS").is_ok_and(|value| value == "1");
        Look { labelled: test_run && !plain, quiet: test_run }
    }

    fn title(&self, title: String) -> String {
        if self.labelled {
            format!("[Test] {title}")
        } else {
            title
        }
    }

    fn attribution(&self) -> Option<String> {
        self.labelled.then(|| "Test run against the mock API".to_string())
    }
}

fn reminder_toast(entry: &Entry, note: Option<&str>, look: Look) -> Toast {
    let mut lines = vec![entry.detail()];
    lines.extend(note.map(str::to_string));
    Toast {
        tag: entry.id.clone(),
        title: look.title(entry.title.clone()),
        lines,
        attribution: look.attribution(),
        launch: "open".into(),
        buttons: vec![("Done".into(), "done".into()), ("Snooze 10 min".into(), "snooze".into())],
        stays: true,
        quiet: look.quiet,
    }
}

/// It stands in for reminders, so it is one: it stays until answered, and Do
/// not disturb treats it as Windows treats reminders (a plain notification
/// went straight to the notification centre in the test of 2026-11-11).
fn missed_toast(missed: &[Entry], away: Away, look: Look) -> Toast {
    Toast {
        tag: MISSED_TAG.into(),
        title: look.title(format!("{} reminders came due {}", missed.len(), while_away(away))),
        lines: vec![names(missed)],
        attribution: look.attribution(),
        launch: "open".into(),
        buttons: vec![("Show".into(), "open".into())],
        stays: true,
        quiet: look.quiet,
    }
}

fn test_toast(time: &str, look: Look) -> Toast {
    Toast {
        tag: TEST_TAG.into(),
        title: look.title("A test reminder".into()),
        lines: vec![format!("{time} · Tickpane"), "Click it, and the widget comes to the front.".into()],
        attribution: look.attribution(),
        launch: "open".into(),
        buttons: vec![("OK".into(), "dismiss".into())],
        stays: true,
        quiet: look.quiet,
    }
}

/// Asked of the thread from elsewhere.
enum Request {
    Toast(ToastEvent),
    /// The settings screen's "Show a test reminder".
    Test,
    /// Ask Windows again whether it shows the notifications.
    Check,
    /// The account was disconnected.
    Forget,
}

struct State {
    enabled: bool,
    lead: u64,
    entries: Vec<Entry>,
    /// When the tasks the entries were read from were last synced (Unix ms),
    /// as the page says: what came due in a downtime is decided only on a
    /// list read after it, not on one made from the copy on disk.
    entries_synced: Option<u64>,
    store: Store,
    path: PathBuf,
    /// The store has changed since it was written.
    dirty: bool,
    requests: Vec<Request>,
    /// Something changed: look again now.
    stirred: bool,
    /// Why reminders cannot show, as a sentence for the user.
    note: Option<String>,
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

/// The reminders, as the rest of the app sees them.
pub struct Reminders {
    shared: Arc<Shared>,
}

impl Reminders {
    /// Starts the thread. `app_id` is the app ID Windows knows Tickpane by,
    /// which is the identifier its setup gives the Start menu shortcut.
    pub fn start(app: &AppHandle, path: PathBuf, app_id: String, enabled: bool, lead_minutes: u16) -> Reminders {
        let store = load(&path);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                enabled,
                lead: u64::from(lead_minutes) * MINUTE,
                entries: Vec::new(),
                entries_synced: None,
                store,
                path,
                dirty: false,
                requests: Vec::new(),
                stirred: false,
                note: None,
            }),
            wake: Condvar::new(),
        });
        let (thread_app, thread_shared) = (app.clone(), shared.clone());
        let started = std::thread::Builder::new()
            .name("reminders".into())
            .spawn(move || run(thread_app, thread_shared, app_id, now_ms(), Look::of_this_run()));
        if let Err(error) = started {
            eprintln!("reminders: could not start: {error}");
            shared.lock().note = Some(format!("Reminders could not start: {error}."));
        }
        Reminders { shared }
    }

    /// The switch and the lead time from the settings.
    pub fn configure(&self, enabled: bool, lead_minutes: u16) {
        self.shared.stir(|state| {
            state.enabled = enabled;
            state.lead = u64::from(lead_minutes) * MINUTE;
        });
    }

    /// The tasks with a time of day, as the page reads them, and when the
    /// tasks it read them from were synced. Without `entries`, the list in
    /// hand stays, and is known to be as new as `synced_at`.
    pub fn set_schedule(&self, entries: Option<Vec<Entry>>, synced_at: Option<u64>) {
        let entries = entries.map(|entries| {
            let mut entries: Vec<Entry> = entries.into_iter().filter(Entry::usable).map(Entry::tidied).collect();
            entries.sort_by_key(|entry| entry.at);
            entries.truncate(MAX_ENTRIES);
            entries
        });
        self.shared.stir(|state| {
            if let Some(entries) = entries {
                state.entries = entries;
            }
            state.entries_synced = synced_at;
        });
    }

    /// Shows a notification for a try, from the settings screen.
    pub fn test(&self) {
        self.shared.ask(Request::Test);
    }

    /// Asks Windows again whether it shows the notifications.
    pub fn check(&self) {
        self.shared.ask(Request::Check);
    }

    /// The account was disconnected: its reminders and snoozes go.
    pub fn forget(&self) {
        self.shared.ask(Request::Forget);
    }

    /// Why reminders cannot show, as a sentence for the user, if they cannot.
    pub fn note(&self) -> Option<String> {
        self.shared.lock().note.clone()
    }

    /// What the diagnostics report says of the reminders: counts and the
    /// system's own note, never a task's name.
    pub fn diagnostics(&self) -> serde_json::Value {
        let state = self.shared.lock();
        serde_json::json!({
            "enabled": state.enabled,
            "leadMinutes": state.lead / MINUTE,
            "scheduled": state.entries.len(),
            "snoozed": state.store.snoozed.len(),
            "note": state.note,
        })
    }

    /// Before the app exits: writes down that it was running until now.
    pub fn flush(&self) {
        let mut state = self.shared.lock();
        state.store.alive = Some(now_ms());
        // The thread may never have saved, and an unversioned file is not read back.
        state.store.version = STORE_VERSION;
        if let Err(error) = save(&state.path, &state.store) {
            eprintln!("reminders: could not save {}: {error}", state.path.display());
        }
        state.dirty = false;
    }
}

/// A notification on screen or in the notification centre.
struct Shown {
    /// The reminder it is for; `None` for the test and the missed ones.
    entry: Option<Entry>,
}

/// The thread: everything Windows' notifications need is made and used here.
fn run(app: AppHandle, shared: Arc<Shared>, app_id: String, started: u64, look: Look) {
    toasts::init_thread();
    let events = shared.clone();
    let mut toaster = match Toaster::new(&app_id, GROUP, move |event| events.ask(Request::Toast(event))) {
        Ok(mut toaster) => {
            // An earlier run's notifications can no longer be answered.
            toaster.clear();
            Some(toaster)
        }
        Err(error) => {
            eprintln!("reminders: Windows notifications could not be used: {error}");
            None
        }
    };
    let mut shown: HashMap<String, Shown> = HashMap::new();
    let alive = shared.lock().store.alive;
    let mut downtime = alive.filter(|at| *at < started).map(|from| Downtime { from, to: started, away: Away::NotRunning });
    let mut last_tick = started;
    let mut alive_written = 0;
    set_note(&app, &shared, note_for(toaster.as_ref(), &app_id));

    loop {
        let now = now_ms();
        if now > last_tick + TICK.as_millis() as u64 + GAP {
            let from = downtime.map_or(last_tick, |earlier| earlier.from.min(last_tick));
            downtime = Some(Downtime { from, to: now, away: downtime.map_or(Away::Asleep, |earlier| earlier.away) });
            // The tasks may have changed meanwhile; there is no reason to wait for the timer.
            app.state::<SyncEngine>().refresh();
        }
        last_tick = now;
        let engine = app.state::<SyncEngine>();

        let (requests, plan, enabled, fresh, settled) = {
            let mut state = shared.lock();
            state.stirred = false;
            // Judged by the list in hand, not by the sync engine: a list the
            // page made from the copy on disk can arrive after a sync is done.
            let synced = state.entries_synced;
            let fresh = synced.is_some_and(|at| at >= started) || now >= started + FIRST_SYNC_WAIT;
            let settled = downtime.map(|away| synced.is_some_and(|at| at >= away.to) || now >= away.to + SETTLE);
            if now >= alive_written + ALIVE_EVERY {
                state.store.alive = Some(now);
                state.dirty = true;
                alive_written = now;
            }
            let requests = std::mem::take(&mut state.requests);
            let can_show = state.enabled && toaster.is_some() && fresh;
            let plan = if can_show {
                plan(now, &state.entries, &state.store.snoozed, &state.store.seen, state.lead, downtime.zip(settled))
            } else {
                Plan::default()
            };
            (requests, plan, state.enabled, fresh, settled)
        };
        if !enabled {
            // Switched off: nothing that comes due meanwhile is owed afterwards.
            downtime = None;
        }

        let mut seen: Vec<(String, u64)> = Vec::new();
        let mut snoozes: Vec<Snooze> = Vec::new();
        let mut forget = false;
        for request in requests {
            match request {
                Request::Toast(ToastEvent::Activated { tag, argument }) => {
                    let entry = shown.remove(&tag).and_then(|item| item.entry);
                    if let Some(toaster) = &mut toaster {
                        toaster.forget(&tag);
                    }
                    match (argument.as_str(), entry) {
                        ("done", Some(entry)) => {
                            if engine.occurrence(&entry.id, &entry.due) == Occurrence::Open {
                                match engine.complete(&app, entry.id.clone()) {
                                    Ok(_) => diagnostics::info("reminders", &format!("task {} done from the notification", entry.id)),
                                    Err(error) => {
                                        eprintln!("reminders: could not complete {}: {error}", entry.id);
                                        diagnostics::warn("reminders", &format!("task {} could not be completed from the notification", entry.id));
                                    }
                                }
                            }
                        }
                        ("snooze", Some(entry)) => {
                            diagnostics::info("reminders", &format!("task {} snoozed", entry.id));
                            snoozes.push(Snooze { entry, until: now + SNOOZE });
                        }
                        // The notification itself: the widget in front, with the task opened if it is one.
                        ("open", entry) => show_task(&app, entry.map(|entry| entry.id)),
                        _ => {}
                    }
                }
                Request::Toast(ToastEvent::Failed { tag, error }) => {
                    eprintln!("reminders: Windows could not show the notification {tag}: {error}");
                    shown.remove(&tag);
                    if let Some(toaster) = &mut toaster {
                        toaster.forget(&tag);
                    }
                }
                Request::Test => {
                    let result = match &mut toaster {
                        Some(toaster) => toaster.show(&test_toast(&clock_time(), look)),
                        None => Err("Windows notifications could not be used.".to_string()),
                    };
                    match result {
                        Ok(()) => {
                            shown.insert(TEST_TAG.to_string(), Shown { entry: None });
                        }
                        Err(error) => eprintln!("reminders: the test notification could not be shown: {error}"),
                    }
                    set_note(&app, &shared, note_for(toaster.as_ref(), &app_id));
                }
                Request::Check => set_note(&app, &shared, note_for(toaster.as_ref(), &app_id)),
                Request::Forget => {
                    forget = true;
                    shown.clear();
                    downtime = None;
                    if let Some(toaster) = &mut toaster {
                        toaster.clear();
                    }
                }
            }
        }

        // What the clock says is due, checked against the tasks as they are now.
        if let Some(toaster) = &mut toaster {
            for (entry, snoozed) in &plan.show {
                seen.push((entry.key(), entry.at));
                if engine.occurrence(&entry.id, &entry.due) != Occurrence::Open {
                    continue;
                }
                let note = snoozed.then_some("Snoozed");
                match toaster.show(&reminder_toast(entry, note, look)) {
                    Ok(()) => {
                        diagnostics::info("reminders", &format!("shown for task {} ({})", entry.id, if *snoozed { "after a snooze" } else { "on time" }));
                        shown.insert(entry.id.clone(), Shown { entry: Some(entry.clone()) });
                    }
                    Err(error) => {
                        eprintln!("reminders: could not show the reminder for {}: {error}", entry.id);
                        diagnostics::warn("reminders", &format!("the reminder for task {} could not be shown", entry.id));
                    }
                }
            }
            let missed: Vec<Entry> = plan.missed.iter().filter(|entry| engine.occurrence(&entry.id, &entry.due) == Occurrence::Open).cloned().collect();
            seen.extend(plan.missed.iter().map(|entry| (entry.key(), entry.at)));
            if let (Some(away), false) = (downtime, missed.is_empty()) {
                let shown_now = if let [only] = missed.as_slice() {
                    let note = format!("Came due {}", while_away(away.away));
                    toaster.show(&reminder_toast(only, Some(&note), look)).map(|()| (only.id.clone(), Some(only.clone())))
                } else {
                    toaster.show(&missed_toast(&missed, away.away, look)).map(|()| (MISSED_TAG.to_string(), None))
                };
                match shown_now {
                    Ok((tag, entry)) => {
                        match &entry {
                            Some(only) => diagnostics::info("reminders", &format!("shown for task {} (after downtime)", only.id)),
                            None => diagnostics::info("reminders", &format!("one summary shown for {} tasks (after downtime)", missed.len())),
                        }
                        shown.insert(tag, Shown { entry });
                    }
                    Err(error) => {
                        eprintln!("reminders: could not show what was missed: {error}");
                        diagnostics::warn("reminders", &format!("what was missed ({} tasks) could not be shown", missed.len()));
                    }
                }
            }
            // A reminder on screen for a task completed or moved since goes.
            let gone: Vec<String> = shown
                .iter()
                .filter(|(_, item)| item.entry.as_ref().is_some_and(|entry| engine.occurrence(&entry.id, &entry.due) == Occurrence::Gone))
                .map(|(tag, _)| tag.clone())
                .collect();
            for tag in gone {
                shown.remove(&tag);
                toaster.remove(&tag);
            }
            // The toaster keeps only the latest notifications; the rest are let go here too.
            shown.retain(|tag, _| toaster.is_live(tag));
        }
        seen.extend(plan.pass.iter().map(|entry| (entry.key(), entry.at)));
        if settled == Some(true) && enabled && toaster.is_some() && fresh {
            // What the downtime explained has been dealt with.
            downtime = None;
        }

        {
            let mut state = shared.lock();
            if forget {
                state.store.seen.clear();
                state.store.snoozed.clear();
                state.dirty = true;
            }
            if !seen.is_empty() || !plan.unsnoozed.is_empty() || !snoozes.is_empty() {
                state.store.seen.extend(seen);
                state.store.snoozed.retain(|each| !plan.unsnoozed.contains(&each.entry.key()));
                state.store.snoozed.extend(snoozes);
                state.store.seen.retain(|_, due| now.saturating_sub(*due) < SEEN_KEPT);
                state.dirty = true;
            }
            if state.dirty {
                state.store.version = STORE_VERSION;
                if let Err(error) = save(&state.path, &state.store) {
                    eprintln!("reminders: could not save {}: {error}", state.path.display());
                }
                state.dirty = false;
            }
            let wait = wait_for(now, plan.next, &state.store.snoozed);
            if state.requests.is_empty() && !state.stirred {
                drop(shared.wake.wait_timeout_while(state, wait, |state| state.requests.is_empty() && !state.stirred));
            }
        }
    }
}

/// Brings the widget to the front, with a task opened when there is one, the
/// way the peek hotkey does. The window belongs to the main thread.
fn show_task(app: &AppHandle, id: Option<String>) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || app::show_task(&handle, id)) {
        eprintln!("reminders: could not bring the widget to the front: {error}");
    }
}

/// Why reminders cannot show, if Windows says they cannot.
fn note_for(toaster: Option<&Toaster>, app_id: &str) -> Option<String> {
    let Some(toaster) = toaster else {
        return Some("Windows notifications could not be used on this PC.".to_string());
    };
    match toaster.status() {
        Status::Ready => None,
        Status::Blocked(why) => Some(why.to_string()),
        // "Not found" says nothing reliable: on 2026-11-11 Windows answered it
        // until this app's first notification had been shown, and from a
        // sandboxed program while the notifications showed all the same. The
        // settings screen's test reminder tells the user what Windows does.
        Status::Unregistered => {
            eprintln!("reminders: Windows has no notification settings for {app_id} yet");
            None
        }
        Status::Unknown(error) => {
            eprintln!("reminders: Windows did not say whether it shows notifications: {error}");
            None
        }
    }
}

/// Tells the pages and the tray when the note changes.
fn set_note(app: &AppHandle, shared: &Shared, note: Option<String>) {
    let changed = {
        let mut state = shared.lock();
        let changed = state.note != note;
        state.note = note;
        changed
    };
    if changed {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || app::broadcast(&handle));
    }
}

/// The time now, for the test notification, written the way Windows' regional settings write a time.
fn clock_time() -> String {
    use windows_sys::Win32::Globalization::GetTimeFormatEx;
    let mut buffer = [0u16; 64];
    let written = unsafe { GetTimeFormatEx(std::ptr::null(), 2 /* TIME_NOSECONDS */, std::ptr::null(), std::ptr::null(), buffer.as_mut_ptr(), buffer.len() as i32) };
    if written > 1 {
        String::from_utf16_lossy(&buffer[..written as usize - 1])
    } else {
        "now".to_string()
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-11 09:00:00 UTC; the times below are minutes from it.
    const NINE: u64 = 1_762_851_600_000;

    fn at(minutes: i64) -> u64 {
        (NINE as i64 + minutes * MINUTE as i64) as u64
    }

    fn entry(id: &str, minutes: i64) -> Entry {
        Entry { id: id.into(), due: format!("due {minutes}"), at: at(minutes), title: format!("Task {id}"), time: format!("{minutes}"), project: Some("Home".into()) }
    }

    fn ids(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.id.as_str()).collect()
    }

    fn shown_ids(plan: &Plan) -> Vec<&str> {
        plan.show.iter().map(|(entry, _)| entry.id.as_str()).collect()
    }

    #[test]
    fn a_snooze_whose_time_has_come_is_not_waited_for_again() {
        let snooze = |id: &str, until: u64| Snooze { entry: entry(id, 0), until };
        // Due while reminders are off: a tick's sleep, not one of 50 ms after another.
        assert_eq!(wait_for(at(5), None, &[snooze("a", at(0))]), TICK);
        // A snooze still ahead is woken for, and so is the plan's next moment.
        assert_eq!(wait_for(at(5), None, &[snooze("a", at(0)), snooze("b", at(5) + 20_000)]), Duration::from_secs(20));
        assert_eq!(wait_for(at(5), Some(at(5) + 5_000), &[snooze("a", at(0))]), Duration::from_secs(5));
        // Nothing sleeps longer than a tick.
        assert_eq!(wait_for(at(5), Some(at(60)), &[]), TICK);
    }

    #[test]
    fn a_reminder_shows_at_its_time_and_not_before() {
        let entries = [entry("a", 0), entry("b", 30)];
        let early = plan(at(-1), &entries, &[], &HashMap::new(), 0, None);
        assert!(early.show.is_empty());
        assert_eq!(early.next, Some(at(0)));
        let on_time = plan(at(0), &entries, &[], &HashMap::new(), 0, None);
        assert_eq!(shown_ids(&on_time), ["a"]);
        assert_eq!(on_time.next, Some(at(30)));
        // A thread woken a minute late still shows it.
        assert_eq!(shown_ids(&plan(at(1), &entries, &[], &HashMap::new(), 0, None)), ["a"]);
    }

    #[test]
    fn with_a_lead_it_shows_that_much_earlier() {
        let entries = [entry("a", 60)];
        let lead = 15 * MINUTE;
        assert_eq!(plan(at(44), &entries, &[], &HashMap::new(), lead, None).next, Some(at(45)));
        assert_eq!(shown_ids(&plan(at(45), &entries, &[], &HashMap::new(), lead, None)), ["a"]);
        // Learnt of late, but still before its time: it shows at once.
        assert_eq!(shown_ids(&plan(at(55), &entries, &[], &HashMap::new(), lead, None)), ["a"]);
    }

    #[test]
    fn each_occurrence_shows_once_and_the_next_one_of_a_repeating_task_is_new() {
        let today = entry("r", 0);
        let seen = HashMap::from([(today.key(), today.at)]);
        assert!(plan(at(0), &[today.clone()], &[], &seen, 0, None).show.is_empty());
        // Completed, a repeating task comes back with tomorrow's date: another occurrence.
        let tomorrow = Entry { due: "due tomorrow".into(), at: at(24 * 60), ..today };
        let next_day = plan(at(24 * 60), &[tomorrow], &[], &seen, 0, None);
        assert_eq!(shown_ids(&next_day), ["r"]);
    }

    #[test]
    fn a_time_that_went_by_before_it_was_known_is_passed_over_quietly() {
        // Added at 9:10 with a time of 9:00: it is simply overdue.
        let plan = plan(at(10), &[entry("late", 0)], &[], &HashMap::new(), 0, None);
        assert!(plan.show.is_empty() && plan.missed.is_empty());
        assert_eq!(ids(&plan.pass), ["late"]);
    }

    #[test]
    fn after_sleep_what_came_due_is_named_together_once_the_first_sync_is_in() {
        let entries = [entry("a", 10), entry("b", 20), entry("old", -200), entry("later", 90)];
        let asleep = Downtime { from: at(-300), to: at(30), away: Away::Asleep };
        // Until the first sync after waking, nothing is decided about the downtime.
        let waiting = plan(at(30), &entries, &[], &HashMap::new(), 0, Some((asleep, false)));
        assert!(waiting.missed.is_empty() && waiting.show.is_empty() && waiting.pass.is_empty());
        assert_eq!(waiting.next, Some(at(30) + SETTLE));
        let settled = plan(at(31), &entries, &[], &HashMap::new(), 0, Some((asleep, true)));
        assert_eq!(ids(&settled.missed), ["a", "b"]);
        // Due more than three hours ago: it shows as overdue in the widget and nowhere else.
        assert_eq!(ids(&settled.pass), ["old"]);
        assert_eq!(settled.next, Some(at(90)));
    }

    #[test]
    fn even_a_few_seconds_late_what_came_due_while_away_is_named_together() {
        // Tickpane was closed from 8:59 to 9:01, and three tasks came due at 9:00.
        let entries = [entry("a", 0), entry("b", 0), entry("c", 0), entry("after", 2)];
        let closed = Downtime { from: at(-1), to: at(1), away: Away::NotRunning };
        let plan = plan(at(1) + 5_000, &entries, &[], &HashMap::new(), 0, Some((closed, true)));
        assert!(plan.show.is_empty());
        assert_eq!(ids(&plan.missed), ["a", "b", "c"]);
        assert_eq!(plan.next, Some(at(2)));
    }

    #[test]
    fn a_reminder_whose_time_has_not_passed_shows_normally_after_waking() {
        // Asleep from 8:40 to 8:55; a 9:00 task with a 15-minute lead should have shown at 8:45.
        let asleep = Downtime { from: at(-20), to: at(-5), away: Away::Asleep };
        let plan = plan(at(-5), &[entry("a", 0)], &[], &HashMap::new(), 15 * MINUTE, Some((asleep, false)));
        assert_eq!(shown_ids(&plan), ["a"]);
    }

    #[test]
    fn a_snoozed_reminder_comes_back_after_ten_minutes() {
        let first = entry("s", 0);
        let seen = HashMap::from([(first.key(), first.at)]);
        let snoozed = [Snooze { entry: first.clone(), until: at(10) }];
        let before = plan(at(9), &[first.clone()], &snoozed, &seen, 0, None);
        assert!(before.show.is_empty());
        assert_eq!(before.next, Some(at(10)));
        let back = plan(at(10), &[first.clone()], &snoozed, &seen, 0, None);
        assert_eq!(back.show, [(first.clone(), true)]);
        assert_eq!(back.unsnoozed, [first.key()]);
        // One whose time went by while Tickpane was not running is named with the rest.
        let away = Downtime { from: at(5), to: at(40), away: Away::NotRunning };
        let missed = plan(at(41), &[], &snoozed, &seen, 0, Some((away, true)));
        assert_eq!(ids(&missed.missed), ["s"]);
        assert_eq!(missed.unsnoozed, [first.key()]);
    }

    #[test]
    fn what_was_missed_is_named_in_one_line() {
        let all = [entry("a", 0), entry("b", 30), entry("c", 45), entry("d", 50), entry("e", 55)];
        assert_eq!(names(&all[..1]), "Task a (0)");
        assert_eq!(names(&all[..3]), "Task a (0), Task b (30), Task c (45)");
        assert_eq!(names(&all), "Task a (0), Task b (30), Task c (45) and 2 more");
        let toast = missed_toast(&all, Away::NotRunning, Look::default());
        assert_eq!(toast.title, "5 reminders came due while Tickpane was not running");
        // A reminder itself: it stays, with a button that brings the widget to the front.
        assert!(toast.stays);
        assert_eq!(toast.buttons, [("Show".to_string(), "open".to_string())]);
        assert_eq!(missed_toast(&all[..2], Away::Asleep, Look::default()).title, "2 reminders came due while your PC was asleep");
    }

    #[test]
    fn a_reminder_says_its_time_and_project_and_offers_done_and_snooze() {
        let toast = reminder_toast(&Entry { time: "9:30".into(), ..entry("t3", 0) }, None, Look::default());
        assert_eq!((toast.tag.as_str(), toast.title.as_str()), ("t3", "Task t3"));
        assert_eq!(toast.lines, ["9:30 · Home"]);
        assert_eq!(toast.buttons, [("Done".to_string(), "done".to_string()), ("Snooze 10 min".to_string(), "snooze".to_string())]);
        assert!(toast.stays && !toast.quiet && toast.attribution.is_none());
        // A test run says so, and makes no sound.
        let labelled = Look { labelled: true, quiet: true };
        let test = reminder_toast(&Entry { project: None, ..entry("t3", 0) }, Some("Snoozed"), labelled);
        assert_eq!(test.title, "[Test] Task t3");
        assert_eq!(test.lines, ["0", "Snoozed"]);
        assert!(test.quiet && test.attribution.is_some());
        // For the README's pictures it looks like a release build's, and stays quiet.
        let picture = reminder_toast(&entry("t3", 0), None, Look { labelled: false, quiet: true });
        assert_eq!(picture.title, "Task t3");
        assert!(picture.quiet && picture.attribution.is_none());
    }

    #[test]
    fn what_the_page_sends_is_checked_and_trimmed() {
        let page: Vec<Entry> = serde_json::from_str(
            r#"[{"id":"t4","due":"2026-11-11T23:30:00","at":1762903800000,"title":"  Call dentist  ","time":"23:30","project":"Home"},
                {"id":"a/b","due":"2026-11-11","at":1,"title":"bad id","time":""},
                {"id":"t5","due":"","at":1,"title":"no date","time":""}]"#,
        )
        .unwrap();
        let usable: Vec<Entry> = page.into_iter().filter(Entry::usable).map(Entry::tidied).collect();
        assert_eq!(ids(&usable), ["t4"]);
        assert_eq!(usable[0].title, "Call dentist");
        assert_eq!(usable[0].key(), "t4|2026-11-11T23:30:00");
        let nameless = Entry { title: "   ".into(), ..entry("x", 0) }.tidied();
        assert_eq!(nameless.title, "A task");
    }

    #[test]
    fn what_was_announced_is_kept_on_disk() {
        let path = std::env::temp_dir().join(format!("tickpane-reminders-test-{}.json", std::process::id()));
        let store = Store {
            version: STORE_VERSION,
            seen: HashMap::from([("t3|2026-11-11T09:30:00".to_string(), at(30))]),
            snoozed: vec![Snooze { entry: entry("s", 0), until: at(10) }],
            alive: Some(at(5)),
        };
        save(&path, &store).unwrap();
        let back = load(&path);
        let _ = fs::remove_file(&path);
        assert_eq!(back.seen, store.seen);
        assert_eq!(back.snoozed, store.snoozed);
        assert_eq!(back.alive, Some(at(5)));
        // Nothing on disk, or something unreadable: start afresh.
        assert!(load(&path).seen.is_empty());
    }
}
