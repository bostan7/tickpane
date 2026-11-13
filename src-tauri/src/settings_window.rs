//! The settings screen: an ordinary window with a taskbar button, opened from
//! the tray menu.
//!
//! It cannot be part of the widget, which lies behind every other window and
//! must stay there: settings have to be reachable while windows cover the
//! desktop. So this is a window like any program's. It comes to the front,
//! shows in the taskbar and in Alt+Tab, and can be found again after a click
//! elsewhere, which a popup that hides when it loses the keyboard could not.
//!
//! It is created when asked for and destroyed when closed, so it costs
//! nothing while it is not in use. It opens beside the widget, never over it,
//! so that a change to the widget's look can be watched while it is made.
//!
//! Only this file shows, places and focuses the window, and it never touches
//! the widget: the widget's place in the z-order stays with `desktop_pin`.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::effects::{self, Backdrop};
use crate::geometry::{self, Monitor};
use crate::win::{self, RawHwnd, Rect};

pub const LABEL: &str = "settings";

// Sizes are in logical pixels (what they would be at 100% scaling).
const WIDTH: f64 = 440.0;
/// Room for every section without scrolling, the two hotkey fields and a
/// warning under one of them included. Smaller screens scroll.
const HEIGHT: f64 = 960.0;
/// Room kept between this window and the widget, and to the edges of the screen.
const GAP: f64 = 16.0;
/// How long to wait for the page before showing the window regardless.
const SHOW_TIMEOUT: Duration = Duration::from_millis(1500);

/// A window is being created, and a second request must not create another.
static OPENING: AtomicBool = AtomicBool::new(false);
/// Where the new window was put, until it is first shown. A window moved
/// onto a monitor with another scale while it is hidden can be told of the
/// new scale only when it is shown, and the window layer then rescales it
/// from the size it had on the monitor it was made on; it goes back to this.
static PLACED: Mutex<Option<Rect>> = Mutex::new(None);

fn placed() -> std::sync::MutexGuard<'static, Option<Rect>> {
    PLACED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Opens the settings window beside the widget, or brings it to the front if
/// it is open already.
pub fn open(app: &AppHandle, widget: RawHwnd) {
    if app.get_webview_window(LABEL).is_some() {
        bring_forward(app);
        return;
    }
    if OPENING.swap(true, Relaxed) {
        return;
    }
    // A window with a web view cannot be created from inside an event handler
    // on the main thread: WebView2 needs that thread free to finish the job.
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(error) = create(&app, widget) {
            eprintln!("settings: could not open the window: {error}");
        }
        OPENING.store(false, Relaxed);
    });
}

/// The page has drawn its first frame, so the window can be shown.
pub fn ready(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if !window.is_visible().unwrap_or(false) {
        bring_forward(app);
    }
}

pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        if let Err(error) = window.close() {
            eprintln!("settings: could not close the window: {error}");
        }
    }
}

fn create(app: &AppHandle, widget: RawHwnd) -> tauri::Result<()> {
    // Created hidden: it is styled and placed first, and shown once the page has something to paint.
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("settings.html".into()))
        .title("Tickpane settings")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .maximizable(false)
        .visible(false)
        .focused(true)
        .build()?;
    let raw = window.hwnd()?.0 as isize;
    app.run_on_main_thread(move || {
        // The skin's glass, only denser, as for the quick-add popup: this
        // window lies over application windows, which may be white.
        effects::apply(raw, Backdrop::from_env(), effects::popup_tint());
        // At the scale of the widget's monitor, whatever monitor the window was made on.
        let target = placement(widget);
        *placed() = Some(target);
        geometry::move_to(raw, target);
    })?;

    // Safety net for `ready`: if the page never reports, show the window anyway.
    std::thread::sleep(SHOW_TIMEOUT);
    ready(app);
    Ok(())
}

