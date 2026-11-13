//! The quick-add popup: a small window the global hotkey opens above whatever
//! the user is doing, to type one task and get back to work.
//!
//! It is created once, hidden, when the app starts. Showing it is then
//! immediate, and it can take the keyboard inside the very message that
//! carries the hotkey, which is when Windows allows it: a press of a hotkey
//! gives the thread that registered it the right to come to the foreground.
//! Whether that worked is checked, not assumed, and the page is told. See
//! `take_keyboard`.
//!
//! This window is separate from the desktop-pinned widget and never touches
//! it; the widget's place in the z-order stays with `desktop_pin`.
//!
//! Everything here runs on the UI thread.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;

use serde::Serialize;
use tauri::{AppHandle, Emitter, WebviewUrl, WebviewWindowBuilder};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, IsIconic, IsWindowVisible, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST, STYLESTRUCT, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, WA_INACTIVE, WM_ACTIVATE,
    WM_NCDESTROY, WM_STYLECHANGING, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_VISIBLE,
};

use crate::effects::{self, Backdrop};
use crate::geometry::{self, Monitor};
use crate::win::{self, Rect};

pub const LABEL: &str = "quick-add";
/// Tells the page the popup is on screen, and whether it has the keyboard.
const SHOWN_EVENT: &str = "quick-add-shown";
const HIDDEN_EVENT: &str = "quick-add-hidden";
const SUBCLASS_ID: usize = 0x7175_6164; // "quad"

// Sizes are in logical pixels (what they would be at 100% scaling).
const WIDTH: f64 = 560.0;
/// The height until the page has measured what it shows.
const DEFAULT_HEIGHT: u32 = 84;
const MIN_HEIGHT: f64 = 48.0;
const MAX_HEIGHT: f64 = 320.0;
/// Room kept to the edges of a monitor too narrow for the full width.
const MARGIN: f64 = 16.0;
/// How far down the free part of the screen the popup sits: above the middle,
/// where the eye already is, and clear of most dialogs.
const TOP_FRACTION: f64 = 0.24;

/// Window classes of the desktop and the taskbar.
const SHELL_CLASSES: [&str; 4] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// On screen, with or without the keyboard.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// The window that had the keyboard when the popup opened, which gets it back.
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);
/// How tall the page says its content is, in logical pixels.
static HEIGHT: AtomicU32 = AtomicU32::new(DEFAULT_HEIGHT);
static APP: OnceLock<AppHandle> = OnceLock::new();

#[derive(Clone, Serialize)]
struct Shown {
    /// The popup has the keyboard. False when Windows would not hand it over,
    /// and when the popup came back by itself to report a failure.
    focused: bool,
}

/// Creates the popup, hidden. Call once, at startup.
pub fn create(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("quick-add.html".into()))
        .title("Tickpane quick add")
        .inner_size(WIDTH, f64::from(DEFAULT_HEIGHT))
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        // Above the user's windows, including any that are themselves kept on top.
        .always_on_top(true)
        .visible(false)
        .focused(false)
        .build()?;
    let raw = window.hwnd()?.0 as isize;
    let hwnd = win::hwnd(raw);

    // The widget's glass in the skin's colour, only denser: the popup lies over
    // application windows, which may be white, where the widget only ever has
    // the wallpaper behind it. A new skin re-tints it (app::retint_popups).
    effects::apply(raw, Backdrop::from_env(), effects::popup_tint());
    unsafe {
        if SetWindowSubclass(hwnd, Some(popup_proc), SUBCLASS_ID, 0) == 0 {
            return Err("could not hook the quick-add window".into());
        }
        // A tool window: no taskbar button and no place in Alt+Tab, for a window
        // that is only on screen while it is being typed into.
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ((ex_style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW) as isize);
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    let _ = APP.set(app.clone());
    WINDOW.store(raw, Relaxed);
    Ok(())
}

