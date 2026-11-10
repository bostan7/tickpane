//! Small Win32 helpers shared by the window modules.

use std::ptr::null;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, SetForegroundWindow};

/// Window handle in the integer form used for atomics and for Tauri glue.
pub type RawHwnd = isize;

pub fn hwnd(raw: RawHwnd) -> HWND {
    raw as HWND
}

/// NUL-terminated UTF-16 copy of `text`, for the wide Win32 APIs.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The day weeks start on in the user's Windows regional settings, 0 (Sunday)
/// to 6 (Saturday). Monday if Windows does not say.
pub fn first_weekday() -> u8 {
    // Windows answers with one digit as text: "0" for Monday through "6" for Sunday.
    let mut answer = [0u16; 4];
    // A null name means the current user's locale.
    let length = unsafe { GetLocaleInfoEx(null(), LOCALE_IFIRSTDAYOFWEEK, answer.as_mut_ptr(), answer.len() as i32) };
    weekday_from_windows(if length > 0 { answer[0] } else { 0 })
}

/// Turns Windows' digit (Monday first) into a weekday number with Sunday as 0.
fn weekday_from_windows(digit: u16) -> u8 {
    match digit.checked_sub(b'0' as u16) {
        Some(monday_based @ 0..=6) => ((monday_based + 1) % 7) as u8,
        _ => 1,
    }
}

/// A rectangle in physical screen pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

impl From<RECT> for Rect {
    fn from(rect: RECT) -> Self {
        Rect { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom }
    }
}

/// Puts a window in the foreground, with the keyboard, and says whether
/// Windows went along.
///
/// Windows only lets the program the user last used do this. When the plain
/// request is refused, an input that does nothing is produced first (a mouse
/// movement of no distance), which makes this that program, and the request
/// is made once more. The quick-add popup does the same in `take_keyboard`,
/// where the measurements that led to it are written down.
pub fn take_foreground(raw: RawHwnd) -> bool {
    let window = hwnd(raw);
    unsafe {
        SetForegroundWindow(window);
        if GetForegroundWindow() == window {
            return true;
        }
        let nothing = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: 0, time: 0, dwExtraInfo: 0 } },
        };
        SendInput(1, &nothing, std::mem::size_of::<INPUT>() as i32);
        SetForegroundWindow(window);
        GetForegroundWindow() == window
    }
}

/// Outer bounds of a window, or `None` if the handle is no longer valid.
pub fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return None;
    }
    Some(rect.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_first_day_of_the_week_the_way_windows_writes_it() {
        assert_eq!(weekday_from_windows(b'0' as u16), 1); // Monday
        assert_eq!(weekday_from_windows(b'5' as u16), 6); // Saturday
        assert_eq!(weekday_from_windows(b'6' as u16), 0); // Sunday
        // No answer, or something unexpected: Monday.
        assert_eq!(weekday_from_windows(0), 1);
        assert_eq!(weekday_from_windows(b'9' as u16), 1);
        assert!(first_weekday() <= 6);
    }
}
