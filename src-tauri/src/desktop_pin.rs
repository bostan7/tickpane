//! Keeps the widget on the desktop layer: behind every application window, yet
//! still visible when "Show desktop" (Win+D) raises the desktop.
//!
//! How it works
//! ------------
//! The widget stays an ordinary top-level window. One rule is enforced: it sits
//! *immediately above the desktop icon host* in the z-order. The icon host is the
//! top-level window that owns `SHELLDLL_DefView`: Progman on Windows 11 24H2 and
//! later, a WorkerW on older builds.
//!
//! * Normally the host is the bottom-most window, so "just above the host" is
//!   below every application window.
//! * "Show desktop" raises the host above the application windows. Following it
//!   keeps the widget visible.
//!
//! The same rule is right in both states, so a wrong guess about whether "Show
//! desktop" is active can never leave the widget covering other windows.
//!
//! If there is no icon host (Explorer is not running, or another shell is in
//! use) the widget falls back to a plain always-on-bottom window.
//!
//! Everything here runs on the UI thread that owns the widget window.
//!
//! Peeking
//! -------
//! The one exception to the rule is a peek: the user asks to see the widget
//! in front of their windows (the peek hotkey), and it comes to the front with
//! the keyboard for as long as it keeps the keyboard. The peek is over the
//! moment anything else gets the keyboard, and then the rule applies again.
//! Losing the keyboard ends it, so whatever the way out (Esc, a click
//! elsewhere, Win+D, locking the screen, another window of the app opening),
//! the widget cannot stay in front of the user's work. Four things watch for
//! that, each enough on its own: the widget's own `WM_ACTIVATE`, the foreground
//! hook, the timer, and Windows' notice that the session is being locked. An
//! Explorer restart, which leaves the keyboard where it was, ends a peek too,
//! because the place to go back to has changed.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU8, Ordering::Relaxed};
use std::sync::OnceLock;

use serde::Serialize;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, FindWindowExW, GetClassNameW, GetForegroundWindow, GetShellWindow, GetTopWindow,
    GetWindow, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, KillTimer, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, GWL_EXSTYLE, GWL_STYLE,
    GW_HWNDNEXT, GW_HWNDPREV, GW_OWNER, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOP, SC_MAXIMIZE, SC_MINIMIZE,
    SIZE_MAXIMIZED, SIZE_MINIMIZED, SPI_SETWORKAREA, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNA, SW_SHOWNOACTIVATE, WA_INACTIVE, WINDOWPOS,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_ACTIVATE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENTERSIZEMOVE,
    WM_EXITSIZEMOVE, WM_NCDESTROY, WM_SETTINGCHANGE, WM_SIZE, WM_STYLECHANGING, WM_SYSCOMMAND, WM_TIMER,
    WM_WINDOWPOSCHANGING,
    WM_WTSSESSION_CHANGE, WNDCLASSW, WS_DISABLED, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_VISIBLE, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use crate::geometry;
use crate::win::{self, RawHwnd};

const SUBCLASS_ID: usize = 0x7469_636B; // "tick"

const TIMER_POLL: usize = 1;
const TIMER_BURST: usize = 2;
const TIMER_DISPLAY: usize = 3;

/// How often the rule is re-checked while nothing is happening.
const POLL_IDLE_MS: u32 = 250;
/// Faster while the desktop is raised, so the widget drops back quickly afterwards.
const POLL_RAISED_MS: u32 = 100;
/// After a foreground change the z-order can settle a few frames later; check in a short burst.
const BURST_INTERVAL_MS: u32 = 15;
const BURST_TICKS: u32 = 10;
/// Monitor changes arrive in a flurry; wait for it to end before reacting.
const DISPLAY_SETTLE_MS: u32 = 700;
/// Upper bound when walking the z-order, in case windows vanish underneath us.
const WALK_LIMIT: usize = 8192;
/// At most this many other copies' widgets may lie between the widget and the
/// desktop's icon host (`rests_on`).
const NEIGHBOUR_LIMIT: usize = 16;