/// Shows the popup on the monitor the user is working on and gives it the
/// keyboard. If it is open already, nothing new is opened: it is the same
/// window, and it keeps what has been typed.
pub fn open(app: &AppHandle) {
    let hwnd = window();
    if hwnd.is_null() {
        return;
    }
    let foreground = unsafe { GetForegroundWindow() };
    let focused = foreground == hwnd || {
        PREVIOUS.store(foreground as isize, Relaxed);
        SHOWN.store(true, Relaxed);
        // The keyboard first, before the window is even on screen. Until the
        // popup has it, what the user types goes to the other program, and
        // once something has gone there, so has the right to take the
        // keyboard that the hotkey gave. The window comes on screen the moment
        // the keyboard arrives (WM_ACTIVATE in `popup_proc`), which is before
        // this call returns: it goes on to hand the keyboard to the page,
        // which takes several times longer than everything else together.
        let taken = take_keyboard(hwnd);
        // Refused: the popup is shown all the same, and can be clicked on.
        come_on_screen(hwnd);
        taken
    };
    emit(app, SHOWN_EVENT, Shown { focused });
}

/// Puts the popup on the monitor the user is working on, unless it is on
/// screen already: one that is waiting there without the keyboard stays put.
fn come_on_screen(hwnd: HWND) {
    if unsafe { IsWindowVisible(hwnd) } != 0 {
        return;
    }
    let target = place(hwnd, win::hwnd(PREVIOUS.load(Relaxed)));
    show(hwnd);
    settle(hwnd, target);
}

/// Hides the popup. If it had the keyboard, the window that had it before gets it back.
pub fn close(app: &AppHandle) {
    hide(app, true);
}

/// Puts the popup back on screen without the keyboard, which the user may be
/// using elsewhere: for saying that a task they sent and turned away from was
/// not added.
pub fn reveal(app: &AppHandle) {
    let hwnd = window();
    if hwnd.is_null() || SHOWN.swap(true, Relaxed) {
        return;
    }
    let target = place(hwnd, unsafe { GetForegroundWindow() });
    show(hwnd);
    settle(hwnd, target);
    emit(app, SHOWN_EVENT, Shown { focused: false });
}

/// The page says how tall its content is, in logical pixels, and the window follows.
pub fn set_height(logical: f64) {
    if !logical.is_finite() {
        return;
    }
    let height = logical.clamp(MIN_HEIGHT, MAX_HEIGHT).ceil() as u32;
    if HEIGHT.swap(height, Relaxed) == height {
        return;
    }
    let hwnd = window();
    let (Some(rect), Some(monitor)) = (win::window_rect(hwnd), geometry::monitor_of(hwnd as isize)) else {
        return;
    };
    let physical = (f64::from(height) * monitor.scale).round() as i32;
    unsafe {
        SetWindowPos(hwnd, null_mut(), 0, 0, rect.width(), physical, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

fn hide(app: &AppHandle, hand_back: bool) {
    // Hiding can come twice: giving the keyboard back below makes Windows
    // report that the popup lost it.
    if !SHOWN.swap(false, Relaxed) {
        return;
    }
    let hwnd = window();
    let previous = win::hwnd(PREVIOUS.swap(0, Relaxed));
    // Only while the popup still has the keyboard: if the user has already
    // clicked somewhere else, that is where it belongs.
    let has_keyboard = unsafe { GetForegroundWindow() } == hwnd;
    if hand_back && has_keyboard && is_on_screen(previous) && !bring_forward(previous) {
        // Windows then picks a window itself once the popup is hidden.
        eprintln!("quick add: could not give the keyboard back to the window that had it");
    }
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
    }
    emit(app, HIDDEN_EVENT, ());
}

/// On screen and above other windows, without activating it: taking the
/// keyboard is a separate step, because Windows may refuse it.
fn show(hwnd: HWND) {
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

/// Gives the popup the keyboard and says whether Windows went along.
///
/// A press of the hotkey makes this the program the user last used, and
/// Windows lets that program come to the foreground. The right lasts only
/// until a key press goes to another program, which happens to someone who
/// types on without a pause, and it is absent when the popup is opened some
/// other way. So when the plain request is refused, this produces an input
/// that does nothing (a mouse movement of no distance), which makes this the
/// program that produced the last input, and asks once more. Checked on
/// Windows 11 (build 26200): the plain request is granted after the hotkey,
/// and where it is refused the second one is granted.
fn take_keyboard(hwnd: HWND) -> bool {
    if bring_forward(hwnd) {
        return true;
    }
    let nothing = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: 0, time: 0, dwExtraInfo: 0 } },
    };
    unsafe {
        SendInput(1, &nothing, std::mem::size_of::<INPUT>() as i32);
    }
    let taken = bring_forward(hwnd);
    if !taken {
        eprintln!("quick add: Windows did not give the popup the keyboard");
    }
    taken
}

