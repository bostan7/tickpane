//! The focus task and its timer, kept on this PC only.
//!
//! The page pins one task as the focus (`set_focus`) and runs a timer beside
//! it (`focus_timer`): a stretch of focus time, then a break, which starts by
//! itself when the focus time ends and stops the timer when it ends in turn.
//! The two are independent: pinning another task keeps a running timer.
//! Neither is ever sent to the service. Both are kept here, in `focus.json`
//! beside `reminders.json` in the cache folder, so that a test run against
//! the mock has its own, and never in the web view's storage, which a test
//! run could share with the user's own copy.
//!
//! The ends are kept by a thread of this module, not by the page: WebView2
//! slows down the timers of a page that is hidden or covered. The thread
//! wakes when the running phase ends, or every 30 seconds at least, moves the
//! timer on by the wall clock, tells the widget (`focus-changed`) and
//! announces the end with a quiet notification through `toasts`. An end that
//! went by while the PC slept or Tickpane was not running, more than two
//! minutes ago, is not announced: the timer just moves on. The page counts
//! down from `endsAt` by itself.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::app;
use crate::diagnostics;
use crate::settings;
use crate::source::SourceKind;
use crate::sync::SyncEngine;
use crate::toasts::{self, Look, Toast, ToastEvent, Toaster};

const MINUTE: u64 = 60_000;
/// The thread looks at the clock at least this often, so that it notices a
/// PC that has slept through an end.
const TICK: Duration = Duration::from_secs(30);
/// An end is announced only while it is at most this old: one that went by
/// while the PC slept or Tickpane was not running is old news by then.
const LATE: u64 = 2 * MINUTE;
/// The focus timer's notifications are in a group of their own, apart from
/// the reminders'.
const GROUP: &str = "focus";
/// There is only ever one: each end's notification replaces the one before.
/// A reminder's tag is a task id, which never has a "~".
const TAG: &str = "~focus";
/// Tells the widget the focus task or its timer has changed, with the state.
const FOCUS_EVENT: &str = "focus-changed";
const FILE_VERSION: u32 = 1;
/// The lengths offered until the user starts the timer with others.
const DEFAULT_WORK: u32 = 25;
const DEFAULT_BREAK: u32 = 5;
const MAX_WORK: u32 = 180;
const MAX_BREAK: u32 = 60;
/// The longest task id taken from the page, in characters. Microsoft To Do's
/// ids hold the list's and the task's Graph ids (and a step's), each up to
/// 512 characters (`microsoft::todo`).
const MAX_ID: usize = 2048;
/// The longest task name kept, in characters.
const MAX_TITLE: usize = 500;
const LENGTH_PROBLEM: &str = "A focus time is 1 to 180 minutes and a break 0 to 60.";
const TASK_PROBLEM: &str = "That task cannot be the focus: Tickpane does not recognise its id.";

/// Focus time, or the break after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Work,
    Break,
}

/// The task pinned as the focus, as the page pinned it. Never a secret: the
/// source, the id and the name. Mirrors `FocusTask` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusTask {
    /// The source it belongs to: the widget shows it only while that source is in use.
    pub source: SourceKind,
    pub id: String,
    /// Its name as plain text when it was pinned, for the notifications.
    pub title: String,
}

/// The timer, running or paused. Mirrors `FocusTimer` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusTimer {
    pub phase: Phase,
    /// When this phase ends, in Unix milliseconds, while it runs; `None` while paused.
    pub ends_at: Option<u64>,
    /// How much of this phase is left, in milliseconds, while paused; `None` while it runs.
    pub remaining: Option<u64>,
    /// How long this phase is, in milliseconds, for the line that runs down.
    pub length: u64,
    pub work_minutes: u32,
    /// 0 for no break.
    pub break_minutes: u32,
}

impl FocusTimer {
    /// Focus time of `work_minutes`, starting at `now`.
    fn work(work_minutes: u32, break_minutes: u32, now: u64) -> FocusTimer {
        let length = u64::from(work_minutes) * MINUTE;
        FocusTimer { phase: Phase::Work, ends_at: Some(now + length), remaining: None, length, work_minutes, break_minutes }
    }

    /// The break after focus time that ended at `at`, if there is one.
    fn break_after(&self, at: u64) -> Option<FocusTimer> {
        let length = u64::from(self.break_minutes) * MINUTE;
        (length > 0).then(|| FocusTimer { phase: Phase::Break, ends_at: Some(at + length), remaining: None, length, ..self.clone() })
    }

    /// Whether a timer read from the file is one this module could have
    /// made: lengths in range, a phase as long as they say, and either an
    /// end (running) or what is left (paused), not both.
    fn is_sound(&self) -> bool {
        let minutes = match self.phase {
            Phase::Work => self.work_minutes,
            Phase::Break => self.break_minutes,
        };
        let running_or_paused = match (self.ends_at, self.remaining) {
            (Some(_), None) => true,
            (None, Some(remaining)) => remaining <= self.length,
            _ => false,
        };
        lengths_fit(self.work_minutes, self.break_minutes) && minutes > 0 && self.length == u64::from(minutes) * MINUTE && running_or_paused
    }
}

/// The focus task and the timer, as the page gets them. Mirrors
/// `FocusState` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusState {
    pub task: Option<FocusTask>,
    /// `None` while no timer runs or waits paused.
    pub timer: Option<FocusTimer>,
    /// The lengths last started with, offered first: 25 and 5 until then.
    pub work_minutes: u32,
    pub break_minutes: u32,
}

impl Default for FocusState {
    fn default() -> FocusState {
        FocusState { task: None, timer: None, work_minutes: DEFAULT_WORK, break_minutes: DEFAULT_BREAK }
    }
}

/// What the timer is asked to do. Mirrors `TimerAction` in src/lib/backend.ts,
/// which tells them apart by `kind`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TimerAction {
    /// Starts focus time afresh, also while the timer runs. The lengths come
    /// as any number and are checked here, so that one out of range or not
    /// whole is answered with a sentence for the user.
    #[serde(rename_all = "camelCase")]
    Start { work_minutes: f64, break_minutes: f64 },
    Pause,
    Resume,
    Stop,
    SkipBreak,
}

impl TimerAction {
    /// Whether the action ends or replaces the phase the widget shows
    /// (starting afresh, stopping, skipping the break), so that a
    /// notification about the phase before, not shown yet, would contradict
    /// what the user sees. Pausing and resuming keep the phase.
    fn replaces_phase(&self) -> bool {
        matches!(self, TimerAction::Start { .. } | TimerAction::Stop | TimerAction::SkipBreak)
    }
}