const MODE_DESKTOP: u8 = 0;
const MODE_FALLBACK: u8 = 1;
const MODE_DISABLED: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PinMode {
    /// Following the desktop icon host.
    Desktop,
    /// No icon host found; plain always-on-bottom.
    Fallback,
    /// Pinning switched off (`TICKPANE_PIN=off`).
    Disabled,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinStatus {
    pub mode: PinMode,
    /// "Show desktop" is currently active.
    pub show_desktop: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum PinEvent {
    /// `status()` changed.
    StatusChanged,
    /// The user finished dragging or resizing the widget.
    MovedByUser,
    /// Monitors, the work area or the widget's scale changed and things have settled.
    DisplayChanged,
    /// A peek began or ended; `is_peeking()` says which. Sent at the start
    /// before the widget comes to the front, so that it can be unfolded unseen.
    PeekChanged,
}

type Listener = Box<dyn Fn(PinEvent) + Send + Sync>;

static WIDGET: AtomicIsize = AtomicIsize::new(0);
/// Hidden helper window parked at the bottom of the z-order. It owns the timers
/// and, by staying put, shows whether the desktop has been raised above it.
static SENTINEL: AtomicIsize = AtomicIsize::new(0);
static ENABLED: AtomicBool = AtomicBool::new(false);
/// The user hid the widget; also true until it is first shown.
static HIDDEN: AtomicBool = AtomicBool::new(true);
/// Set while we change the z-order ourselves, so the guard lets it through.
static SELF_Z: AtomicBool = AtomicBool::new(false);
static RAISED: AtomicBool = AtomicBool::new(false);
static MODE: AtomicU8 = AtomicU8::new(MODE_DISABLED);
static BURST_LEFT: AtomicU32 = AtomicU32::new(0);
static RESTORE_MESSAGE: AtomicU32 = AtomicU32::new(0);
/// Posted to the widget when it loses the keyboard during a peek, so that the
/// peek ends once Windows has finished handing the keyboard over.
static END_PEEK_MESSAGE: AtomicU32 = AtomicU32::new(0);
static LISTENER: OnceLock<Listener> = OnceLock::new();

/// The widget is in front of the windows, with the keyboard, for a look.
static PEEKING: AtomicBool = AtomicBool::new(false);
/// The window that had the keyboard when the peek began, which gets it back.
/// The widget itself when it had the keyboard already.
static PEEK_PREVIOUS: AtomicIsize = AtomicIsize::new(0);
/// The desktop icon host when the peek began. Another one, or none, means
/// Explorer has restarted or gone.
static PEEK_HOST: AtomicIsize = AtomicIsize::new(0);
/// Whether "Show desktop" was on when the peek began. Turning it on or off
/// ends the peek, even when Explorer does not take the keyboard with it, as
/// when the desktop is shown by another program rather than by Win+D itself.
static PEEK_RAISED: AtomicBool = AtomicBool::new(false);
/// The user is dragging or resizing the widget.
static IN_SIZE_MOVE: AtomicBool = AtomicBool::new(false);

/// Where the keyboard goes when a peek ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyboardTo {
    /// Wherever it is: it has gone where the user sent it.
    Stays,
    /// The window that had it before the peek.
    Previous,
    /// The desktop, which the user has just asked to see.
    Desktop,
}

/// Takes over the widget window: tool-window styles, z-order rule, and the
/// timers and hooks that maintain it. With `enabled` false only the style and
/// move/display notifications are set up, and the window behaves normally.
pub fn install(
    widget: RawHwnd,
    enabled: bool,
    listener: impl Fn(PinEvent) + Send + Sync + 'static,
) -> Result<(), String> {
    let hwnd = win::hwnd(widget);
    if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
        return Err("the widget window handle is not valid".into());
    }
    if WIDGET.swap(widget, Relaxed) != 0 {
        return Err("desktop pinning is already installed".into());
    }
    ENABLED.store(enabled, Relaxed);
    MODE.store(if enabled { MODE_FALLBACK } else { MODE_DISABLED }, Relaxed);
    let _ = LISTENER.set(Box::new(listener));

    unsafe {
        let restore_name = win::wide("Tickpane.RestoreWidget");
        RESTORE_MESSAGE.store(RegisterWindowMessageW(restore_name.as_ptr()), Relaxed);
        let end_peek_name = win::wide("Tickpane.EndPeek");
        END_PEEK_MESSAGE.store(RegisterWindowMessageW(end_peek_name.as_ptr()), Relaxed);

        if SetWindowSubclass(hwnd, Some(widget_proc), SUBCLASS_ID, 0) == 0 {
            return Err("could not hook the widget window".into());
        }

        // Tool window: no taskbar button, not in Alt+Tab, present on every virtual
        // desktop. No minimize or maximize box, so "Show desktop" leaves it alone.
        // The subclass re-applies these whenever the windowing layer rewrites styles.
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ((ex_style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW) as isize);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !(WS_MINIMIZEBOX | WS_MAXIMIZEBOX)) as isize);
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );

        let sentinel = create_sentinel();
        if sentinel.is_null() {
            return Err("could not create the helper window".into());
        }
        SENTINEL.store(sentinel as isize, Relaxed);
        // Locking the screen ends a peek. Without the notice, the lock screen
        // taking the keyboard ends it all the same, a moment later.
        if WTSRegisterSessionNotification(sentinel, NOTIFY_FOR_THIS_SESSION) == 0 {
            eprintln!("desktop pinning: Windows will not say when the screen is locked");
        }

        if enabled {
            // Start at the bottom so the widget is never shown above other windows,
            // even if finding the desktop host fails.
            set_z(sentinel, HWND_BOTTOM);
            set_z(hwnd, HWND_BOTTOM);

            // Foreground and minimize/restore events are when "Show desktop" starts
            // and ends. Without the hook the timer still keeps the rule, less promptly.
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_MINIMIZEEND,
                null_mut(),
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
        }
        SetTimer(sentinel, TIMER_POLL, POLL_IDLE_MS, None);
    }

    sync();
    Ok(())
}