/// Asks Windows to put a window in the foreground and checks that it did.
fn bring_forward(hwnd: HWND) -> bool {
    unsafe {
        SetForegroundWindow(hwnd);
        GetForegroundWindow() == hwnd
    }
}

/// Puts the hidden popup where it opens on the monitor the user works on, at
/// that monitor's scale, and says where that is.
fn place(hwnd: HWND, foreground: HWND) -> Option<Rect> {
    let monitor = working_monitor(foreground)?;
    let target = popup_rect(&monitor, f64::from(HEIGHT.load(Relaxed)));
    geometry::move_to(hwnd as isize, target);
    Some(target)
}

/// Once on screen, the popup is put back where `place` put it if it is not
/// there. A window that was moved onto a monitor with another scale while it
/// was hidden can be told of the new scale only when it is shown, and the
/// window layer then rescales it from the size it had on the monitor before.
fn settle(hwnd: HWND, target: Option<Rect>) {
    if let Some(target) = target {
        if win::window_rect(hwnd) != Some(target) {
            geometry::move_to(hwnd as isize, target);
        }
    }
}

/// The monitor the user is working on: the one with the window they are typing
/// into. The desktop and the taskbar do not say, so then it is the one the
/// mouse pointer is on.
fn working_monitor(foreground: HWND) -> Option<Monitor> {
    let of_window = if is_on_screen(foreground) && !is_shell(foreground) {
        geometry::monitor_of(foreground as isize)
    } else {
        None
    };
    of_window.or_else(geometry::monitor_at_pointer).or_else(geometry::primary_monitor)
}

/// Where the popup goes on a monitor, in physical pixels: centred, above the middle.
fn popup_rect(monitor: &Monitor, height: f64) -> Rect {
    let physical = |logical: f64| (logical * monitor.scale).round() as i32;
    let work = monitor.work;
    let width = physical(WIDTH).min(work.width() - 2 * physical(MARGIN)).max(1);
    let height = physical(height).min(work.height()).max(1);
    let left = work.left + (work.width() - width) / 2;
    let top = work.top + (f64::from(work.height() - height) * TOP_FRACTION).round() as i32;
    Rect { left, top, right: left + width, bottom: top + height }
}

fn is_on_screen(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 }
}

fn is_shell(hwnd: HWND) -> bool {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    let class = String::from_utf16_lossy(&name[..length.max(0) as usize]);
    SHELL_CLASSES.contains(&class.as_str())
}

fn window() -> HWND {
    win::hwnd(WINDOW.load(Relaxed))
}

fn emit<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    if let Err(error) = app.emit_to(LABEL, event, payload) {
        eprintln!("could not send {event} to the quick-add window: {error}");
    }
}

