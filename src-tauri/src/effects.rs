//! Window chrome: the blurred backdrop, rounded corners, and a few DWM manners.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use serde::Serialize;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::UI::Controls::MARGINS;

use crate::registry;
use crate::win::{self, RawHwnd};

// DWMWINDOWATTRIBUTE values and their arguments (dwmapi.h).
const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
const DWMWA_EXCLUDED_FROM_PEEK: u32 = 12;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
const DWMWCP_ROUND: u32 = 2;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
const DWMSBT_TRANSIENTWINDOW: u32 = 3;

// The undocumented user32 accent policy: the blur API from before Windows 11,
// still honoured, and the only one that keeps blurring an unfocused window.
const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    /// 0xAABBGGRR
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttributeData {
    attribute: u32,
    data: *mut c_void,
    size: usize,
}

type SetWindowCompositionAttribute = unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    /// Accent-policy acrylic.
    Acrylic,
    /// Accent-policy plain blur.
    Blur,
    /// DWM system backdrop. Windows turns it solid while the window is inactive.
    System,
    /// No blur; the page paints its own dark background.
    None,
}

impl Backdrop {
    /// `TICKPANE_BACKDROP` overrides the default, for troubleshooting.
    pub fn from_env() -> Backdrop {
        match std::env::var("TICKPANE_BACKDROP").as_deref() {
            Ok("blur") => Backdrop::Blur,
            Ok("system") => Backdrop::System,
            Ok("none") => Backdrop::None,
            _ => Backdrop::Acrylic,
        }
    }
}

/// Colour laid over the blur. Alpha decides how much of the desktop shows through.
#[derive(Clone, Copy, Debug)]
pub struct Tint {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

pub const DEFAULT_TINT: Tint = Tint { red: 20, green: 20, blue: 24, alpha: 0x99 };

/// A colour without transparency, such as a skin's glass colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// The colour of the glass the widget has always had.
pub const DEFAULT_RGB: Rgb = Rgb { red: DEFAULT_TINT.red, green: DEFAULT_TINT.green, blue: DEFAULT_TINT.blue };

/// How dense the glass of the windows that lie over application windows is
/// (the quick-add popup, the settings window): denser than the widget's,
/// since what is behind them may be white.
const POPUP_ALPHA: u8 = 0xD9;

/// The skin's glass colour, for the windows that are created after the skin
/// was chosen. Packed as 0x00RRGGBB.
static POPUP_COLOUR: AtomicU32 = AtomicU32::new(pack(DEFAULT_RGB));

const fn pack(rgb: Rgb) -> u32 {
    (rgb.red as u32) << 16 | (rgb.green as u32) << 8 | rgb.blue as u32
}

/// The widget's tint at an opacity given in percent: 100 is the solid colour,
/// and 60 is the tint the widget has always had. The Default skin's glass;
/// the app itself goes through `tint_with` with the skin's colour.
#[cfg_attr(not(test), allow(dead_code))]
pub fn tint_at(opacity: u8) -> Tint {
    tint_with(DEFAULT_RGB, opacity)
}

/// A tint of the given colour at an opacity given in percent, as `tint_at`.
pub fn tint_with(rgb: Rgb, opacity: u8) -> Tint {
    let alpha = (u32::from(opacity.min(100)) * 255 + 50) / 100;
    Tint { red: rgb.red, green: rgb.green, blue: rgb.blue, alpha: alpha as u8 }
}

/// Sets the glass colour of the popup windows to the skin's.
pub fn set_popup_colour(rgb: Rgb) {
    POPUP_COLOUR.store(pack(rgb), Relaxed);
}

/// The tint of the quick-add popup and the settings window: the skin's glass
/// colour, densely.
pub fn popup_tint() -> Tint {
    let packed = POPUP_COLOUR.load(Relaxed);
    Tint { red: (packed >> 16) as u8, green: (packed >> 8) as u8, blue: packed as u8, alpha: POPUP_ALPHA }
}

/// Changes the tint of a backdrop that is already in place. The backdrops
/// that take no tint are left as they are.
pub fn set_tint(raw: RawHwnd, backdrop: Backdrop, tint: Tint) {
    let hwnd = win::hwnd(raw);
    match backdrop {
        Backdrop::Acrylic => {
            set_accent(hwnd, ACCENT_ENABLE_ACRYLICBLURBEHIND, tint);
        }
        Backdrop::Blur => {
            set_accent(hwnd, ACCENT_ENABLE_BLURBEHIND, tint);
        }
        Backdrop::System | Backdrop::None => {}
    }
}

/// Why the glass is a solid colour for now although blur was asked for, when
/// Windows is the reason: it draws no transparency while its own setting for
/// it is off, and none while energy saver is on. `None` when neither holds.
pub fn transparency_note() -> Option<&'static str> {
    const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    if registry::read_number(PERSONALIZE, "EnableTransparency") == Ok(Some(0)) {
        return Some(
            "Transparency effects are switched off in Windows (Settings > Personalisation > Colours), \
             so the glass is a solid colour for now.",
        );
    }
    let mut power: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // The flag is 1 while energy saver (battery saver) is on.
    if unsafe { GetSystemPowerStatus(&mut power) } != 0 && power.SystemStatusFlag == 1 {
        return Some("Windows draws the glass as a solid colour while energy saver is on.");
    }
    None
}