pub fn status() -> PinStatus {
    let mode = match MODE.load(Relaxed) {
        MODE_DESKTOP => PinMode::Desktop,
        MODE_FALLBACK => PinMode::Fallback,
        _ => PinMode::Disabled,
    };
    PinStatus { mode, show_desktop: RAISED.load(Relaxed) }
}

/// The widget is in front of the windows for a look.
pub fn is_peeking() -> bool {
    PEEKING.load(Relaxed)
}

/// Shows or hides the widget without giving it focus. Hiding ends a peek
/// first, and the keyboard goes back to the window that had it.
pub fn set_visible(visible: bool) {
    let hwnd = win::hwnd(WIDGET.load(Relaxed));
    if hwnd.is_null() {
        return;
    }
    if !visible {
        end_peek(true);
    }
    HIDDEN.store(!visible, Relaxed);
    unsafe {
        ShowWindow(hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
    }
    if visible {
        sync();
    }
}

/// Brings the widget in front of every window and gives it the keyboard,
/// until `end_peek` or until anything else takes the keyboard. A widget the
/// user hid shows for as long. Returns whether the peek began: Windows may
/// refuse the keyboard, and without it there is no peek, because nothing
/// would then tell when to end it.
pub fn peek() -> bool {
    let widget = win::hwnd(WIDGET.load(Relaxed));
    if widget.is_null() || unsafe { IsWindow(widget) } == 0 {
        return false;
    }
    if PEEKING.load(Relaxed) {
        return true;
    }
    let had_keyboard = unsafe { GetForegroundWindow() };
    // The keyboard first, as for the quick-add popup: until the widget has it,
    // what the user types goes to the window they were in. Becoming the
    // foreground window does not raise the widget, since the subclass strips
    // every change of place that is not ours.
    if !win::take_foreground(widget as RawHwnd) {
        eprintln!("peek: Windows did not give the widget the keyboard");
        return false;
    }
    let host = find_icon_host();
    PEEK_PREVIOUS.store(had_keyboard as RawHwnd, Relaxed);
    PEEK_HOST.store(host as RawHwnd, Relaxed);
    PEEK_RAISED.store(desktop_raised(host), Relaxed);
    PEEKING.store(true, Relaxed);
    // A folded widget opens out before it is seen.
    notify(PinEvent::PeekChanged);
    unsafe {
        if HIDDEN.load(Relaxed) {
            ShowWindow(widget, SW_SHOWNA);
        }
    }
    // The top of the ordinary windows, not above windows that are kept on top:
    // should a peek ever outlive its end, the next window the user activates
    // still comes over it.
    set_z(widget, HWND_TOP);
    if is_topmost(widget) {
        set_z(widget, HWND_NOTOPMOST);
    }
    true
}

/// Ends a peek: the widget goes back directly above the desktop, and one the
/// user hid goes again. With `hand_back`, the window that had the keyboard
/// before the peek gets it back, if the widget still has it; after a click
/// elsewhere it is already where the user wants it. Does nothing when there
/// is no peek.
pub fn end_peek(hand_back: bool) {
    finish_peek(if hand_back { KeyboardTo::Previous } else { KeyboardTo::Stays });
}

fn finish_peek(keyboard: KeyboardTo) {
    if !PEEKING.swap(false, Relaxed) {
        return;
    }
    let previous = win::hwnd(PEEK_PREVIOUS.swap(0, Relaxed));
    PEEK_HOST.store(0, Relaxed);
    let widget = win::hwnd(WIDGET.load(Relaxed));
    if !widget.is_null() && unsafe { IsWindow(widget) } != 0 {
        if HIDDEN.load(Relaxed) {
            unsafe {
                ShowWindow(widget, SW_HIDE);
            }
        }
        // Back above the desktop host, by the rule that holds the rest of the time.
        sync();
        if keyboard != KeyboardTo::Stays && unsafe { GetForegroundWindow() } == widget {
            let target = if keyboard == KeyboardTo::Desktop { find_icon_host() } else { previous };
            give_keyboard_back(widget, target);
        }
    }
    notify(PinEvent::PeekChanged);
    start_burst();
}

/// Hands the keyboard to the window that had it before the peek. If that
/// window has gone, the window in front gets it, or the desktop when there is
/// none, as when a window closes.
fn give_keyboard_back(widget: HWND, previous: HWND) {
    if previous == widget {
        // The widget had it before the peek, and keeps it.
        return;
    }
    // A window that is gone, or only hidden by the window manager (the
    // notification a reminder was clicked in), goes to the window in front.
    let target = if is_on_screen(previous) && is_shown(previous) { previous } else { front_window(widget) };
    if target.is_null() {
        eprintln!("peek: there is no window to give the keyboard back to");
        return;
    }
    let given = unsafe {
        SetForegroundWindow(target);
        GetForegroundWindow() == target
    };
    if !given {
        eprintln!("peek: Windows did not give the keyboard back");
    }
}

/// Re-evaluates the desktop state and restores the z-order rule. Cheap enough to
/// run on every timer tick and foreground change.
fn sync() {
    let widget = win::hwnd(WIDGET.load(Relaxed));
    if widget.is_null() || unsafe { IsWindow(widget) } == 0 {
        return;
    }
    // During a peek the widget stays in front, until the peek no longer holds.
    if hold_peek(widget) {
        return;
    }
    if !ENABLED.load(Relaxed) {
        return;
    }
    let sentinel = win::hwnd(SENTINEL.load(Relaxed));

    let host = find_icon_host();
    let (mode, raised) = if host.is_null() {
        // No Explorer desktop: stay below everything except our own helper window.
        let below = unsafe { GetWindow(widget, GW_HWNDNEXT) };
        if !below.is_null() && below != sentinel {
            set_z(widget, HWND_BOTTOM);
        }
        (MODE_FALLBACK, false)
    } else {
        let raised = desktop_raised(host);
        follow_host(widget, host, raised);
        (MODE_DESKTOP, raised)
    };

    let mode_changed = MODE.swap(mode, Relaxed) != mode;
    let raised_changed = RAISED.swap(raised, Relaxed) != raised;
    if raised_changed && !sentinel.is_null() {
        let interval = if raised { POLL_RAISED_MS } else { POLL_IDLE_MS };
        unsafe {
            SetTimer(sentinel, TIMER_POLL, interval, None);
        }
    }
    if mode_changed || raised_changed {
        notify(PinEvent::StatusChanged);
    }
}

/// While a peek lasts: keeps the widget in front of the other windows, or
/// ends the peek once it no longer holds, which puts the widget back. Returns
/// false when there is no peek.
fn hold_peek(widget: HWND) -> bool {
    if !PEEKING.load(Relaxed) {
        return false;
    }
    let host = find_icon_host();
    if host as RawHwnd != PEEK_HOST.load(Relaxed) {
        // Explorer restarted, or its desktop went away. The keyboard has not
        // moved, so it is handed back as after Esc.
        finish_peek(KeyboardTo::Previous);
    } else if unsafe { GetForegroundWindow() } != widget {
        // Something else has the keyboard: a click elsewhere, Alt+Tab, Win+D,
        // the lock screen, another window of this app.
        finish_peek(KeyboardTo::Stays);
    } else if desktop_raised(host) != PEEK_RAISED.load(Relaxed) {
        // "Show desktop" came or went, and the keyboard did not go with it.
        // The user wants the desktop: giving the keyboard back to their window
        // would bring the windows back over it.
        finish_peek(KeyboardTo::Desktop);
    } else {
        keep_in_front(widget);
    }
    true
}

/// "Show desktop" is on: the desktop host has been raised from the bottom of
/// the z-order. The sentinel never moves, so a host that is no longer below
/// it has been raised.
fn desktop_raised(host: HWND) -> bool {
    let sentinel = win::hwnd(SENTINEL.load(Relaxed));
    !host.is_null() && !sentinel.is_null() && !is_below(sentinel, host)
}

/// Puts the widget back on top if an ordinary window has come over it during
/// a peek without taking the keyboard, such as one that opened by itself.
fn keep_in_front(widget: HWND) {
    let mut above = unsafe { GetWindow(widget, GW_HWNDPREV) };
    for _ in 0..WALK_LIMIT {
        if above.is_null() {
            return;
        }
        // Windows that are kept on top stay there; the widget's own, such as a
        // tooltip of its page, stay over it anyway.
        let owned = unsafe { GetWindow(above, GW_OWNER) } == widget;
        if !owned && !is_topmost(above) && is_shown(above) {
            set_z(widget, HWND_TOP);
            return;
        }
        above = unsafe { GetWindow(above, GW_HWNDPREV) };
    }
}

/// The first window in front that someone works in (shown, not kept on top,
/// not a tool window, not owned, not the widget), or else the desktop, as
/// Windows hands on the keyboard when a window closes.
fn front_window(widget: HWND) -> HWND {
    let host = find_icon_host();
    let mut window = unsafe { GetTopWindow(null_mut()) };
    while !window.is_null() && window != host {
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
        let owned = !unsafe { GetWindow(window, GW_OWNER) }.is_null();
        if window != widget && !owned && style & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0 && is_shown(window) {
            return window;
        }
        window = unsafe { GetWindow(window, GW_HWNDNEXT) };
    }
    host
}

/// Visible on screen: shown, not minimized, and not hidden by the window
/// manager (a window of another virtual desktop, or an app being suspended).
fn is_shown(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let cloaked = unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, &mut cloaked as *mut u32 as *mut _, 4) == 0 && cloaked != 0
    };
    !cloaked && unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 }
}