/// What is kept on disk, next to the cache (`focus.json`).
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FocusFile {
    version: u32,
    #[serde(default)]
    task: Option<FocusTask>,
    #[serde(default)]
    timer: Option<FocusTimer>,
    #[serde(default = "default_work")]
    work_minutes: u32,
    #[serde(default = "default_break")]
    break_minutes: u32,
}

fn default_work() -> u32 {
    DEFAULT_WORK
}

fn default_break() -> u32 {
    DEFAULT_BREAK
}

impl FocusFile {
    fn of(state: &FocusState) -> FocusFile {
        FocusFile {
            version: FILE_VERSION,
            task: state.task.clone(),
            timer: state.timer.clone(),
            work_minutes: state.work_minutes,
            break_minutes: state.break_minutes,
        }
    }

    /// The state, without what does not make sense in it: a task the page
    /// could not have pinned, a timer this module could not have made, or
    /// lengths out of range.
    fn into_state(self) -> FocusState {
        let defaults = FocusState::default();
        let (work_minutes, break_minutes) =
            if lengths_fit(self.work_minutes, self.break_minutes) { (self.work_minutes, self.break_minutes) } else { (defaults.work_minutes, defaults.break_minutes) };
        FocusState {
            task: self.task.and_then(|task| checked_task(task).ok()),
            timer: self.timer.filter(FocusTimer::is_sound),
            work_minutes,
            break_minutes,
        }
    }
}

/// The state kept in `focus.json`. No file gives the defaults; a file that
/// cannot be read, or of another version, gives them too, and is kept aside
/// (`set_aside`) so that the next save does not write over it.
fn load(path: &Path) -> FocusState {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return FocusState::default(),
        Err(error) => return set_aside(path, &format!("could not be read ({error})")),
    };
    match serde_json::from_str::<FocusFile>(&text) {
        Ok(file) if file.version == FILE_VERSION => file.into_state(),
        Ok(file) => set_aside(path, &format!("is of version {}", file.version)),
        Err(_) => set_aside(path, "is not valid"),
    }
}

/// The defaults, with the file that could not be used moved out of the way
/// under a name no earlier one has (`focus.unreadable.json`,
/// `focus.unreadable-2.json`, …), the way the settings file is: a later
/// version's file, or one the user wants to look at, is never lost. `why`
/// goes in the log; it never holds a task's name.
fn set_aside(path: &Path, why: &str) -> FocusState {
    match settings::keep_aside(path) {
        Ok(kept) => {
            let name = kept.file_name().unwrap_or_default().to_string_lossy();
            eprintln!("focus: {} {why}; kept as {}", path.display(), kept.display());
            diagnostics::warn("focus", &format!("focus.json {why}; kept as {name}, starting without a focus task"));
        }
        Err(error) => {
            eprintln!("focus: {} {why}, and could not be kept aside: {error}", path.display());
            diagnostics::warn("focus", &format!("focus.json {why}, and could not be kept aside ({error}); starting without a focus task"));
        }
    }
    FocusState::default()
}

/// Written to a file beside it first and then put in its place, so that a
/// crash or a shutdown halfway leaves the old state, not half a file.
fn save(path: &Path, state: &FocusState) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string(&FocusFile::of(state)).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

/// Checks a task from the page before it is kept: an id fit to hand back to
/// the widget (1 to 128 characters, no space or control character among
/// them) and its name as one trimmed line of at most 500 characters.
fn checked_task(task: FocusTask) -> Result<FocusTask, String> {
    let id_fits = (1..=MAX_ID).contains(&task.id.chars().count()) && !task.id.chars().any(|character| character.is_whitespace() || character.is_control());
    if !id_fits {
        return Err(TASK_PROBLEM.to_string());
    }
    let one_line: String = task.title.chars().map(|character| if character.is_control() { ' ' } else { character }).collect();
    let title: String = one_line.trim().chars().take(MAX_TITLE).collect();
    Ok(FocusTask { title: title.trim_end().to_string(), ..task })
}

fn lengths_fit(work_minutes: u32, break_minutes: u32) -> bool {
    (1..=MAX_WORK).contains(&work_minutes) && break_minutes <= MAX_BREAK
}

/// The lengths the page asks for, as whole minutes: focus 1 to 180, break 0 to 60.
fn checked_lengths(work_minutes: f64, break_minutes: f64) -> Result<(u32, u32), String> {
    let whole = |value: f64| (value.is_finite() && value.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&value)).then_some(value as u32);
    match (whole(work_minutes), whole(break_minutes)) {
        (Some(work), Some(rest)) if lengths_fit(work, rest) => Ok((work, rest)),
        _ => Err(LENGTH_PROBLEM.to_string()),
    }
}

/// What a timer action makes of the state at `now`. Starting while the timer
/// runs starts it afresh; pausing or resuming when there is nothing to pause
/// or resume, and skipping the break during focus time, change nothing.
fn act(state: &mut FocusState, action: &TimerAction, now: u64) -> Result<(), String> {
    match *action {
        TimerAction::Start { work_minutes, break_minutes } => {
            let (work, rest) = checked_lengths(work_minutes, break_minutes)?;
            state.timer = Some(FocusTimer::work(work, rest, now));
            state.work_minutes = work;
            state.break_minutes = rest;
        }
        TimerAction::Pause => {
            if let Some(timer) = &mut state.timer {
                if let Some(ends_at) = timer.ends_at {
                    // Never more than the phase is long, even with the clock set back since it started.
                    timer.remaining = Some(ends_at.saturating_sub(now).min(timer.length));
                    timer.ends_at = None;
                }
            }
        }
        TimerAction::Resume => {
            if let Some(timer) = &mut state.timer {
                if let Some(remaining) = timer.remaining {
                    timer.ends_at = Some(now + remaining);
                    timer.remaining = None;
                }
            }
        }
        TimerAction::Stop => state.timer = None,
        TimerAction::SkipBreak => {
            if state.timer.as_ref().is_some_and(|timer| timer.phase == Phase::Break) {
                state.timer = None;
            }
        }
    }
    Ok(())
}

/// A phase that ended, for its notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct End {
    phase: Phase,
    /// When it ended, in Unix milliseconds: the moment it was due to, not
    /// when the thread noticed.
    at: u64,
    work_minutes: u32,
    break_minutes: u32,
}

/// Moves a running timer on to `now`: focus time that has ended gives way to
/// its break, which starts where the focus time ended (none for a break of
/// 0), and a break that has ended stops the timer. Both can end in one call,
/// after a long sleep. A paused timer stays as it is. A running phase never
/// ends further off than it is long: with the clock set back since it
/// started, it ends that long from `now`. Returns the timer afterwards and
/// the ends passed, oldest first.
fn advance(timer: Option<FocusTimer>, now: u64) -> (Option<FocusTimer>, Vec<End>) {
    let mut timer = timer;
    if let Some(current) = &mut timer {
        if let Some(at) = current.ends_at {
            current.ends_at = Some(at.min(now.saturating_add(current.length)));
        }
    }
    let mut ends = Vec::new();
    while let Some(current) = &timer {
        let Some(at) = current.ends_at.filter(|at| now >= *at) else {
            break;
        };
        ends.push(End { phase: current.phase, at, work_minutes: current.work_minutes, break_minutes: current.break_minutes });
        timer = match current.phase {
            Phase::Work => current.break_after(at),
            Phase::Break => None,
        };
    }
    (timer, ends)
}