unsafe extern "system" fn popup_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        WM_ACTIVATE => {
            if let Some(app) = APP.get() {
                if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                    // The user clicked or switched somewhere else.
                    hide(app, false);
                } else if SHOWN.load(Relaxed) {
                    // The keyboard has arrived: through `open`, which is waiting for
                    // this to put the window on screen, or through a click on a
                    // popup that was already there without it.
                    come_on_screen(hwnd);
                    emit(app, SHOWN_EVENT, Shown { focused: true });
                }
            }
        }
        WM_STYLECHANGING => {
            // The windowing layer rewrites both style words whenever one of its
            // flags changes. Keep what was set here.
            let styles = &mut *(lparam as *mut STYLESTRUCT);
            if wparam as i32 == GWL_EXSTYLE {
                styles.styleNew = (styles.styleNew | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
            } else if wparam as i32 == GWL_STYLE {
                if SHOWN.load(Relaxed) {
                    styles.styleNew |= WS_VISIBLE;
                } else {
                    styles.styleNew &= !WS_VISIBLE;
                }
            }
        }
        WM_NCDESTROY => {
            WINDOW.store(0, Relaxed);
            RemoveWindowSubclass(hwnd, Some(popup_proc), SUBCLASS_ID);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(work: Rect, scale: f64) -> Monitor {
        Monitor { name: "TEST".into(), bounds: work, work, scale, primary: true }
    }

    #[test]
    fn sits_centred_above_the_middle_at_the_monitors_scale() {
        // 2560x1440 at 150% with a 48-pixel taskbar at the bottom.
        let work = Rect { left: 0, top: 0, right: 2560, bottom: 1392 };
        let rect = popup_rect(&monitor(work, 1.5), 86.0);
        assert_eq!((rect.width(), rect.height()), (840, 129));
        assert_eq!(rect.left, 860);
        assert_eq!(rect.top, 303);
    }

    #[test]
    fn stays_on_a_monitor_to_the_left_of_the_primary_one() {
        let work = Rect { left: -1920, top: 0, right: 0, bottom: 1040 };
        let rect = popup_rect(&monitor(work, 1.0), 86.0);
        assert_eq!((rect.left, rect.right), (-1240, -680));
        assert!(rect.top > 0 && rect.bottom < 1040);
    }

    fn inside(rect: Rect, area: Rect) -> bool {
        rect.left >= area.left && rect.top >= area.top && rect.right <= area.right && rect.bottom <= area.bottom
    }

    #[test]
    fn is_the_same_size_to_the_eye_on_monitors_with_other_scales_and_places() {
        // Work areas with a taskbar of 48 logical pixels: one above the primary
        // monitor and reaching left of it, one left of it, one above and left.
        let cases = [
            (Rect { left: -640, top: -1620, right: 3200, bottom: -48 }, 1.0),
            (Rect { left: -3840, top: 0, right: 0, bottom: 2064 }, 2.0),
            (Rect { left: -2560, top: -1440, right: 0, bottom: -72 }, 1.5),
            (Rect { left: 0, top: 0, right: 2560, bottom: 1368 }, 1.5),
        ];
        for (work, scale) in cases {
            let rect = popup_rect(&monitor(work, scale), 86.0);
            assert!(inside(rect, work), "{work:?} at {scale}: {rect:?}");
            assert_eq!(rect.width(), (WIDTH * scale).round() as i32, "{work:?} at {scale}");
            assert_eq!(rect.height(), (86.0 * scale).round() as i32, "{work:?} at {scale}");
            // Centred across, and the same share of the free height above it.
            assert!(((rect.left - work.left) - (work.right - rect.right)).abs() <= 1, "{rect:?}");
            let above = f64::from(rect.top - work.top) / f64::from(work.height() - rect.height());
            assert!((above - TOP_FRACTION).abs() < 0.01, "{above}");
        }
        // Worked out by hand, for the monitor above at 100% and the one at the left at 200%.
        assert_eq!(popup_rect(&monitor(cases[0].0, 1.0), 86.0), Rect { left: 1000, top: -1263, right: 1560, bottom: -1177 });
        assert_eq!(popup_rect(&monitor(cases[1].0, 2.0), 86.0), Rect { left: -2480, top: 454, right: -1360, bottom: 626 });
    }

    #[test]
    fn narrows_on_a_monitor_too_small_for_it() {
        let work = Rect { left: 0, top: 0, right: 500, bottom: 300 };
        let rect = popup_rect(&monitor(work, 1.0), 86.0);
        assert_eq!((rect.left, rect.right), (16, 484));
    }
}