fn is_on_screen(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { IsWindow(hwnd) != 0 && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 }
}

/// Finds the top-level window that hosts the desktop icons, or null.
fn find_icon_host() -> HWND {
    let def_view = win::wide("SHELLDLL_DefView");
    let worker_class = win::wide("WorkerW");
    unsafe {
        let shell = GetShellWindow();
        if !shell.is_null() && !FindWindowExW(shell, null_mut(), def_view.as_ptr(), null()).is_null() {
            return shell;
        }
        // Before 24H2 the icon view can live in a WorkerW next to Progman.
        let mut worker = null_mut();
        for _ in 0..WALK_LIMIT {
            worker = FindWindowExW(null_mut(), worker, worker_class.as_ptr(), null());
            if worker.is_null() {
                break;
            }
            if !FindWindowExW(worker, null_mut(), def_view.as_ptr(), null()).is_null() {
                return worker;
            }
        }
        null_mut()
    }
}

/// Puts the widget directly above the host unless it is already there.
fn follow_host(widget: HWND, host: HWND, raised: bool) {
    unsafe {
        if rests_on(widget, host) {
            return;
        }
        insert_above(widget, host);
        if GetWindow(widget, GW_HWNDNEXT) == host || is_below(widget, host) {
            // Directly above, or above with something wedged in between; the next
            // tick tightens it up.
            return;
        }

        // The insert did not put us above the host at all.
        if !raised {
            set_z(widget, HWND_BOTTOM);
        } else if desktop_has_focus(widget, host) {
            // Last resort, and only while the user is looking at the desktop.
            set_z(widget, HWND_TOP);
        }
    }
}