/// The end to announce: the latest one passed, and only when it came while
/// the thread was running (`started`) and no more than two minutes ago.
fn to_announce(latest: Option<End>, started: u64, now: u64) -> Option<End> {
    latest.filter(|end| end.at >= started && end.at >= now.saturating_sub(LATE))
}

/// "1 minute", "25 minutes".
fn minutes(count: u32) -> String {
    if count == 1 {
        "1 minute".to_string()
    } else {
        format!("{count} minutes")
    }
}

/// The notification for an end. `task` is the focus task's name when the
/// widget can show the task; without it, the quoted name is left out. It
/// makes no sound and does not stay on screen: it says what the widget shows
/// anyway, and it is not a reminder. A click on it brings the widget forward.
fn end_toast(end: End, task: Option<&str>, look: Look) -> Toast {
    let focus_done = || {
        let on = task.map(|name| format!(" on “{name}”")).unwrap_or_default();
        let verb = if end.work_minutes == 1 { "is" } else { "are" };
        format!("{} of focus{on} {verb} done.", minutes(end.work_minutes))
    };
    let (title, lines) = match end.phase {
        Phase::Work if end.break_minutes > 0 => ("Time for a break", vec![focus_done(), format!("Your {}-minute break starts now.", end.break_minutes)]),
        Phase::Work => ("Focus time is up", vec![focus_done()]),
        Phase::Break => {
            let back = match task {
                Some(name) => format!("Back to “{name}” when you are ready."),
                None => "Back to work when you are ready.".to_string(),
            };
            ("Break is over", vec![back])
        }
    };
    Toast {
        tag: TAG.into(),
        title: look.title(title.to_string()),
        lines,
        attribution: look.attribution(),
        launch: "open".into(),
        buttons: Vec::new(),
        stays: false,
        quiet: true,
    }
}

/// How long the thread sleeps: until the running phase ends, a tick at most.
fn wait_for(now: u64, timer: Option<&FocusTimer>) -> Duration {
    let ends_at = timer.and_then(|timer| timer.ends_at);
    ends_at.map_or(TICK, |at| Duration::from_millis(at.saturating_sub(now)).min(TICK)).max(Duration::from_millis(50))
}

struct Inner {
    state: FocusState,
    /// Counts the changes, so that the thread tells the widget of each.
    revision: u64,
    /// The latest end passed and not yet looked at by the thread, which
    /// decides whether to announce it.
    pending: Option<End>,
    path: PathBuf,
    /// Clicks on the notification and failures to show it, for the thread.
    events: Vec<ToastEvent>,
    /// Something changed: the thread looks again now.
    stirred: bool,
}

impl Inner {
    fn new(state: FocusState, path: PathBuf) -> Inner {
        Inner { state, revision: 0, pending: None, path, events: Vec::new(), stirred: false }
    }

    /// Moves the timer on to `now`; the latest end passed waits for the
    /// thread. Whether the timer changed.
    fn settle(&mut self, now: u64) -> bool {
        let before = self.state.timer.clone();
        let (timer, ends) = advance(self.state.timer.take(), now);
        self.state.timer = timer;
        if let Some(latest) = ends.last().copied() {
            self.pending = Some(self.pending.filter(|kept| kept.at > latest.at).unwrap_or(latest));
        }
        self.state.timer != before
    }

    /// Keeps a change: on disk at once, and counted for the widget.
    fn commit(&mut self) {
        self.revision += 1;
        if let Err(error) = save(&self.path, &self.state) {
            eprintln!("focus: could not save {}: {error}", self.path.display());
            diagnostics::warn("focus", &format!("focus.json could not be saved ({error})"));
        }
    }
}

struct Shared {
    inner: Mutex<Inner>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn ask(&self, event: ToastEvent) {
        self.lock().events.push(event);
        self.wake.notify_one();
    }
}

/// The focus task and its timer, as the rest of the app sees them.
pub struct Focus {
    shared: Arc<Shared>,
}

impl Focus {
    /// Reads `focus.json`, moves the timer on past what ended while Tickpane
    /// was not running, without announcing it, and starts the thread. `app_id`
    /// is the app ID Windows knows Tickpane by, as for the reminders.
    pub fn start(app: &AppHandle, path: PathBuf, app_id: String) -> Focus {
        let started = now_ms();
        let mut inner = Inner::new(load(&path), path);
        if inner.settle(started) {
            // Old news: the state just moves on.
            inner.pending = None;
            inner.commit();
        }
        let shared = Arc::new(Shared { inner: Mutex::new(inner), wake: Condvar::new() });
        let (thread_app, thread_shared) = (app.clone(), shared.clone());
        let spawned = std::thread::Builder::new()
            .name("focus".into())
            .spawn(move || run(thread_app, thread_shared, app_id, started, Look::of_this_run()));
        if let Err(error) = spawned {
            // The commands still work, and move the timer on themselves; only
            // the notifications and the event to the widget are missing.
            eprintln!("focus: could not start the timer's thread: {error}");
        }
        Focus { shared }
    }

    /// Moves the timer on to `now`, then makes a change to the state, keeps
    /// it and wakes the thread to tell the widget. Returns the state
    /// afterwards, and whether the change was made or why it was refused. An
    /// end the timer passed meanwhile waits for the thread to announce,
    /// unless `replaces_phase` and the change did change the timer (a start
    /// afresh, a stop, a skipped break): the user has just acted on it in the
    /// widget, and a notification about the phase before would contradict
    /// what they see. A pause or a resume keeps it.
    fn change(&self, now: u64, replaces_phase: bool, change: impl FnOnce(&mut FocusState, u64) -> Result<(), String>) -> (FocusState, Result<(), String>) {
        let mut inner = self.shared.lock();
        let moved = inner.settle(now);
        let mut next = inner.state.clone();
        let result = change(&mut next, now);
        let changed = result.is_ok() && next != inner.state;
        if changed {
            if replaces_phase && next.timer != inner.state.timer {
                inner.pending = None;
            }
            inner.state = next;
        }
        if moved || changed {
            inner.commit();
            inner.stirred = true;
        }
        let state = inner.state.clone();
        drop(inner);
        if moved || changed {
            self.shared.wake.notify_one();
        }
        (state, result)
    }

