//! Where the widget sits: monitor lookup, and saving and restoring its placement.
//!
//! A placement is stored relative to the nearest corner of its monitor, in
//! DPI-independent units. A widget parked in the top-right corner therefore stays
//! there when the resolution or scaling changes, and goes back to its monitor
//! when that monitor is plugged in again.

use std::ptr::{null, null_mut};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
};

use crate::win::{self, RawHwnd, Rect};

// Sizes are in logical pixels (what the size would be at 100% scaling).
pub const DEFAULT_WIDTH: f64 = 360.0;
pub const DEFAULT_HEIGHT: f64 = 520.0;
pub const MIN_WIDTH: f64 = 280.0;
pub const MIN_HEIGHT: f64 = 220.0;
/// As wide as the settings screen makes the widget. Dragging an edge can go further.
pub const MAX_WIDTH: f64 = 800.0;
/// How tall the widget is when it is folded down to its title, at normal text size.
pub const COMPACT_HEIGHT: f64 = 46.0;
/// Stands for "no limit" where the window layer wants a largest width.
pub const UNLIMITED: f64 = 100_000.0;
const DEFAULT_MARGIN: f64 = 24.0;

const MONITORINFOF_PRIMARY: u32 = 1;

#[derive(Clone, Debug)]
pub struct Monitor {
    /// Device name such as `\\.\DISPLAY1`.
    pub name: String,
    pub bounds: Rect,
    /// Bounds minus the taskbar and other docked bars.
    pub work: Rect,
    /// 1.0 at 100% scaling, 1.5 at 150%, and so on.
    pub scale: f64,
    pub primary: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedGeometry {
    pub monitor: String,
    /// Measure `dx` from the monitor's right edge instead of its left.
    pub anchor_right: bool,
    /// Measure `dy` from the monitor's bottom edge instead of its top.
    pub anchor_bottom: bool,
    /// Gaps to the anchored edges, in logical pixels.
    pub dx: f64,
    pub dy: f64,
    /// Size in logical pixels.
    pub width: f64,
    pub height: f64,
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn collect(monitor: HMONITOR, _dc: HDC, _clip: *mut RECT, data: LPARAM) -> BOOL {
        let list = &mut *(data as *mut Vec<Monitor>);
        if let Some(found) = describe(monitor) {
            list.push(found);
        }
        1 // keep enumerating
    }

    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(null_mut(), null(), Some(collect), &mut list as *mut Vec<Monitor> as LPARAM);
    }
    list
}

/// The monitor a window is on (the nearest one if it straddles several).
pub fn monitor_of(raw: RawHwnd) -> Option<Monitor> {
    let hwnd = win::hwnd(raw);
    if hwnd.is_null() {
        return None;
    }
    unsafe { describe(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) }
}

/// The monitor the mouse pointer is on.
pub fn monitor_at_pointer() -> Option<Monitor> {
    let mut point = POINT { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut point) == 0 {
            return None;
        }
        describe(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST))
    }
}

/// The primary monitor, or any monitor if Windows names none as primary.
pub fn primary_monitor() -> Option<Monitor> {
    let mut all = monitors();
    let primary = all.iter().position(|monitor| monitor.primary).unwrap_or(0);
    (!all.is_empty()).then(|| all.swap_remove(primary))
}