/// The window below the widget is the host, or only other copies' widgets lie
/// between them. Those keep to this same rule: the test copies of other
/// checkouts, and the user's copy beside a test copy (identity.rs). One of
/// them has to come second, and if each moved under the other in turn, both
/// would move on every tick.
fn rests_on(widget: HWND, host: HWND) -> bool {
    let mut below = unsafe { GetWindow(widget, GW_HWNDNEXT) };
    for _ in 0..NEIGHBOUR_LIMIT {
        if below == host {
            return true;
        }
        if below.is_null() || !is_other_widget(widget, below) {
            return false;
        }
        below = unsafe { GetWindow(below, GW_HWNDNEXT) };
    }
    false
}

/// Another program's window of the widget's class with the widget's title:
/// another copy's widget. A window of another program gives its title
/// without being asked through its messages, so this cannot hang on it.
fn is_other_widget(widget: HWND, other: HWND) -> bool {
    let (mut ours, mut theirs) = (0u32, 0u32);
    unsafe {
        GetWindowThreadProcessId(widget, &mut ours);
        GetWindowThreadProcessId(other, &mut theirs);
    }
    ours != 0 && theirs != 0 && ours != theirs && class_of(widget) == class_of(other) && title_of(widget) == title_of(other)
}

fn class_of(hwnd: HWND) -> Vec<u16> {
    let mut name = [0u16; 128];
    let length = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    name[..length.max(0) as usize].to_vec()
}