/// On screen, out of the taskbar if it was minimized, and in front with the keyboard.
fn bring_forward(app: &AppHandle) {
    let handle = app.clone();
    // On the main thread, where each step has happened before the next one looks.
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(LABEL) else {
            return;
        };
        // Each of these can only fail if the window has just been closed.
        let _ = window.unminimize();
        let _ = window.show();
        // Shown for the first time: where it was put, at the size for that monitor's scale.
        let target = placed().take();
        if let (Some(target), Ok(hwnd)) = (target, window.hwnd()) {
            let raw = hwnd.0 as isize;
            if win::window_rect(win::hwnd(raw)) != Some(target) {
                geometry::move_to(raw, target);
            }
        }
        let _ = window.set_focus();
        // The window layer asks Windows once. Windows says no when the user
        // has clicked or typed elsewhere since asking for the settings, which
        // takes a moment to appear, and the window would then open behind
        // their work. They asked for it, so it insists.
        if let Ok(hwnd) = window.hwnd() {
            if !win::take_foreground(hwnd.0 as isize) {
                eprintln!("settings: Windows did not bring the window to the front");
            }
        }
    });
}

fn placement(widget: RawHwnd) -> Rect {
    let monitor = geometry::monitor_of(widget).or_else(geometry::primary_monitor);
    match monitor {
        Some(monitor) => beside(win::window_rect(win::hwnd(widget)), &monitor),
        None => Rect { left: 0, top: 0, right: WIDTH as i32, bottom: HEIGHT as i32 },
    }
}