/// Applies the window chrome and returns the backdrop that actually took effect.
pub fn apply(raw: RawHwnd, wanted: Backdrop, tint: Tint) -> Backdrop {
    let hwnd = win::hwnd(raw);

    // Rounded corners without the system border; the page draws its own hairline.
    set_attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND);
    set_attribute(hwnd, DWMWA_BORDER_COLOR, &DWMWA_COLOR_NONE);
    // Stay visible while Windows "peeks" at the desktop, and skip show/hide animations.
    set_attribute(hwnd, DWMWA_EXCLUDED_FROM_PEEK, &1i32);
    set_attribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &1i32);

    match wanted {
        Backdrop::Acrylic if set_accent(hwnd, ACCENT_ENABLE_ACRYLICBLURBEHIND, tint) => Backdrop::Acrylic,
        Backdrop::Blur if set_accent(hwnd, ACCENT_ENABLE_BLURBEHIND, tint) => Backdrop::Blur,
        Backdrop::System if set_system_backdrop(hwnd) => Backdrop::System,
        _ => Backdrop::None,
    }
}

fn set_accent(hwnd: HWND, state: u32, tint: Tint) -> bool {
    let Some(set_composition) = composition_api() else {
        return false;
    };

    // Acrylic ignores a fully transparent tint, so never pass alpha 0.
    let alpha = u32::from(tint.alpha.max(1));
    let mut policy = AccentPolicy {
        accent_state: state,
        // Flag 2 makes plain blur use the gradient colour; acrylic always uses it.
        accent_flags: if state == ACCENT_ENABLE_ACRYLICBLURBEHIND { 0 } else { 2 },
        gradient_color: alpha << 24
            | u32::from(tint.blue) << 16
            | u32::from(tint.green) << 8
            | u32::from(tint.red),
        animation_id: 0,
    };
    let mut data = WindowCompositionAttributeData {
        attribute: WCA_ACCENT_POLICY,
        data: (&mut policy as *mut AccentPolicy).cast(),
        size: std::mem::size_of::<AccentPolicy>(),
    };
    unsafe { set_composition(hwnd, &mut data) != 0 }
}

/// Looks the function up at run time: it is exported by user32.dll but absent from its import library.
fn composition_api() -> Option<SetWindowCompositionAttribute> {
    unsafe {
        let user32 = GetModuleHandleW(win::wide("user32.dll").as_ptr());
        if user32.is_null() {
            return None;
        }
        let address = GetProcAddress(user32, b"SetWindowCompositionAttribute\0".as_ptr())?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, SetWindowCompositionAttribute>(address))
    }
}

fn set_system_backdrop(hwnd: HWND) -> bool {
    set_attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &1i32);
    // The backdrop only shows where the frame is extended; -1 extends it everywhere.
    let whole_window = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
    unsafe {
        DwmExtendFrameIntoClientArea(hwnd, &whole_window);
    }
    set_attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_TRANSIENTWINDOW)
}

fn set_attribute<T>(hwnd: HWND, attribute: u32, value: &T) -> bool {
    let size = std::mem::size_of::<T>() as u32;
    unsafe { DwmSetWindowAttribute(hwnd, attribute, (value as *const T).cast::<c_void>(), size) >= 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_opacity_is_the_glass_the_widget_has_always_had() {
        let tint = tint_at(60);
        assert_eq!(tint.alpha, DEFAULT_TINT.alpha);
        assert_eq!((tint.red, tint.green, tint.blue), (DEFAULT_TINT.red, DEFAULT_TINT.green, DEFAULT_TINT.blue));
    }

    #[test]
    fn opacity_runs_from_see_through_to_solid() {
        assert_eq!(tint_at(100).alpha, 255);
        assert_eq!(tint_at(20).alpha, 51);
        assert_eq!(tint_at(0).alpha, 0);
        // More than everything is still everything.
        assert_eq!(tint_at(250).alpha, 255);
        assert!((20..=100).map(|percent| tint_at(percent).alpha).is_sorted());
    }

    #[test]
    fn a_skin_colours_the_glass_at_the_same_density() {
        let tint = tint_with(Rgb { red: 243, green: 241, blue: 236 }, 75);
        assert_eq!((tint.red, tint.green, tint.blue, tint.alpha), (243, 241, 236, 191));
        let default = tint_with(DEFAULT_RGB, 60);
        assert_eq!((default.red, default.green, default.blue, default.alpha), (20, 20, 24, 0x99));
    }

    #[test]
    fn the_popups_take_the_skin_colour_and_keep_their_density() {
        // The default is the colour the popups always had.
        let before = popup_tint();
        assert_eq!((before.red, before.green, before.blue, before.alpha), (20, 20, 24, 0xD9));
        set_popup_colour(Rgb { red: 1, green: 2, blue: 3 });
        let after = popup_tint();
        assert_eq!((after.red, after.green, after.blue, after.alpha), (1, 2, 3, 0xD9));
        set_popup_colour(DEFAULT_RGB);
    }

    #[test]
    fn asking_windows_about_transparency_does_not_fail() {
        // What it answers depends on the PC: its setting, and whether energy saver is on.
        let _ = transparency_note();
    }
}
