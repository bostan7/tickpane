//! Where the widget sits: monitor lookup, and saving and restoring its placement.
//!
//! A placement is stored relative to the nearest corner of its monitor, in
//! DPI-independent units. A widget parked in the top-right corner therefore stays
//! there when the resolution or scaling changes, and goes back to its monitor
//! when that monitor is plugged in again.
//!
//! A placement is also kept for each arrangement of monitors the widget has
//! been moved on (`Placement`, found by `layout_key`), so that docking a laptop
//! and undocking it again puts the widget back where it was on each.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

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
/// How many arrangements of monitors a placement is kept for.
pub const MAX_PLACEMENTS: usize = 8;

const MONITORINFOF_PRIMARY: u32 = 1;

/// Set while `move_to` moves a window, for `desktop_pin` to tell a change of
/// scale that comes from moving the widget here from one that comes from Windows.
static MOVING: AtomicBool = AtomicBool::new(false);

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
    /// Where the monitor was on the desktop when this was saved, in physical
    /// pixels, written as in a layout key: "2560x1440@0,0". Windows numbers a
    /// monitor anew when it is plugged in again (`\\.\DISPLAY5` where it was
    /// `\\.\DISPLAY2`), so with the same monitors this finds it where the name
    /// would not. Placements from before it existed have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
}

/// Where the widget was for one arrangement of monitors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Placement {
    /// The arrangement, as `layout_key` writes it.
    pub layout: String,
    pub geometry: SavedGeometry,
}

/// Names an arrangement of monitors: each one's size and place on the desktop
/// in physical pixels and its scale in percent, the primary one marked, in
/// order of place (left to right, then top to bottom), so that the same
/// monitors give the same key whatever order Windows lists them in. Device
/// names are left out: Windows changes them when a monitor is plugged in
/// again. Example: "2560x1440@0,0 150% primary | 3840x1620@2560,-200 100%".
pub fn layout_key(monitors: &[Monitor]) -> String {
    let mut sorted: Vec<&Monitor> = monitors.iter().collect();
    sorted.sort_by_key(|monitor| {
        let bounds = monitor.bounds;
        (bounds.left, bounds.top, bounds.right, bounds.bottom, percent(monitor.scale), !monitor.primary)
    });
    sorted
        .iter()
        .map(|monitor| {
            let primary = if monitor.primary { " primary" } else { "" };
            format!("{} {}%{primary}", screen_of(&monitor.bounds), percent(monitor.scale))
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// A scale in whole percent: 1.5 is 150.
pub fn percent(scale: f64) -> i64 {
    (scale * 100.0).round() as i64
}

/// A monitor's size and place, as a layout key and `SavedGeometry::screen` write them.
fn screen_of(bounds: &Rect) -> String {
    format!("{}x{}@{},{}", bounds.width(), bounds.height(), bounds.left, bounds.top)
}

/// The placement kept for an arrangement of monitors, if there is one.
pub fn placement_for<'a>(placements: &'a [Placement], layout: &str) -> Option<&'a SavedGeometry> {
    placements.iter().find(|placement| placement.layout == layout).map(|placement| &placement.geometry)
}

/// Keeps `geometry` as the placement for `layout`, in place of the one kept
/// for it before, first in the list; the arrangements used longest ago go
/// beyond `MAX_PLACEMENTS`.
pub fn remember(placements: &mut Vec<Placement>, layout: &str, geometry: SavedGeometry) {
    placements.retain(|placement| placement.layout != layout);
    placements.insert(0, Placement { layout: layout.to_string(), geometry });
    placements.truncate(MAX_PLACEMENTS);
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
    Some(describe_place(rect, &monitor))
}

/// A window's rectangle in physical pixels as a placement on `monitor`: the
/// gaps to the nearer edges and the size, in logical pixels.
fn describe_place(rect: Rect, monitor: &Monitor) -> SavedGeometry {
    let bounds = monitor.bounds;

    // Anchor to whichever side the widget's centre is closer to.
    let anchor_right = rect.left + rect.width() / 2 > bounds.left + bounds.width() / 2;
    let anchor_bottom = rect.top + rect.height() / 2 > bounds.top + bounds.height() / 2;
    let dx = if anchor_right { bounds.right - rect.right } else { rect.left - bounds.left };
    let dy = if anchor_bottom { bounds.bottom - rect.bottom } else { rect.top - bounds.top };

    SavedGeometry {
        monitor: monitor.name.clone(),
        anchor_right,
        anchor_bottom,
        dx: f64::from(dx) / monitor.scale,
        dy: f64::from(dy) / monitor.scale,
        width: f64::from(rect.width()) / monitor.scale,
        height: f64::from(rect.height()) / monitor.scale,
        screen: Some(screen_of(&bounds)),
    }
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
    if let Some(target) = target(&monitors(), saved, folded) {
        move_to(raw, target);
    }
}

/// Where `place` puts the window among `all` the monitors, in physical
/// pixels; `None` with no monitor at all.
fn target(all: &[Monitor], saved: Option<&SavedGeometry>, folded: Option<f64>) -> Option<Rect> {
    let primary = all.iter().find(|monitor| monitor.primary).or(all.first())?;
    let fallback = default_geometry(primary);
    let wanted = saved.unwrap_or(&fallback);
    Some(resolve(wanted, monitor_for(all, wanted).unwrap_or(primary), folded))
}

/// The monitor a placement was saved on, if it is still there: the one at the
/// same place on the desktop with the same size, else the one with the same
/// device name. A monitor that is gone gives `None`, and the placement goes to
/// the primary monitor, keeping its corner and gaps.
fn monitor_for<'a>(all: &'a [Monitor], wanted: &SavedGeometry) -> Option<&'a Monitor> {
    let at_screen = wanted.screen.as_deref().and_then(|screen| all.iter().find(|monitor| screen_of(&monitor.bounds) == screen));
    at_screen.or_else(|| all.iter().find(|monitor| monitor.name == wanted.monitor))
}