/// Where the window opens on the widget's monitor, in physical pixels: next to
/// the widget, on the side with more room, level with its top. With room on
/// neither side, or no widget to go by, it goes to the middle of the screen.
fn beside(widget: Option<Rect>, monitor: &Monitor) -> Rect {
    let physical = |logical: f64| (logical * monitor.scale).round() as i32;
    let work = monitor.work;
    let gap = physical(GAP);
    let width = physical(WIDTH).min(work.width()).max(1);
    let height = physical(HEIGHT).min(work.height() - 2 * gap).max(1);
    let centred = work.left + (work.width() - width) / 2;

    let (left, top) = match widget {
        Some(widget) => {
            let on_the_left = widget.left - gap - width;
            let on_the_right = widget.right + gap;
            let fits_left = on_the_left >= work.left;
            let fits_right = on_the_right + width <= work.right;
            let more_room_left = widget.left - work.left >= work.right - widget.right;
            let left = match (fits_left, fits_right) {
                (true, true) if more_room_left => on_the_left,
                (true, true) => on_the_right,
                (true, false) => on_the_left,
                (false, true) => on_the_right,
                (false, false) => centred,
            };
            (left, widget.top)
        }
        None => (centred, work.top + (work.height() - height) / 2),
    };
    let highest = work.top + gap;
    let top = top.clamp(highest, (work.bottom - gap - height).max(highest));
    Rect { left, top, right: left + width, bottom: top + height }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2560x1440 at 150% with a 72-pixel taskbar at the bottom.
    fn monitor() -> Monitor {
        let bounds = Rect { left: 0, top: 0, right: 2560, bottom: 1440 };
        let work = Rect { left: 0, top: 0, right: 2560, bottom: 1368 };
        Monitor { name: "TEST".into(), bounds, work, scale: 1.5, primary: true }
    }

    fn overlaps(a: Rect, b: Rect) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    #[test]
    fn opens_beside_a_widget_in_the_corner_and_level_with_it() {
        // The widget where a new installation puts it: top right, 360 by 520 logical pixels.
        let widget = Rect { left: 1984, top: 36, right: 2524, bottom: 816 };
        let rect = beside(Some(widget), &monitor());
        // 960 logical pixels do not fit here: as tall as the work area allows,
        // with a gap above and below, so it cannot be level with the widget.
        assert_eq!((rect.width(), rect.height()), (660, 1368 - 2 * 24));
        assert_eq!(rect.right, widget.left - 24);
        assert_eq!(rect.top, 24);
        assert!(!overlaps(rect, widget));
        // On a taller screen it is.
        let tall = Monitor { work: Rect { left: 0, top: 0, right: 2560, bottom: 2088 }, ..monitor() };
        assert_eq!(beside(Some(widget), &tall).top, widget.top);
    }

    #[test]
    fn goes_to_the_side_that_has_room() {
        let at_the_left = Rect { left: 36, top: 600, right: 576, bottom: 1300 };
        let rect = beside(Some(at_the_left), &monitor());
        assert_eq!(rect.left, at_the_left.right + 24);
        assert!(!overlaps(rect, at_the_left));
        // Level with the widget would run off the bottom, so it moves up to fit.
        assert_eq!(rect.bottom, 1368 - 24);
    }

    #[test]
    fn falls_back_to_the_middle_when_the_widget_leaves_no_room() {
        let across = Rect { left: 300, top: 100, right: 2300, bottom: 900 };
        let rect = beside(Some(across), &monitor());
        assert_eq!(rect.left, (2560 - 660) / 2);
        // And with no widget to go by, it is centred both ways.
        let alone = beside(None, &monitor());
        assert_eq!((alone.left, alone.top), ((2560 - 660) / 2, (1368 - 1320) / 2));
    }

    fn inside(rect: Rect, area: Rect) -> bool {
        rect.left >= area.left && rect.top >= area.top && rect.right <= area.right && rect.bottom <= area.bottom
    }

    /// A monitor with a taskbar 48 logical pixels high, and a widget of 360 by
    /// 520 logical pixels in its top-right corner, 24 from the edges.
    fn widget_monitor(bounds: Rect, scale: f64) -> (Monitor, Rect) {
        let physical = |logical: f64| (logical * scale).round() as i32;
        let work = Rect { bottom: bounds.bottom - physical(48.0), ..bounds };
        let right = bounds.right - physical(24.0);
        let top = bounds.top + physical(24.0);
        let widget = Rect { left: right - physical(360.0), top, right, bottom: top + physical(520.0) };
        (Monitor { name: "TEST".into(), bounds, work, scale, primary: false }, widget)
    }

    #[test]
    fn opens_at_the_widget_monitors_scale_wherever_that_monitor_is() {
        let monitors = [
            // Above the primary monitor and reaching left of it, at 100%.
            (Rect { left: -640, top: -1620, right: 3200, bottom: 0 }, 1.0),
            // Left of it, at 200%.
            (Rect { left: -3840, top: 0, right: 0, bottom: 2160 }, 2.0),
            // Above and left of it, at 150%.
            (Rect { left: -2560, top: -1440, right: 0, bottom: 0 }, 1.5),
            // A small one above it at 200%: the window is as tall as it allows.
            (Rect { left: 0, top: -1200, right: 1920, bottom: 0 }, 2.0),
        ];
        for (bounds, scale) in monitors {
            let (monitor, widget) = widget_monitor(bounds, scale);
            let rect = beside(Some(widget), &monitor);
            let gap = (GAP * scale).round() as i32;
            assert!(inside(rect, monitor.work), "{bounds:?} at {scale}: {rect:?}");
            assert!(!overlaps(rect, widget), "{bounds:?} at {scale}: {rect:?}");
            // As wide as 440 logical pixels at that scale, and as tall as 960 where they fit.
            assert_eq!(rect.width(), (WIDTH * scale).round() as i32, "{bounds:?} at {scale}");
            let tallest = monitor.work.height() - 2 * gap;
            assert_eq!(rect.height(), ((HEIGHT * scale).round() as i32).min(tallest), "{bounds:?} at {scale}");
            // Left of the widget, with the gap at that scale.
            assert_eq!(rect.right, widget.left - gap, "{bounds:?} at {scale}");
        }
        // Worked out by hand for the monitor left of the primary one at 200%.
        let (monitor, widget) = widget_monitor(monitors[1].0, 2.0);
        assert_eq!(widget, Rect { left: -768, top: 48, right: -48, bottom: 1088 });
        assert_eq!(beside(Some(widget), &monitor), Rect { left: -1680, top: 48, right: -800, bottom: 1968 });
        // With no widget to go by, it is centred on the monitor it is given.
        let alone = beside(None, &monitor);
        assert_eq!((alone.left, alone.right), (-2360, -1480));
        assert!(inside(alone, monitor.work));
    }

    #[test]
    fn stays_inside_a_monitor_smaller_than_itself() {
        let work = Rect { left: 0, top: 0, right: 400, bottom: 500 };
        let small = Monitor { name: "TEST".into(), bounds: work, work, scale: 1.0, primary: true };
        let rect = beside(None, &small);
        assert_eq!((rect.left, rect.right), (0, 400));
        assert_eq!((rect.top, rect.bottom), (16, 484));
    }
}