fn title_of(hwnd: HWND) -> Vec<u16> {
    let mut title = [0u16; 64];
    let length = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
    title[..length.max(0) as usize].to_vec()
}

unsafe fn insert_above(widget: HWND, host: HWND) {
    let above_host = GetWindow(host, GW_HWNDPREV);
    if above_host.is_null() || (is_topmost(above_host) && !is_topmost(host)) {
        // The host is the highest non-topmost window, so no application window is
        // above it; the top of the non-topmost band is right next to it.
        set_z(widget, HWND_TOP);
    } else {
        set_z(widget, above_host);
    }
    // Never stay topmost: that would put the widget over the user's windows.
    if is_topmost(widget) && !is_topmost(host) {
        set_z(widget, HWND_NOTOPMOST);
    }
}

fn is_topmost(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}

/// True if `target` comes somewhere after `from` in the z-order.
fn is_below(from: HWND, target: HWND) -> bool {
    let mut current = from;
    for _ in 0..WALK_LIMIT {
        current = unsafe { GetWindow(current, GW_HWNDNEXT) };
        if current.is_null() {
            return false;
        }
        if current == target {
            return true;
        }
    }
    false
}

fn desktop_has_focus(widget: HWND, host: HWND) -> bool {
    let foreground = unsafe { GetForegroundWindow() };
    foreground.is_null() || foreground == host || foreground == widget
}