    /// Pins a task as the focus, replacing the one before, or none, at
    /// `now`. The timer is left as it is. The error is a message for the
    /// user, and then nothing has changed.
    fn pin(&self, now: u64, task: Option<FocusTask>) -> Result<FocusState, String> {
        let task = task.map(checked_task).transpose()?;
        // The source and whether there is one; a task's name never goes in the log.
        let what = task.as_ref().map_or_else(|| "focus task cleared".to_string(), |task| format!("focus task set ({})", task.source.name()));
        diagnostics::info("focus", &what);
        let (state, result) = self.change(now, false, move |state, _| {
            state.task = task;
            Ok(())
        });
        result.map(|()| state)
    }

    /// Starts, pauses, resumes or stops the timer, or skips the break, at
    /// `now`. The error is a message for the user, and then nothing has
    /// changed.
    fn act_on_timer(&self, now: u64, action: &TimerAction) -> Result<FocusState, String> {
        let (state, result) = self.change(now, action.replaces_phase(), |state, now| act(state, action, now));
        if result.is_ok() {
            let what = match action {
                TimerAction::Start { .. } => format!("started, {} / {} min", state.work_minutes, state.break_minutes),
                TimerAction::Pause => "paused".into(),
                TimerAction::Resume => "resumed".into(),
                TimerAction::Stop => "stopped".into(),
                TimerAction::SkipBreak => "break skipped".into(),
            };
            diagnostics::info("focus", &format!("timer {what}"));
        }
        result.map(|()| state)
    }
}

/// Runs a command's work away from the main thread, which the windows need:
/// the work takes the state's lock and writes `focus.json`, and a slow disk
/// (or a virus scanner looking at the file) must not hold up the widget.
async fn off_main_thread<T: Send + 'static>(app: AppHandle, work: impl FnOnce(&Focus) -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || work(app.state::<Focus>().inner())).await.map_err(|error| {
        eprintln!("focus: a command did not finish: {error}");
        "Something went wrong. Try again.".to_string()
    })
}

/// The focus task and the timer, moved on to now.
#[tauri::command]
pub async fn get_focus(app: AppHandle) -> Result<FocusState, String> {
    off_main_thread(app, |focus| focus.change(now_ms(), false, |_, _| Ok(())).0).await
}

/// Pins a task as the focus, replacing the one before, or none (`Focus::pin`).
#[tauri::command]
pub async fn set_focus(app: AppHandle, task: Option<FocusTask>) -> Result<FocusState, String> {
    off_main_thread(app, move |focus| focus.pin(now_ms(), task)).await?
}

/// Starts, pauses, resumes or stops the timer, or skips the break (`Focus::act_on_timer`).
#[tauri::command]
pub async fn focus_timer(app: AppHandle, action: TimerAction) -> Result<FocusState, String> {
    off_main_thread(app, move |focus| focus.act_on_timer(now_ms(), &action)).await?
}

/// The thread: it keeps the timer's ends, tells the widget of every change,
/// and makes and uses everything Windows' notifications need.
fn run(app: AppHandle, shared: Arc<Shared>, app_id: String, started: u64, look: Look) {
    toasts::init_thread();
    let events = shared.clone();
    let mut toaster = match Toaster::new(&app_id, GROUP, move |event| events.ask(event)) {
        Ok(mut toaster) => {
            // An earlier run's notification can no longer be answered.
            toaster.clear();
            Some(toaster)
        }
        Err(error) => {
            eprintln!("focus: Windows notifications could not be used: {error}");
            None
        }
    };
    let mut told = shared.lock().revision;

    loop {
        let now = now_ms();
        let (events, announce, state, revision) = {
            let mut inner = shared.lock();
            inner.stirred = false;
            if inner.settle(now) {
                inner.commit();
            }
            let announce = to_announce(inner.pending.take(), started, now);
            (std::mem::take(&mut inner.events), announce, inner.state.clone(), inner.revision)
        };
        // Only this thread sends the event, so the widget gets the changes in order.
        if revision != told {
            if let Err(error) = app.emit_to(app::WIDGET_LABEL, FOCUS_EVENT, &state) {
                eprintln!("focus: could not tell the widget: {error}");
            }
            told = revision;
        }

        // The focus task, when the widget can show it: of the source in use,
        // and among its tasks. Otherwise the notification leaves it out.
        let engine = app.state::<SyncEngine>();
        let task = state.task.filter(|task| task.source == engine.active_kind() && engine.has_task(&task.id));
        for event in events {
            match event {
                ToastEvent::Activated { tag, .. } => {
                    if let Some(toaster) = &mut toaster {
                        toaster.forget(&tag);
                    }
                    // The widget in front, with the focus task opened when it can show it.
                    show_task(&app, task.as_ref().map(|task| task.id.clone()));
                }
                ToastEvent::Failed { tag, error } => {
                    eprintln!("focus: Windows could not show the notification {tag}: {error}");
                    if let Some(toaster) = &mut toaster {
                        toaster.forget(&tag);
                    }
                }
            }
        }
        if let (Some(end), Some(toaster)) = (announce, &mut toaster) {
            let name = task.as_ref().map(|task| task.title.as_str()).filter(|title| !title.is_empty());
            let which = match end.phase {
                Phase::Work => "focus time",
                Phase::Break => "break",
            };
            match toaster.show(&end_toast(end, name, look)) {
                Ok(()) => diagnostics::info("focus", &format!("{which} ended; notification shown")),
                Err(error) => {
                    eprintln!("focus: could not show the notification: {error}");
                    diagnostics::warn("focus", &format!("{which} ended; the notification could not be shown ({error})"));
                }
            }
        }

        let inner = shared.lock();
        let wait = wait_for(now, inner.state.timer.as_ref());
        if inner.events.is_empty() && !inner.stirred {
            drop(shared.wake.wait_timeout_while(inner, wait, |inner| inner.events.is_empty() && !inner.stirred));
        }
    }
}