/// Moves and sizes a window, in physical pixels, without activating it or
/// changing its place in the z-order.
pub fn move_to(raw: RawHwnd, target: Rect) {
    let hwnd = win::hwnd(raw);
    let nested = MOVING.swap(true, Relaxed);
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
    MOVING.store(nested, Relaxed);
}

/// True while `move_to` is moving a window. Windows tells a window that its
/// scale changed inside the move that takes it to a monitor with another one;
/// the size `move_to` gives it then is already the one for that scale.
pub fn moving() -> bool {
    MOVING.load(Relaxed)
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
        screen: None,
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
        SavedGeometry {
            monitor: "TEST".into(),
            anchor_right,
            anchor_bottom,
            dx: 24.0,
            dy: 60.0,
            width,
            height: 520.0,
            screen: None,
        }
    }

    /// A monitor at `left`, `top` of `width` by `height` physical pixels, with
    /// a taskbar 48 logical pixels high at the bottom.
    fn screen(name: &str, (left, top): (i32, i32), (width, height): (i32, i32), scale: f64, primary: bool) -> Monitor {
        let bounds = Rect { left, top, right: left + width, bottom: top + height };
        let taskbar = (48.0 * scale).round() as i32;
        Monitor { name: name.into(), bounds, work: Rect { bottom: bounds.bottom - taskbar, ..bounds }, scale, primary }
    }

    /// The user's PC with its second monitor: 2560x1440 at 150%, and above it
    /// one of 3840x1620 at 100%, reaching further left.
    fn desk() -> Vec<Monitor> {
        vec![
            screen(r"\\.\DISPLAY1", (0, 0), (2560, 1440), 1.5, true),
            screen(r"\\.\DISPLAY5", (-640, -1620), (3840, 1620), 1.0, false),
        ]
    }

    fn inside(rect: Rect, area: Rect) -> bool {
        rect.left >= area.left && rect.top >= area.top && rect.right <= area.right && rect.bottom <= area.bottom
    }

    #[test]
    fn a_layout_key_names_sizes_places_scales_and_the_primary_monitor_but_no_device() {
        let key = layout_key(&desk());
        assert_eq!(key, "3840x1620@-640,-1620 100% | 2560x1440@0,0 150% primary");
        assert!(!key.contains("DISPLAY"), "{key}");
        // The same monitors listed the other way round, or renamed by Windows, are the same layout.
        let mut listed = desk();
        listed.reverse();
        listed[0].name = r"\\.\DISPLAY9".into();
        assert_eq!(layout_key(&listed), key);
        // Only the primary monitor.
        assert_eq!(layout_key(&desk()[..1]), "2560x1440@0,0 150% primary");
        assert_eq!(layout_key(&[]), "");
    }

    #[test]
    fn another_scale_primary_place_or_size_is_another_layout() {
        let key = layout_key(&desk());
        let mut scaled = desk();
        scaled[0].scale = 2.0;
        assert_eq!(layout_key(&scaled), "3840x1620@-640,-1620 100% | 2560x1440@0,0 200% primary");
        let mut swapped = desk();
        swapped[0].primary = false;
        swapped[1].primary = true;
        let mut moved = desk();
        moved[1].bounds = Rect { left: 2560, top: 0, right: 6400, bottom: 1620 };
        let mut resized = desk();
        resized[1].bounds.right = 2560;
        for other in [scaled, swapped, moved, resized] {
            assert_ne!(layout_key(&other), key);
        }
        // Monitors side by side are in order from the left; one above another, from the top.
        let row = [screen("B", (1920, 0), (1920, 1080), 1.0, false), screen("A", (0, 0), (1920, 1080), 1.0, true)];
        assert!(layout_key(&row).starts_with("1920x1080@0,0 100% primary | "));
        let column = [screen("B", (0, 1080), (1920, 1080), 1.0, false), screen("A", (0, 0), (1920, 1080), 1.0, true)];
        assert!(layout_key(&column).starts_with("1920x1080@0,0 100% primary | "));
        assert_eq!(percent(1.25), 125);
        assert_eq!(percent(1.75), 175);
    }

    #[test]
    fn the_placement_for_a_layout_is_found_and_kept_most_recent_first() {
        let mut placements = Vec::new();
        let (docked, laptop) = ("docked", "laptop");
        assert_eq!(placement_for(&placements, docked), None);

        remember(&mut placements, docked, saved(true, false, 360.0));
        remember(&mut placements, laptop, saved(false, true, 300.0));
        assert_eq!(placement_for(&placements, docked), Some(&saved(true, false, 360.0)));
        assert_eq!(placement_for(&placements, laptop), Some(&saved(false, true, 300.0)));
        assert_eq!(placements[0].layout, laptop);

        // Moved again on the first layout: it is replaced, not added, and comes first.
        remember(&mut placements, docked, saved(true, true, 400.0));
        assert_eq!(placements.len(), 2);
        assert_eq!(placements[0].layout, docked);
        assert_eq!(placement_for(&placements, docked).map(|geometry| geometry.width), Some(400.0));
        assert_eq!(placement_for(&placements, "projector"), None);

        // At most eight; the layout used longest ago goes.
        for index in 0..10 {
            remember(&mut placements, &format!("layout {index}"), saved(true, false, 360.0));
        }
        assert_eq!(placements.len(), MAX_PLACEMENTS);
        assert_eq!(placements[0].layout, "layout 9");
        assert_eq!(placements[MAX_PLACEMENTS - 1].layout, "layout 2");
        assert_eq!(placement_for(&placements, docked), None);
    }

    #[test]
    fn a_widget_whose_monitor_is_gone_goes_to_the_primary_keeping_its_corner_and_is_visible() {
        // Saved on the monitor above, near its top-right corner.
        let on_the_other = describe_place(Rect { left: 2700, top: -1500, right: 3060, bottom: -980 }, &desk()[1]);
        assert!(on_the_other.anchor_right && !on_the_other.anchor_bottom);
        assert_eq!((on_the_other.dx, on_the_other.dy), (140.0, 120.0));
        let rect = target(&desk()[..1], Some(&on_the_other), None).unwrap();
        let primary = &desk()[0];
        assert!(inside(rect, primary.work), "{rect:?}");
        // The same corner and gaps, at the primary monitor's scale, and the same size to the eye.
        assert_eq!((rect.right, rect.top), (primary.bounds.right - 210, 180));
        assert_eq!((rect.width(), rect.height()), (540, 780));

        // Gaps too large for the primary monitor: pushed back inside its work area.
        let far = SavedGeometry { dx: 3000.0, dy: 1400.0, ..on_the_other.clone() };
        let rect = target(&desk()[..1], Some(&far), None).unwrap();
        assert!(inside(rect, primary.work), "{rect:?}");
        assert_eq!((rect.left, rect.bottom), (primary.work.left, primary.work.bottom));

        // A monitor that is gone and was never known by place: the name alone does not match.
        let gone = SavedGeometry { monitor: r"\\.\DISPLAY3".into(), ..saved(false, true, 360.0) };
        let rect = target(&desk(), Some(&gone), None).unwrap();
        assert!(inside(rect, primary.work), "{rect:?}");
        assert_eq!((rect.left, rect.bottom), (36, primary.bounds.bottom - 90));

        // With nothing saved, the default place on the primary monitor.
        assert_eq!(target(&desk(), None, None), Some(resolve(&default_geometry(primary), primary, None)));
        assert_eq!(target(&[], Some(&gone), None), None);
    }

    #[test]
    fn a_monitor_renamed_by_windows_is_found_by_its_place() {
        let mut placed = describe_place(Rect { left: 0, top: -800, right: 400, bottom: -200 }, &desk()[1]);
        placed.monitor = r"\\.\DISPLAY2".into();
        assert_eq!(placed.screen.as_deref(), Some("3840x1620@-640,-1620"));
        let rect = target(&desk(), Some(&placed), None).unwrap();
        assert_eq!(rect, Rect { left: 0, top: -800, right: 400, bottom: -200 });
        // Without a place (saved by an older version) the name still finds it.
        let old = SavedGeometry { monitor: r"\\.\DISPLAY5".into(), screen: None, ..placed.clone() };
        assert_eq!(target(&desk(), Some(&old), None), Some(rect));
        // A monitor that changed resolution keeps its name, and is found by that.
        let mut changed = desk();
        changed[1].bounds.right = 1280;
        changed[1].work.right = 1280;
        let rect = target(&changed, Some(&SavedGeometry { monitor: r"\\.\DISPLAY5".into(), ..placed }), None).unwrap();
        assert!(inside(rect, changed[1].work), "{rect:?}");
    }

    #[test]
    fn a_widget_larger_than_a_small_monitor_is_kept_inside_it() {
        // A 1280x720 monitor at 200%, left of and above the primary one.
        let small = screen("SMALL", (-1280, -720), (1280, 720), 2.0, false);
        let big = SavedGeometry { monitor: "SMALL".into(), dx: 500.0, dy: 500.0, height: 2000.0, ..saved(true, true, 800.0) };
        let rect = resolve(&big, &small, None);
        assert!(inside(rect, small.work), "{rect:?}");
        assert_eq!((rect.width(), rect.height()), (small.work.width(), small.work.height()));
        // Folded, it is as tall as its title at that scale, still inside.
        let folded = resolve(&big, &small, Some(COMPACT_HEIGHT));
        assert!(inside(folded, small.work), "{folded:?}");
        assert_eq!(folded.height(), 92);
        // The smallest size, at that scale, is kept where it fits.
        let tiny = resolve(&SavedGeometry { width: 10.0, height: 10.0, ..big }, &small, None);
        assert_eq!((tiny.width(), tiny.height()), (560, 440));
    }

    #[test]
    fn a_placement_keeps_its_logical_size_and_gaps_across_scales() {
        let at_150 = screen("TEST", (0, 0), (2560, 1440), 1.5, true);
        let at_200 = Monitor { scale: 2.0, ..at_150.clone() };
        let at_100 = Monitor { scale: 1.0, ..at_150.clone() };
        // 360x520 logical pixels, 24 from the right and the top, at 150%.
        let window = Rect { left: 2560 - 36 - 540, top: 36, right: 2560 - 36, bottom: 36 + 780 };
        let placement = describe_place(window, &at_150);
        assert_eq!((placement.width, placement.height, placement.dx, placement.dy), (360.0, 520.0, 24.0, 24.0));
        assert!(placement.anchor_right && !placement.anchor_bottom);
        assert_eq!(resolve(&placement, &at_150, None), window);

        // At 200% it is the same size to the eye: twice the pixels of 100%.
        let doubled = resolve(&placement, &at_200, None);
        assert_eq!((doubled.width(), doubled.height(), doubled.right, doubled.top), (720, 1040, 2560 - 48, 48));
        let single = resolve(&placement, &at_100, None);
        assert_eq!((single.width(), single.height(), single.right, single.top), (360, 520, 2560 - 24, 24));

        // Saved again at 200% and taken back to 150%, it is where it started.
        let again = describe_place(doubled, &at_200);
        assert_eq!((again.width, again.height, again.dx, again.dy), (360.0, 520.0, 24.0, 24.0));
        assert_eq!(resolve(&again, &at_150, None), window);
        // An odd number of pixels at 150% comes back to the same pixel.
        let odd = Rect { left: 101, top: 77, right: 101 + 541, bottom: 77 + 781 };
        let saved = describe_place(odd, &at_150);
        let there_and_back = resolve(&describe_place(resolve(&saved, &at_200, None), &at_200), &at_150, None);
        assert!((there_and_back.left - odd.left).abs() <= 1 && (there_and_back.right - odd.right).abs() <= 1, "{there_and_back:?}");
        assert!((there_and_back.top - odd.top).abs() <= 1 && (there_and_back.bottom - odd.bottom).abs() <= 1, "{there_and_back:?}");
    }

    #[test]
    fn a_placement_from_before_screens_were_kept_still_reads_and_writes_none() {
        let old: SavedGeometry = serde_json::from_str(
            r#"{"monitor":"\\\\.\\DISPLAY1","anchorRight":true,"anchorBottom":false,"dx":24.0,"dy":24.0,"width":360.0,"height":520.0}"#,
        )
        .unwrap();
        assert_eq!(old.screen, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("screen"));
        let placed = describe_place(Rect { left: 0, top: 0, right: 540, bottom: 780 }, &desk()[0]);
        let text = serde_json::to_string(&Placement { layout: layout_key(&desk()), geometry: placed.clone() }).unwrap();
        assert!(text.contains(r#""screen":"2560x1440@0,0""#), "{text}");
        assert!(text.starts_with(r#"{"layout":"3840x1620@-640,-1620 100% | 2560x1440@0,0 150% primary","geometry":{"#), "{text}");
        let back: Placement = serde_json::from_str(&text).unwrap();
        assert_eq!(back.geometry, placed);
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