unsafe fn describe(monitor: HMONITOR) -> Option<Monitor> {
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) == 0 {
        return None;
    }

    let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
    if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) != 0 || dpi_x == 0 {
        dpi_x = 96;
    }

    let name_len = info.szDevice.iter().position(|&unit| unit == 0).unwrap_or(info.szDevice.len());
    Some(Monitor {
        name: String::from_utf16_lossy(&info.szDevice[..name_len]),
        bounds: info.monitorInfo.rcMonitor.into(),
        work: info.monitorInfo.rcWork.into(),
        scale: f64::from(dpi_x) / 96.0,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

/// Describes where the window is now, in a form that survives display changes.
pub fn capture(raw: RawHwnd) -> Option<SavedGeometry> {
    let rect = win::window_rect(win::hwnd(raw))?;
    let monitor = monitor_of(raw)?;
    let bounds = monitor.bounds;

    // Anchor to whichever side the widget's centre is closer to.
    let anchor_right = rect.left + rect.width() / 2 > bounds.left + bounds.width() / 2;
    let anchor_bottom = rect.top + rect.height() / 2 > bounds.top + bounds.height() / 2;
    let dx = if anchor_right { bounds.right - rect.right } else { rect.left - bounds.left };
    let dy = if anchor_bottom { bounds.bottom - rect.bottom } else { rect.top - bounds.top };

    Some(SavedGeometry {
        monitor: monitor.name,
        anchor_right,
        anchor_bottom,
        dx: f64::from(dx) / monitor.scale,
        dy: f64::from(dy) / monitor.scale,
        width: f64::from(rect.width()) / monitor.scale,
        height: f64::from(rect.height()) / monitor.scale,
    })
}

/// Moves the window to its saved placement, or to the default one (top-right of
/// the primary monitor) when nothing is saved.
///
/// `folded` is the height in logical pixels of a widget that is folded down to
/// its title. It takes the place of the saved height, which stays saved for
/// when the widget is opened again. The edges the placement is anchored to do
/// not move, so a widget in the top half of the screen folds up towards its
/// title and one in the bottom half folds down towards the edge of the screen.
pub fn place(raw: RawHwnd, saved: Option<&SavedGeometry>, folded: Option<f64>) {
    let all = monitors();
    let Some(primary) = all.iter().find(|monitor| monitor.primary).or(all.first()) else {
        return;
    };

    let fallback = default_geometry(primary);
    let wanted = saved.unwrap_or(&fallback);
    // A monitor that is gone falls back to the primary one, keeping the corner and gaps.
    let monitor = all.iter().find(|monitor| monitor.name == wanted.monitor).unwrap_or(primary);
    move_to(raw, resolve(wanted, monitor, folded));
}

/// Moves and sizes a window, in physical pixels, without activating it or
/// changing its place in the z-order.
pub fn move_to(raw: RawHwnd, target: Rect) {
    let hwnd = win::hwnd(raw);
    unsafe {
        // Two steps: arriving on a monitor with different scaling makes the window
        // rescale itself, so the final size is applied once it is already there.
        SetWindowPos(hwnd, null_mut(), target.left, target.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        SetWindowPos(
            hwnd,
            null_mut(),
            target.left,
            target.top,
            target.width(),
            target.height(),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Turns a saved placement into physical pixels on `monitor`, kept inside its
/// work area. With `folded`, that height is used as it is: a folded widget is
/// lower than the smallest size an open one may have.
fn resolve(geometry: &SavedGeometry, monitor: &Monitor, folded: Option<f64>) -> Rect {
    let physical = |logical: f64| (logical * monitor.scale).round() as i32;
    let (bounds, work) = (monitor.bounds, monitor.work);

    let min_width = physical(MIN_WIDTH).min(work.width());
    let min_height = physical(MIN_HEIGHT).min(work.height());
    let width = physical(geometry.width).clamp(min_width, work.width().max(min_width));
    let height = match folded {
        Some(folded) => physical(folded).clamp(1, work.height().max(1)),
        None => physical(geometry.height).clamp(min_height, work.height().max(min_height)),
    };

    let left = if geometry.anchor_right {
        bounds.right - physical(geometry.dx) - width
    } else {
        bounds.left + physical(geometry.dx)
    };
    let top = if geometry.anchor_bottom {
        bounds.bottom - physical(geometry.dy) - height
    } else {
        bounds.top + physical(geometry.dy)
    };

    let left = left.clamp(work.left, (work.right - width).max(work.left));
    let top = top.clamp(work.top, (work.bottom - height).max(work.top));
    Rect { left, top, right: left + width, bottom: top + height }
}

fn default_geometry(monitor: &Monitor) -> SavedGeometry {
    SavedGeometry {
        monitor: monitor.name.clone(),
        anchor_right: true,
        anchor_bottom: false,
        dx: DEFAULT_MARGIN,
        dy: DEFAULT_MARGIN,
        width: DEFAULT_WIDTH,
        height: DEFAULT_HEIGHT,
    }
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

    fn saved(anchor_right: bool, anchor_bottom: bool, width: f64) -> SavedGeometry {
        SavedGeometry { monitor: "TEST".into(), anchor_right, anchor_bottom, dx: 24.0, dy: 60.0, width, height: 520.0 }
    }

    #[test]
    fn a_new_installation_sits_in_the_top_right_corner() {
        let rect = resolve(&default_geometry(&monitor()), &monitor(), None);
        assert_eq!((rect.width(), rect.height()), (540, 780));
        assert_eq!((rect.right, rect.top), (2560 - 36, 36));
    }

    #[test]
    fn a_wider_widget_grows_away_from_the_edge_it_is_anchored_to() {
        let narrow = resolve(&saved(true, false, 360.0), &monitor(), None);
        let wide = resolve(&saved(true, false, 500.0), &monitor(), None);
        assert_eq!(narrow.right, wide.right);
        assert_eq!((narrow.width(), wide.width()), (540, 750));
        // Anchored to the left, it is the left edge that stays.
        let left_narrow = resolve(&saved(false, false, 360.0), &monitor(), None);
        let left_wide = resolve(&saved(false, false, 500.0), &monitor(), None);
        assert_eq!((left_narrow.left, left_wide.left), (36, 36));
        assert_eq!(left_wide.width(), 750);
    }

    #[test]
    fn the_width_stays_between_the_smallest_size_and_the_screen() {
        assert_eq!(resolve(&saved(true, false, 100.0), &monitor(), None).width(), 420);
        let huge = resolve(&saved(true, false, 5000.0), &monitor(), None);
        assert_eq!((huge.left, huge.right), (0, 2560));
    }

    #[test]
    fn a_folded_widget_keeps_the_edge_it_is_anchored_to() {
        // In the top half it folds up to where its title is.
        let open = resolve(&saved(true, false, 360.0), &monitor(), None);
        let folded = resolve(&saved(true, false, 360.0), &monitor(), Some(COMPACT_HEIGHT));
        assert_eq!((folded.top, folded.left, folded.right), (open.top, open.left, open.right));
        assert_eq!(folded.height(), 69);
        // In the bottom half it folds down, towards the edge of the screen.
        let low_open = resolve(&saved(true, true, 360.0), &monitor(), None);
        let low_folded = resolve(&saved(true, true, 360.0), &monitor(), Some(COMPACT_HEIGHT));
        assert_eq!(low_folded.bottom, low_open.bottom);
        assert_eq!(low_folded.height(), 69);
    }

    #[test]
    fn folding_leaves_the_saved_size_alone_and_follows_the_text_size() {
        let geometry = saved(true, false, 360.0);
        let larger_text = resolve(&geometry, &monitor(), Some((COMPACT_HEIGHT * 1.3).round()));
        assert_eq!(larger_text.height(), 90);
        // The placement itself still holds the height to open to.
        assert_eq!(geometry.height, 520.0);
        assert_eq!(resolve(&geometry, &monitor(), None).height(), 780);
    }
}