/// Brings the widget to the front, with a task opened when there is one, the
/// way the peek hotkey does. The window belongs to the main thread.
fn show_task(app: &AppHandle, id: Option<String>) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || app::show_task(&handle, id)) {
        eprintln!("focus: could not bring the widget to the front: {error}");
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-12 09:00:00 UTC; the times below are minutes from it.
    const NINE: u64 = 1_762_938_000_000;

    fn at(minutes: i64) -> u64 {
        (NINE as i64 + minutes * MINUTE as i64) as u64
    }

    fn start(work: f64, rest: f64) -> TimerAction {
        TimerAction::Start { work_minutes: work, break_minutes: rest }
    }

    fn task(id: &str, title: &str) -> FocusTask {
        FocusTask { source: SourceKind::Todoist, id: id.into(), title: title.into() }
    }

    /// The state after `actions`, each at its minute.
    fn after(actions: &[(i64, TimerAction)]) -> FocusState {
        let mut state = FocusState::default();
        for (minute, action) in actions {
            act(&mut state, action, at(*minute)).unwrap();
        }
        state
    }

    fn end(phase: Phase, minute: i64, work_minutes: u32, break_minutes: u32) -> End {
        End { phase, at: at(minute), work_minutes, break_minutes }
    }

    /// A folder of its own under the temporary folder, never the app's data folders.
    fn temp_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("tickpane-focus-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn focus_at(path: PathBuf, state: FocusState) -> Focus {
        Focus { shared: Arc::new(Shared { inner: Mutex::new(Inner::new(state, path)), wake: Condvar::new() }) }
    }

    #[test]
    fn start_runs_focus_time_and_remembers_the_lengths() {
        let state = after(&[(0, start(50.0, 10.0))]);
        let timer = state.timer.unwrap();
        assert_eq!(timer, FocusTimer { phase: Phase::Work, ends_at: Some(at(50)), remaining: None, length: 50 * MINUTE, work_minutes: 50, break_minutes: 10 });
        assert_eq!((state.work_minutes, state.break_minutes), (50, 10));
        // A break of 0 is no break, and the longest lengths are taken.
        assert_eq!(after(&[(0, start(180.0, 0.0))]).timer.unwrap().ends_at, Some(at(180)));
        assert_eq!(after(&[(0, start(1.0, 60.0))]).break_minutes, 60);
    }

    #[test]
    fn start_while_running_starts_afresh() {
        let state = after(&[(0, start(25.0, 5.0)), (10, TimerAction::Pause), (12, start(30.0, 0.0))]);
        assert_eq!(state.timer, Some(FocusTimer::work(30, 0, at(12))));
        assert_eq!((state.work_minutes, state.break_minutes), (30, 0));
    }

    #[test]
    fn pause_keeps_what_is_left_and_resume_counts_on_from_it() {
        let paused = after(&[(0, start(25.0, 5.0)), (10, TimerAction::Pause)]);
        let timer = paused.timer.clone().unwrap();
        assert_eq!((timer.ends_at, timer.remaining), (None, Some(15 * MINUTE)));
        let resumed = after(&[(0, start(25.0, 5.0)), (10, TimerAction::Pause), (40, TimerAction::Resume)]);
        let timer = resumed.timer.unwrap();
        assert_eq!((timer.ends_at, timer.remaining), (Some(at(55)), None));
        // Paused after its end, before the thread moved it on: nothing is left, never less.
        let late = after(&[(0, start(25.0, 5.0)), (26, TimerAction::Pause)]);
        assert_eq!(late.timer.unwrap().remaining, Some(0));
        // Paused with the clock set back ten minutes since the start: never more than the phase is long.
        let set_back = after(&[(0, start(25.0, 5.0)), (-10, TimerAction::Pause)]);
        let timer = set_back.timer.unwrap();
        assert_eq!(timer.remaining, Some(25 * MINUTE));
        assert!(timer.is_sound());
    }

    #[test]
    fn a_clock_set_back_never_leaves_a_phase_longer_than_it_is() {
        let running = after(&[(0, start(25.0, 5.0))]).timer;
        // Ten minutes back: it ends 25 minutes from the new now, not 35.
        let (next, ends) = advance(running.clone(), at(-10));
        assert_eq!(ends, vec![]);
        assert_eq!(next.unwrap().ends_at, Some(at(15)));
        // An end within the phase's length stays as it was.
        assert_eq!(advance(running.clone(), at(5)), (running, vec![]));
        // And a change made then keeps it on disk.
        let folder = temp_folder("set-back");
        let path = folder.join("focus.json");
        let focus = focus_at(path.clone(), after(&[(0, start(25.0, 5.0))]));
        let (state, _) = focus.change(at(-10), false, |_, _| Ok(()));
        assert_eq!(state.timer.unwrap().ends_at, Some(at(15)));
        assert_eq!(load(&path).timer.unwrap().ends_at, Some(at(15)));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn pause_or_resume_with_nothing_to_pause_or_resume_changes_nothing() {
        let mut none = FocusState::default();
        for action in [TimerAction::Pause, TimerAction::Resume, TimerAction::SkipBreak, TimerAction::Stop] {
            assert_eq!(act(&mut none, &action, at(0)), Ok(()));
            assert_eq!(none, FocusState::default());
        }
        let running = after(&[(0, start(25.0, 5.0))]);
        let mut again = running.clone();
        act(&mut again, &TimerAction::Resume, at(3)).unwrap();
        assert_eq!(again, running);
        let paused = after(&[(0, start(25.0, 5.0)), (5, TimerAction::Pause)]);
        let mut again = paused.clone();
        act(&mut again, &TimerAction::Pause, at(9)).unwrap();
        assert_eq!(again, paused);
    }

    #[test]
    fn stop_ends_the_timer_and_keeps_the_task_and_lengths() {
        let mut state = after(&[(0, start(50.0, 10.0))]);
        state.task = Some(task("t1", "Write report"));
        act(&mut state, &TimerAction::Stop, at(3)).unwrap();
        assert_eq!(state.timer, None);
        assert_eq!(state.task, Some(task("t1", "Write report")));
        assert_eq!((state.work_minutes, state.break_minutes), (50, 10));
    }

    #[test]
    fn skip_break_ends_a_break_and_leaves_focus_time_alone() {
        let (during_break, _) = advance(after(&[(0, start(25.0, 5.0))]).timer, at(26));
        assert_eq!(during_break.as_ref().unwrap().phase, Phase::Break);
        let mut state = FocusState { timer: during_break, ..FocusState::default() };
        act(&mut state, &TimerAction::SkipBreak, at(27)).unwrap();
        assert_eq!(state.timer, None);
        let focusing = after(&[(0, start(25.0, 5.0))]);
        let mut state = focusing.clone();
        act(&mut state, &TimerAction::SkipBreak, at(3)).unwrap();
        assert_eq!(state, focusing);
    }

    #[test]
    fn lengths_out_of_range_or_not_whole_are_refused_with_a_sentence() {
        for (work, rest) in [(0.0, 5.0), (181.0, 5.0), (25.5, 5.0), (-1.0, 5.0), (25.0, 61.0), (25.0, -1.0), (25.0, 0.5), (f64::NAN, 5.0), (25.0, f64::INFINITY), (1e12, 5.0)] {
            let mut state = FocusState::default();
            assert_eq!(act(&mut state, &start(work, rest), at(0)), Err(LENGTH_PROBLEM.to_string()), "{work} / {rest}");
            assert_eq!(state, FocusState::default());
        }
        assert_eq!(LENGTH_PROBLEM, "A focus time is 1 to 180 minutes and a break 0 to 60.");
    }

    #[test]
    fn focus_time_that_ends_gives_way_to_its_break_from_where_it_ended() {
        let timer = after(&[(0, start(25.0, 5.0))]).timer;
        // Not yet.
        let (before, ends) = advance(timer.clone(), at(25) - 1);
        assert_eq!((before, ends), (timer.clone(), vec![]));
        // Noticed a minute late: the break still ends five minutes after the focus time did.
        let (next, ends) = advance(timer, at(26));
        assert_eq!(ends, [end(Phase::Work, 25, 25, 5)]);
        assert_eq!(next, Some(FocusTimer { phase: Phase::Break, ends_at: Some(at(30)), remaining: None, length: 5 * MINUTE, work_minutes: 25, break_minutes: 5 }));
    }

    #[test]
    fn focus_time_without_a_break_stops_the_timer() {
        let (next, ends) = advance(after(&[(0, start(25.0, 0.0))]).timer, at(25));
        assert_eq!(next, None);
        assert_eq!(ends, [end(Phase::Work, 25, 25, 0)]);
    }

    #[test]
    fn a_break_that_ends_stops_the_timer() {
        let (on_break, _) = advance(after(&[(0, start(25.0, 5.0))]).timer, at(25));
        let (next, ends) = advance(on_break, at(30));
        assert_eq!(next, None);
        assert_eq!(ends, [end(Phase::Break, 30, 25, 5)]);
    }

    #[test]
    fn both_ends_can_pass_in_one_call() {
        let (next, ends) = advance(after(&[(0, start(25.0, 5.0))]).timer, at(90));
        assert_eq!(next, None);
        assert_eq!(ends, [end(Phase::Work, 25, 25, 5), end(Phase::Break, 30, 25, 5)]);
    }

    #[test]
    fn a_paused_timer_never_moves_on() {
        let paused = after(&[(0, start(25.0, 5.0)), (10, TimerAction::Pause)]).timer;
        let (next, ends) = advance(paused.clone(), at(10_000));
        assert_eq!((next, ends), (paused, vec![]));
        assert_eq!(advance(None, at(10_000)), (None, vec![]));
    }

    #[test]
    fn only_the_latest_recent_end_since_the_thread_started_is_announced() {
        let started = at(0);
        // The latest only: after a sleep through both ends, the break's.
        let (_, ends) = advance(after(&[(0, start(25.0, 5.0))]).timer, at(31));
        assert_eq!(to_announce(ends.last().copied(), started, at(31)), Some(end(Phase::Break, 30, 25, 5)));
        // On time, and up to two minutes late.
        let work = end(Phase::Work, 25, 25, 5);
        assert_eq!(to_announce(Some(work), started, at(25)), Some(work));
        assert_eq!(to_announce(Some(work), started, at(27)), Some(work));
        // Older than that: the PC slept, or Tickpane was not running.
        assert_eq!(to_announce(Some(work), started, at(27) + 1), None);
        // Before the thread started.
        assert_eq!(to_announce(Some(end(Phase::Work, -1, 25, 5)), started, at(0)), None);
        assert_eq!(to_announce(None, started, at(0)), None);
    }

    #[test]
    fn a_task_from_the_page_is_checked_and_tidied() {
        let kept = checked_task(task("6Jf8VQXxpwv56VQ7", "  Write\treport\n  ")).unwrap();
        assert_eq!(kept.id, "6Jf8VQXxpwv56VQ7");
        assert_eq!(kept.title, "Write report");
        // Notion and Google ids are longer and have dashes; any letters are fine.
        assert!(checked_task(task("1a2b3c4d-5e6f-7a8b-9c0d-1e2f3a4b5c6d", "x")).is_ok());
        assert!(checked_task(task("ţară", "x")).is_ok());
        assert!(checked_task(task(&"a".repeat(2048), "x")).is_ok());
        // A Microsoft To Do step: list, task and step ids joined with `|`.
        let step = format!("{}|{}|{}", "AQMkADAwATM0MDAAMS0yMDkyLWVjMzYtMDACLTAwCgAuAAAD".repeat(3), "AAMkAGI2TG93AAA=".repeat(8), "AAAkAGI2-step_1");
        assert!(checked_task(task(&step, "x")).is_ok());
        for bad in ["", "a b", "a\tb", "a\u{0}b", "a\u{1b}b", "a\u{a0}b", " a", "a\n"] {
            assert_eq!(checked_task(task(bad, "x")), Err(TASK_PROBLEM.to_string()), "{bad:?}");
        }
        assert!(checked_task(task(&"a".repeat(2049), "x")).is_err());
        // Counted in characters, not bytes, and cut where it ends trimmed.
        let long = checked_task(task("t1", &"ș".repeat(600))).unwrap();
        assert_eq!(long.title.chars().count(), 500);
        let spaced = checked_task(task("t1", &format!("{} {}", "a".repeat(499), "b".repeat(10)))).unwrap();
        assert_eq!(spaced.title, "a".repeat(499));
        // A name of nothing but spaces is kept as no name.
        assert_eq!(checked_task(task("t1", " \u{7} ")).unwrap().title, "");
        assert_eq!(TASK_PROBLEM, "That task cannot be the focus: Tickpane does not recognise its id.");
    }

    #[test]
    fn the_notifications_say_what_ended_and_what_comes_next() {
        let plain = Look::default();
        let lines = |toast: &Toast| (toast.title.clone(), toast.lines.clone());
        assert_eq!(
            lines(&end_toast(end(Phase::Work, 25, 25, 5), Some("Write report"), plain)),
            ("Time for a break".to_string(), vec!["25 minutes of focus on “Write report” are done.".to_string(), "Your 5-minute break starts now.".to_string()])
        );
        assert_eq!(
            lines(&end_toast(end(Phase::Work, 25, 25, 5), None, plain)),
            ("Time for a break".to_string(), vec!["25 minutes of focus are done.".to_string(), "Your 5-minute break starts now.".to_string()])
        );
        assert_eq!(
            lines(&end_toast(end(Phase::Work, 1, 1, 0), Some("Write report"), plain)),
            ("Focus time is up".to_string(), vec!["1 minute of focus on “Write report” is done.".to_string()])
        );
        assert_eq!(lines(&end_toast(end(Phase::Work, 50, 50, 0), None, plain)), ("Focus time is up".to_string(), vec!["50 minutes of focus are done.".to_string()]));
        assert_eq!(lines(&end_toast(end(Phase::Work, 25, 25, 1), None, plain)).1[1], "Your 1-minute break starts now.");
        assert_eq!(
            lines(&end_toast(end(Phase::Break, 30, 25, 5), Some("Write report"), plain)),
            ("Break is over".to_string(), vec!["Back to “Write report” when you are ready.".to_string()])
        );
        assert_eq!(lines(&end_toast(end(Phase::Break, 30, 25, 5), None, plain)).1, ["Back to work when you are ready."]);
    }

    #[test]
    fn a_notification_is_quiet_one_at_a_time_and_has_no_buttons() {
        let toast = end_toast(end(Phase::Work, 25, 25, 5), Some("Write <b>report</b>"), Look::default());
        assert_eq!(toast.tag, "~focus");
        assert_eq!(toast.launch, "open");
        assert!(toast.buttons.is_empty() && toast.quiet && !toast.stays && toast.attribution.is_none());
        // The name is the user's own text: escaped like every other.
        let text = toasts::xml(&toast);
        assert!(text.contains("on “Write &lt;b&gt;report&lt;/b&gt;” are done.") && !text.contains("scenario"), "{text}");
        assert!(text.ends_with(r#"<audio silent="true"/></toast>"#), "{text}");
    }

    #[test]
    fn a_test_run_s_notification_says_so() {
        let labelled = Look { labelled: true, quiet: true };
        let toast = end_toast(end(Phase::Break, 30, 25, 5), None, labelled);
        assert_eq!(toast.title, "[Test] Break is over");
        assert_eq!(toast.attribution.as_deref(), Some("Test run against the mock API"));
        // For the README's pictures it looks like a release build's.
        let picture = end_toast(end(Phase::Break, 30, 25, 5), None, Look { labelled: false, quiet: true });
        assert_eq!(picture.title, "Break is over");
        assert!(picture.attribution.is_none() && picture.quiet);
    }

    #[test]
    fn the_state_is_sent_with_the_names_the_page_expects() {
        let state = FocusState {
            task: Some(FocusTask { source: SourceKind::GoogleTasks, id: "abc".into(), title: "Write report".into() }),
            timer: Some(FocusTimer { phase: Phase::Break, ends_at: None, remaining: Some(1_000), length: 300_000, work_minutes: 25, break_minutes: 5 }),
            work_minutes: 25,
            break_minutes: 5,
        };
        assert_eq!(
            serde_json::to_value(&state).unwrap(),
            serde_json::json!({
                "task": { "source": "googletasks", "id": "abc", "title": "Write report" },
                "timer": { "phase": "break", "endsAt": null, "remaining": 1000, "length": 300000, "workMinutes": 25, "breakMinutes": 5 },
                "workMinutes": 25,
                "breakMinutes": 5
            })
        );
        assert_eq!(serde_json::from_value::<FocusState>(serde_json::to_value(&state).unwrap()).unwrap(), state);
        assert_eq!(
            serde_json::to_value(FocusState::default()).unwrap(),
            serde_json::json!({ "task": null, "timer": null, "workMinutes": 25, "breakMinutes": 5 })
        );
        let running = FocusTimer::work(25, 5, at(0));
        assert_eq!(serde_json::to_value(&running).unwrap()["phase"], "work");
        assert_eq!(serde_json::to_value(&running).unwrap()["remaining"], serde_json::Value::Null);
        // What set_focus takes.
        let pinned: FocusTask = serde_json::from_str(r#"{"source":"notion","id":"p-1","title":"Plan"}"#).unwrap();
        assert_eq!(pinned.source, SourceKind::Notion);
    }

    #[test]
    fn the_timer_actions_are_read_the_way_the_page_sends_them() {
        let read = |text: &str| serde_json::from_str::<TimerAction>(text).unwrap();
        assert_eq!(read(r#"{"kind":"start","workMinutes":25,"breakMinutes":5}"#), start(25.0, 5.0));
        assert_eq!(read(r#"{"kind":"start","workMinutes":25.5,"breakMinutes":0}"#), start(25.5, 0.0));
        assert_eq!(read(r#"{"kind":"pause"}"#), TimerAction::Pause);
        assert_eq!(read(r#"{"kind":"resume"}"#), TimerAction::Resume);
        assert_eq!(read(r#"{"kind":"stop"}"#), TimerAction::Stop);
        assert_eq!(read(r#"{"kind":"skipBreak"}"#), TimerAction::SkipBreak);
        assert!(serde_json::from_str::<TimerAction>(r#"{"kind":"skip_break"}"#).is_err());
        assert!(serde_json::from_str::<TimerAction>(r#"{"kind":"start","work_minutes":25,"break_minutes":5}"#).is_err());
    }

    #[test]
    fn the_state_is_kept_on_disk_and_read_back() {
        let folder = temp_folder("round-trip");
        let path = folder.join("focus.json");
        let state = FocusState {
            task: Some(task("t1", "Write report")),
            timer: Some(FocusTimer { remaining: Some(MINUTE), ends_at: None, ..FocusTimer::work(50, 10, at(0)) }),
            work_minutes: 50,
            break_minutes: 10,
        };
        save(&path, &state).unwrap();
        let written: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["version"], 1);
        assert_eq!(written["workMinutes"], 50);
        assert!(!folder.join("focus.json.tmp").exists());
        assert_eq!(load(&path), state);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_missing_unreadable_or_other_version_file_gives_the_defaults() {
        let folder = temp_folder("defaults");
        let path = folder.join("focus.json");
        assert_eq!(load(&path), FocusState::default());
        // One that cannot be used is kept aside, under a name no earlier one has, never written over.
        let kept = |name: &str| fs::read_to_string(folder.join(name)).unwrap();
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path), FocusState::default());
        assert!(!path.exists());
        assert_eq!(kept("focus.unreadable.json"), "{ not json");
        let later = r#"{"version":2,"task":null,"timer":null,"workMinutes":50,"breakMinutes":10}"#;
        fs::write(&path, later).unwrap();
        assert_eq!(load(&path), FocusState::default());
        assert_eq!(kept("focus.unreadable-2.json"), later);
        assert_eq!(kept("focus.unreadable.json"), "{ not json");
        fs::write(&path, r#"{"task":null,"workMinutes":50,"breakMinutes":10}"#).unwrap();
        assert_eq!(load(&path), FocusState::default());
        assert!(folder.join("focus.unreadable-3.json").exists());
        // Not UTF-8 at all: kept aside too.
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(load(&path), FocusState::default());
        assert!(folder.join("focus.unreadable-4.json").exists() && !path.exists());
        // What does not make sense is left out.
        fs::write(
            &path,
            r#"{"version":1,"task":{"source":"todoist","id":"bad id","title":"x"},
                "timer":{"phase":"work","endsAt":1,"remaining":1,"length":1500000,"workMinutes":25,"breakMinutes":5},
                "workMinutes":500,"breakMinutes":5}"#,
        )
        .unwrap();
        assert_eq!(load(&path), FocusState::default());
        // And the rest is kept.
        fs::write(
            &path,
            r#"{"version":1,"task":{"source":"notion","id":"p-1","title":" Plan "},
                "timer":{"phase":"break","endsAt":1,"remaining":null,"length":60000,"workMinutes":25,"breakMinutes":5},
                "workMinutes":50,"breakMinutes":10}"#,
        )
        .unwrap();
        let read = load(&path);
        assert_eq!(read.task, Some(FocusTask { source: SourceKind::Notion, id: "p-1".into(), title: "Plan".into() }));
        assert_eq!((read.timer, read.work_minutes, read.break_minutes), (None, 50, 10));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn only_a_timer_this_module_could_have_made_is_read_back() {
        let running = FocusTimer::work(25, 5, at(0));
        assert!(running.is_sound());
        assert!(running.break_after(at(25)).unwrap().is_sound());
        assert!(FocusTimer { ends_at: None, remaining: Some(MINUTE), ..running.clone() }.is_sound());
        assert!(!FocusTimer { ends_at: None, remaining: None, ..running.clone() }.is_sound());
        assert!(!FocusTimer { ends_at: None, remaining: Some(26 * MINUTE), ..running.clone() }.is_sound());
        assert!(!FocusTimer { length: MINUTE, ..running.clone() }.is_sound());
        assert!(!FocusTimer { work_minutes: 181, length: 181 * MINUTE, ..running.clone() }.is_sound());
        assert!(!FocusTimer { phase: Phase::Break, break_minutes: 0, length: 0, ..running }.is_sound());
    }

    #[test]
    fn a_change_moves_the_timer_on_first_and_is_saved_at_once() {
        let folder = temp_folder("change");
        let path = folder.join("focus.json");
        let focus = focus_at(path.clone(), after(&[(0, start(25.0, 5.0))]));
        // Pinning a task leaves the timer as it is.
        let state = focus.pin(at(10), Some(task("t1", "Write report"))).unwrap();
        assert_eq!(state.task, Some(task("t1", "Write report")));
        assert_eq!(state.timer, Some(FocusTimer::work(25, 5, at(0))));
        assert_eq!(load(&path), state);
        assert_eq!(focus.shared.lock().revision, 1);
        assert!(focus.shared.lock().stirred);
        // Asked after the focus time ended, before the thread moved it on:
        // the break is running, and the end waits for the thread to announce.
        let (state, _) = focus.change(at(25), false, |_, _| Ok(()));
        assert_eq!(state.timer.unwrap().phase, Phase::Break);
        assert_eq!(focus.shared.lock().pending, Some(end(Phase::Work, 25, 25, 5)));
        assert_eq!(load(&path).timer.unwrap().phase, Phase::Break);
        // Nothing to change: nothing is written or counted.
        let revision = focus.shared.lock().revision;
        let _ = focus.change(at(26), false, |_, _| Ok(()));
        assert_eq!(focus.shared.lock().revision, revision);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn starting_stopping_or_skipping_drops_an_end_not_yet_announced() {
        let folder = temp_folder("drop-pending");
        // Stopped at the moment the focus time ended: no "Time for a break" after it.
        let focus = focus_at(folder.join("stop.json"), after(&[(0, start(25.0, 5.0))]));
        let state = focus.act_on_timer(at(25), &TimerAction::Stop).unwrap();
        assert_eq!(state.timer, None);
        assert_eq!(focus.shared.lock().pending, None);
        // Started afresh then, or the break that has just begun skipped: the same.
        let focus = focus_at(folder.join("start.json"), after(&[(0, start(25.0, 5.0))]));
        assert_eq!(focus.act_on_timer(at(25), &start(50.0, 10.0)).unwrap().timer, Some(FocusTimer::work(50, 10, at(25))));
        assert_eq!(focus.shared.lock().pending, None);
        let focus = focus_at(folder.join("skip.json"), after(&[(0, start(25.0, 5.0))]));
        assert_eq!(focus.act_on_timer(at(25), &TimerAction::SkipBreak).unwrap().timer, None);
        assert_eq!(focus.shared.lock().pending, None);
        // A refused change changes nothing, and the end found meanwhile still waits.
        let focus = focus_at(folder.join("refused.json"), after(&[(0, start(25.0, 5.0))]));
        assert_eq!(focus.act_on_timer(at(25), &start(0.0, 5.0)), Err(LENGTH_PROBLEM.to_string()));
        assert_eq!(focus.shared.lock().state.timer.as_ref().unwrap().phase, Phase::Break);
        assert_eq!(focus.shared.lock().pending, Some(end(Phase::Work, 25, 25, 5)));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn pausing_or_resuming_keeps_an_end_not_yet_announced() {
        let folder = temp_folder("keep-pending");
        // Paused just after the focus time ended, before the thread woke: the
        // break is what is paused, and "Time for a break" still comes.
        let focus = focus_at(folder.join("pause.json"), after(&[(0, start(25.0, 5.0))]));
        let timer = focus.act_on_timer(at(25), &TimerAction::Pause).unwrap().timer.unwrap();
        assert_eq!((timer.phase, timer.ends_at, timer.remaining), (Phase::Break, None, Some(5 * MINUTE)));
        assert_eq!(focus.shared.lock().pending, Some(end(Phase::Work, 25, 25, 5)));
        // Resumed then: the same.
        assert_eq!(focus.act_on_timer(at(25), &TimerAction::Resume).unwrap().timer.unwrap().ends_at, Some(at(30)));
        assert_eq!(focus.shared.lock().pending, Some(end(Phase::Work, 25, 25, 5)));
        // Pinning a task never drops it either.
        let _ = focus.pin(at(25), Some(task("t1", "Write report"))).unwrap();
        assert_eq!(focus.shared.lock().pending, Some(end(Phase::Work, 25, 25, 5)));
        assert!(TimerAction::Stop.replaces_phase() && TimerAction::SkipBreak.replaces_phase() && start(25.0, 5.0).replaces_phase());
        assert!(!TimerAction::Pause.replaces_phase() && !TimerAction::Resume.replaces_phase());
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_thread_sleeps_until_the_phase_ends_or_a_tick() {
        let running = FocusTimer::work(25, 5, at(0));
        assert_eq!(wait_for(at(25) - 20_000, Some(&running)), Duration::from_secs(20));
        assert_eq!(wait_for(at(0), Some(&running)), TICK);
        assert_eq!(wait_for(at(0), None), TICK);
        let paused = FocusTimer { ends_at: None, remaining: Some(MINUTE), ..running.clone() };
        assert_eq!(wait_for(at(0), Some(&paused)), TICK);
        // Never a busy loop, even when the clock says the end has passed.
        assert_eq!(wait_for(at(30), Some(&running)), Duration::from_millis(50));
    }
}