fn set_z(hwnd: HWND, insert_after: HWND) {
    SELF_Z.store(true, Relaxed);
    unsafe {
        SetWindowPos(
            hwnd,
            insert_after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
    SELF_Z.store(false, Relaxed);
}

fn start_burst() {
    let sentinel = win::hwnd(SENTINEL.load(Relaxed));
    if sentinel.is_null() {
        return;
    }
    BURST_LEFT.store(BURST_TICKS, Relaxed);
    unsafe {
        SetTimer(sentinel, TIMER_BURST, BURST_INTERVAL_MS, None);
    }
}

fn notify(event: PinEvent) {
    if let Some(listener) = LISTENER.get() {
        listener(event);
    }
}

/// Whether the widget may be on screen: the user has not hidden it, or a peek is showing it.
fn may_show() -> bool {
    !HIDDEN.load(Relaxed) || PEEKING.load(Relaxed)
}

unsafe fn create_sentinel() -> HWND {
    let class_name = win::wide("TickpaneDesktopSentinel");
    let title = win::wide("Tickpane helper");
    let instance = GetModuleHandleW(null());
    let class = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(sentinel_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
    };
    RegisterClassW(&class);
    // Never shown, never activated; it only needs a place in the z-order.
    CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        class_name.as_ptr(),
        title.as_ptr(),
        WS_POPUP | WS_DISABLED,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        instance,
        null(),
    )
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    _hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND || event == EVENT_SYSTEM_MINIMIZESTART || event == EVENT_SYSTEM_MINIMIZEEND {
        sync();
        start_burst();
    }
}

unsafe extern "system" fn sentinel_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_TIMER => {
            match wparam {
                TIMER_POLL => sync(),
                TIMER_BURST => {
                    sync();
                    if BURST_LEFT.fetch_sub(1, Relaxed) <= 1 {
                        BURST_LEFT.store(0, Relaxed);
                        KillTimer(hwnd, TIMER_BURST);
                    }
                }
                TIMER_DISPLAY => {
                    KillTimer(hwnd, TIMER_DISPLAY);
                    notify(PinEvent::DisplayChanged);
                    sync();
                }
                _ => {}
            }
            return 0;
        }
        WM_DISPLAYCHANGE => {
            SetTimer(hwnd, TIMER_DISPLAY, DISPLAY_SETTLE_MS, None);
        }
        WM_SETTINGCHANGE if wparam as u32 == SPI_SETWORKAREA => {
            SetTimer(hwnd, TIMER_DISPLAY, DISPLAY_SETTLE_MS, None);
        }
        WM_WTSSESSION_CHANGE => match wparam as u32 {
            // The lock screen is coming. Whatever it does with the keyboard, the
            // widget is back above the desktop before it shows.
            WTS_SESSION_LOCK => end_peek(true),
            // Windows puts the windows back as they were; make sure of the widget's place.
            WTS_SESSION_UNLOCK => {
                sync();
                start_burst();
            }
            _ => {}
        },
        WM_WINDOWPOSCHANGING => {
            // The sentinel is only useful if nothing but us moves it.
            if !SELF_Z.load(Relaxed) {
                (*(lparam as *mut WINDOWPOS)).flags |= SWP_NOZORDER;
            }
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

unsafe extern "system" fn widget_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        WM_WINDOWPOSCHANGING => {
            // Clicking the widget activates it, and activation normally raises a
            // window. Strip every z-order change that did not come from `set_z`.
            if ENABLED.load(Relaxed) && !SELF_Z.load(Relaxed) {
                (*(lparam as *mut WINDOWPOS)).flags |= SWP_NOZORDER;
            }
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) as u32 == WA_INACTIVE && PEEKING.load(Relaxed) {
                // Another window has the keyboard. The peek ends once Windows has
                // finished the switch, not in the middle of it.
                PostMessageW(hwnd, END_PEEK_MESSAGE.load(Relaxed), 0, 0);
            }
        }
        WM_STYLECHANGING => {
            // The windowing layer rewrites both style words whenever a flag such as
            // "resizable" changes. Put our requirements back before they apply.
            let styles = &mut *(lparam as *mut STYLESTRUCT);
            if wparam as i32 == GWL_EXSTYLE {
                styles.styleNew = (styles.styleNew | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
            } else if wparam as i32 == GWL_STYLE {
                styles.styleNew &= !(WS_MINIMIZEBOX | WS_MAXIMIZEBOX);
                // Visibility is ours alone (see `set_visible` and `peek`).
                if may_show() {
                    styles.styleNew |= WS_VISIBLE;
                } else {
                    styles.styleNew &= !WS_VISIBLE;
                }
            }
        }
        WM_SYSCOMMAND => {
            let command = (wparam & 0xFFF0) as u32;
            if command == SC_MINIMIZE || command == SC_MAXIMIZE {
                return 0;
            }
        }
        WM_SIZE => {
            // If something minimized or maximized the widget anyway, undo it once
            // this message has been handled.
            if wparam as u32 == SIZE_MINIMIZED || wparam as u32 == SIZE_MAXIMIZED {
                PostMessageW(hwnd, RESTORE_MESSAGE.load(Relaxed), 0, 0);
            }
        }
        WM_ENTERSIZEMOVE => IN_SIZE_MOVE.store(true, Relaxed),
        WM_EXITSIZEMOVE => {
            IN_SIZE_MOVE.store(false, Relaxed);
            notify(PinEvent::MovedByUser);
        }
        WM_DPICHANGED => {
            // The widget's scale has changed: the user gave its monitor another
            // scale, or the widget came onto a monitor with another one. Once
            // things have settled it is laid out again at its logical placement,
            // as after a display change (`TIMER_DISPLAY`). Not while the user is
            // dragging it there, which saves the new place when they let go, and
            // not inside `geometry::move_to`, which gives it the right size for the
            // new scale itself. The window layer rescales the window as before.
            if !IN_SIZE_MOVE.load(Relaxed) && !geometry::moving() {
                let sentinel = win::hwnd(SENTINEL.load(Relaxed));
                if !sentinel.is_null() {
                    SetTimer(sentinel, TIMER_DISPLAY, DISPLAY_SETTLE_MS, None);
                }
            }
        }
        WM_NCDESTROY => {
            // A drag that never saw WM_EXITSIZEMOVE must not hold back the DPI notice for good.
            IN_SIZE_MOVE.store(false, Relaxed);
            RemoveWindowSubclass(hwnd, Some(widget_proc), SUBCLASS_ID);
        }
        other if other != 0 && other == RESTORE_MESSAGE.load(Relaxed) => {
            if may_show() {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            return 0;
        }
        other if other != 0 && other == END_PEEK_MESSAGE.load(Relaxed) => {
            // Unless the widget has the keyboard again by now.
            if PEEKING.load(Relaxed) && GetForegroundWindow() != hwnd {
                end_peek(false);
            }
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}
