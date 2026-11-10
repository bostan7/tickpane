//! The global hotkey that opens quick add from anywhere in Windows.
//!
//! The combination is registered with `RegisterHotKey` on a message-only
//! window that belongs to the UI thread. `WM_HOTKEY` therefore arrives on the
//! thread that owns the popup, in the one message during which Windows lets
//! that thread come to the foreground.
//!
//! Another program may already hold the combination. `status()` says so, and
//! the combination is tried again every few seconds, so the hotkey starts
//! working once the other program lets go of it.
//!
//! Everything here runs on the UI thread.

use std::fmt;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::Serialize;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::Globalization::{GetLocaleInfoW, LOCALE_SENGLISHLANGUAGENAME};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayoutList, MapVirtualKeyExW, RegisterHotKey, ToUnicodeEx, UnregisterHotKey, HKL, MAPVK_VK_TO_VSC,
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_F1, VK_HOME,
    VK_INSERT, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, KillTimer, RegisterClassW, SetTimer, HWND_MESSAGE, WM_HOTKEY, WM_TIMER,
    WNDCLASSW,
};

use crate::win;

/// The combination a new installation starts with.
pub const DEFAULT: &str = "Ctrl+Alt+T";

/// Hotkey ids are per window; any numbers below 0xC000 will do.
const HOTKEY_ID: i32 = 1;
/// For finding out whether a new combination is free before the one in use is given up.
const TRIAL_ID: i32 = 2;
const RETRY_TIMER: usize = 1;
/// How often a combination that another program holds is tried again.
const RETRY_MS: u32 = 10_000;

/// The modifier keys, in the order they are written.
const MODIFIERS: [(&str, u32); 4] = [("Ctrl", MOD_CONTROL), ("Alt", MOD_ALT), ("Shift", MOD_SHIFT), ("Win", MOD_WIN)];
/// The keys that go by a name. Letters, digits and F1 to F24 are worked out.
const NAMED_KEYS: [(&str, u16); 13] = [
    ("Space", VK_SPACE),
    ("Enter", VK_RETURN),
    ("Tab", VK_TAB),
    ("Insert", VK_INSERT),
    ("Delete", VK_DELETE),
    ("Home", VK_HOME),
    ("End", VK_END),
    ("PageUp", VK_PRIOR),
    ("PageDown", VK_NEXT),
    ("Up", VK_UP),
    ("Down", VK_DOWN),
    ("Left", VK_LEFT),
    ("Right", VK_RIGHT),
];
/// F1 to F24 have consecutive key codes.
const FUNCTION_KEYS: u32 = 24;

/// One key together with the modifier keys held while it is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combination {
    /// `MOD_CONTROL`, `MOD_ALT`, `MOD_SHIFT` and `MOD_WIN`, as `RegisterHotKey` takes them.
    modifiers: u32,
    /// The virtual-key code.
    key: u32,
}

/// Writes the combination the tidy way: "Ctrl+Alt+T".
impl fmt::Display for Combination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, modifier) in MODIFIERS {
            if self.modifiers & modifier != 0 {
                write!(f, "{name}+")?;
            }
        }
        if let Some((name, _)) = NAMED_KEYS.iter().find(|(_, key)| u32::from(*key) == self.key) {
            return f.write_str(name);
        }
        let first_function_key = u32::from(VK_F1);
        if (first_function_key..first_function_key + FUNCTION_KEYS).contains(&self.key) {
            return write!(f, "F{}", self.key - first_function_key + 1);
        }
        // What is left is a letter or a digit, whose key code is its character.
        write!(f, "{}", char::from_u32(self.key).unwrap_or('?'))
    }
}

/// Why a text is not a combination that can be used. Worded to follow "… cannot be used: ".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    NoKey,
    SeveralKeys,
    UnknownKey(String),
    NoModifier,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::NoKey => write!(f, "it names no key to press with the modifiers"),
            ParseError::SeveralKeys => write!(f, "it names more than one key"),
            ParseError::UnknownKey(key) => write!(f, "“{key}” is not a key that can be used"),
            ParseError::NoModifier => write!(f, "it needs Ctrl, Alt or Win, or it would go off while typing"),
        }
    }
}

/// Reads a combination written like "Ctrl+Alt+T"; capitals and spaces do not
/// matter. `Ok(None)` for an empty text, which means no hotkey is wanted.
pub fn parse(text: &str) -> Result<Option<Combination>, ParseError> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let mut modifiers = 0;
    let mut key = None;
    for part in text.split('+').map(str::trim).filter(|part| !part.is_empty()) {
        if let Some(modifier) = modifier_named(part) {
            modifiers |= modifier;
        } else if key.is_some() {
            return Err(ParseError::SeveralKeys);
        } else {
            key = Some(key_named(part).ok_or_else(|| ParseError::UnknownKey(part.to_string()))?);
        }
    }
    let key = key.ok_or(ParseError::NoKey)?;
    // Shift alone does not count: Shift+T is how a capital T is typed.
    if modifiers & (MOD_CONTROL | MOD_ALT | MOD_WIN) == 0 {
        return Err(ParseError::NoModifier);
    }
    Ok(Some(Combination { modifiers, key }))
}

fn modifier_named(name: &str) -> Option<u32> {
    match name.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some(MOD_CONTROL),
        "alt" => Some(MOD_ALT),
        "shift" => Some(MOD_SHIFT),
        "win" | "windows" | "super" | "meta" => Some(MOD_WIN),
        _ => None,
    }
}

fn key_named(name: &str) -> Option<u32> {
    let mut letters = name.chars();
    if let (Some(only), None) = (letters.next(), letters.next()) {
        // The key codes of letters and digits are their characters, in capitals.
        return only.is_ascii_alphanumeric().then(|| only.to_ascii_uppercase() as u32);
    }
    if let Some(number) = name.strip_prefix(['F', 'f']).and_then(|digits| digits.parse::<u32>().ok()) {
        return (1..=FUNCTION_KEYS).contains(&number).then(|| u32::from(VK_F1) + number - 1);
    }
    NAMED_KEYS.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, key)| u32::from(*key))
}

/// A warning to go with a combination that can be registered but may get in
/// the user's way: one that types a character on one of their keyboards, or
/// one that programs use as a shortcut of their own. `None` when there is
/// nothing to warn about, which includes a text that is no combination at all.
///
/// It only reads the text and the keyboards, so it serves any hotkey, not
/// just the one registered here.
pub fn caution(setting: &str) -> Option<String> {
    let combination = parse(setting).ok().flatten()?;
    typed_character_caution(combination).or_else(|| shortcut_caution(combination))
}

/// Windows treats the AltGr key as Ctrl+Alt. On a keyboard layout where AltGr
/// with the key types a character, the hotkey takes that character away.
fn typed_character_caution(combination: Combination) -> Option<String> {
    if !is_altgr(combination.modifiers) {
        return None;
    }
    let shift = combination.modifiers & MOD_SHIFT != 0;
    let (layout, character) = keyboard_layouts()
        .into_iter()
        .find_map(|layout| typed_with_altgr(layout, combination.key, shift).map(|character| (layout, character)))?;
    // "T", or "Shift+T".
    let keys = Combination { modifiers: combination.modifiers & MOD_SHIFT, key: combination.key };
    let keyboard = match language_of(layout) {
        Some(language) => format!("On your {language} keyboard"),
        None => "On one of your keyboards".to_string(),
    };
    Some(format!(
        "{keyboard}, AltGr+{keys} types “{character}”. While this is the hotkey, pressing that opens quick add instead."
    ))
}

/// Ctrl and Alt together, with or without Shift, is what the AltGr key sends.
fn is_altgr(modifiers: u32) -> bool {
    (modifiers & (MOD_CONTROL | MOD_ALT | MOD_WIN)) == (MOD_CONTROL | MOD_ALT)
}

/// With only Ctrl or only Alt, a key is a shortcut in most programs: copy,
/// save, close a window.
fn shortcut_caution(combination: Combination) -> Option<String> {
    let alone = combination.modifiers == MOD_CONTROL || combination.modifiers == MOD_ALT;
    alone.then(|| {
        format!(
            "Many programs use {combination} themselves. While it is the hotkey it opens quick add everywhere, \
             and they no longer get it."
        )
    })
}

/// The keyboard layouts installed for the user.
fn keyboard_layouts() -> Vec<HKL> {
    unsafe {
        let count = GetKeyboardLayoutList(0, null_mut());
        let mut layouts: Vec<HKL> = vec![null_mut(); count.max(0) as usize];
        let filled = GetKeyboardLayoutList(layouts.len() as i32, layouts.as_mut_ptr());
        layouts.truncate(filled.max(0) as usize);
        layouts
    }
}

/// The character a keyboard layout types for AltGr and a key, if it types one.
fn typed_with_altgr(layout: HKL, key: u32, shift: bool) -> Option<char> {
    const DOWN: u8 = 0x80;
    /// Leaves the keyboard's own state alone, such as an accent waiting for its letter.
    const KEEP_STATE: u32 = 1 << 2;

    let mut keys = [0u8; 256];
    keys[usize::from(VK_CONTROL)] = DOWN;
    keys[usize::from(VK_MENU)] = DOWN;
    if shift {
        keys[usize::from(VK_SHIFT)] = DOWN;
    }
    let mut typed = [0u16; 8];
    let count = unsafe {
        let scan_code = MapVirtualKeyExW(key, MAPVK_VK_TO_VSC, layout);
        ToUnicodeEx(key, scan_code, keys.as_ptr(), typed.as_mut_ptr(), typed.len() as i32, KEEP_STATE, layout)
    };
    // A negative count is an accent that waits for the next letter, which is typing too.
    if count == 0 {
        return None;
    }
    char::from_u32(u32::from(typed[0])).filter(|character| !character.is_control() && !character.is_whitespace())
}

/// The language a keyboard layout is for, in English: "Romanian".
fn language_of(layout: HKL) -> Option<String> {
    // The low half of the handle is the language's identifier.
    let language = (layout as usize & 0xFFFF) as u32;
    let mut name = [0u16; 80];
    let length =
        unsafe { GetLocaleInfoW(language, LOCALE_SENGLISHLANGUAGENAME, name.as_mut_ptr(), name.len() as i32) };
    // The length takes in the terminating zero.
    (length > 1).then(|| String::from_utf16_lossy(&name[..length as usize - 1]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HotkeyState {
    /// Registered: pressing it opens quick add.
    Active,
    /// The setting is empty, so no hotkey is wanted.
    Off,
    /// Another program holds the combination.
    Taken,
    /// The setting is not a combination that can be used.
    Invalid,
    /// Windows refused it for another reason.
    Failed,
}

/// What the widget and the tray say about the hotkey. Mirrored by
/// `HotkeyStatus` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HotkeyStatus {
    /// The combination, tidied up where it could be read: "Ctrl+Alt+T".
    pub combination: String,
    pub state: HotkeyState,
    /// Why the hotkey does not work, as a sentence for the user.
    pub problem: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub enum HotkeyEvent {
    /// The user pressed the hotkey.
    Pressed,
    /// `status()` changed by itself: a combination another program held has come free.
    StatusChanged,
}

type Listener = Box<dyn Fn(HotkeyEvent) + Send + Sync>;

/// The setting in force and how it fared.
struct Current {
    /// `None` when the setting is empty or cannot be read.
    wanted: Option<Combination>,
    status: HotkeyStatus,
}

/// The message-only window the hotkey is registered on.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static LISTENER: OnceLock<Listener> = OnceLock::new();
static CURRENT: Mutex<Option<Current>> = Mutex::new(None);

/// Creates the hidden window that receives the hotkey. Call once, before `apply`.
pub fn install(listener: impl Fn(HotkeyEvent) + Send + Sync + 'static) -> Result<(), String> {
    if WINDOW.load(Relaxed) != 0 {
        return Err("the hotkey is already set up".into());
    }
    let _ = LISTENER.set(Box::new(listener));

    let class_name = win::wide("TickpaneHotkey");
    let hwnd = unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(hotkey_proc),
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
        // Message-only: never on screen, it exists to be sent WM_HOTKEY.
        CreateWindowExW(0, class_name.as_ptr(), class_name.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), instance, null())
    };
    if hwnd.is_null() {
        return Err("could not create the window that listens for the hotkey".into());
    }
    WINDOW.store(hwnd as isize, Relaxed);
    Ok(())
}

pub fn status() -> HotkeyStatus {
    let current = lock();
    let status = current.as_ref().map(|current| current.status.clone());
    status.unwrap_or(HotkeyStatus { combination: String::new(), state: HotkeyState::Off, problem: None })
}

/// Makes `setting` the hotkey in place of the one before, whether or not it
/// can be registered. If it cannot, the returned status says why, and a
/// combination that another program holds is tried again every few seconds.
pub fn apply(setting: &str) -> HotkeyStatus {
    let setting = setting.trim();
    let hwnd = window();
    if hwnd.is_null() {
        let problem = Some("The hotkey could not be set up.".to_string());
        return remember(None, HotkeyStatus { combination: setting.to_string(), state: HotkeyState::Failed, problem });
    }
    unsafe {
        // Both are harmless when there was no hotkey and no timer.
        UnregisterHotKey(hwnd, HOTKEY_ID);
        KillTimer(hwnd, RETRY_TIMER);
    }

    let (wanted, status) = match parse(setting) {
        Ok(None) => (None, HotkeyStatus { combination: String::new(), state: HotkeyState::Off, problem: None }),
        Ok(Some(combination)) => (Some(combination), register(hwnd, HOTKEY_ID, combination)),
        Err(error) => {
            let problem = Some(format!("The hotkey “{setting}” in the settings cannot be used: {error}."));
            (None, HotkeyStatus { combination: setting.to_string(), state: HotkeyState::Invalid, problem })
        }
    };
    if status.state == HotkeyState::Taken {
        unsafe {
            SetTimer(hwnd, RETRY_TIMER, RETRY_MS, None);
        }
    }
    remember(wanted, status)
}

/// Changes to `setting` only if it can be registered. If it cannot, the hotkey
/// in use stays exactly as it is and the error says what is wrong, in words
/// for the user.
pub fn switch_to(setting: &str) -> Result<HotkeyStatus, String> {
    let setting = setting.trim();
    let wanted = parse(setting).map_err(|error| format!("“{setting}” cannot be used as a hotkey: {error}."))?;
    let Some(combination) = wanted else {
        // No hotkey at all is always possible.
        return Ok(apply(""));
    };
    let in_use = {
        let current = lock();
        current.as_ref().is_some_and(|current| current.wanted == Some(combination) && current.status.state == HotkeyState::Active)
    };
    if in_use {
        return Ok(status());
    }

    // Under a second id first, so that the hotkey in use is only given up once
    // the new one is known to be free.
    let hwnd = window();
    let trial = register(hwnd, TRIAL_ID, combination);
    if trial.state != HotkeyState::Active {
        return Err(trial.problem.unwrap_or_else(|| "That hotkey could not be registered.".to_string()));
    }
    unsafe {
        UnregisterHotKey(hwnd, TRIAL_ID);
    }
    Ok(apply(setting))
}

/// Asks Windows for the combination and describes how that went.
fn register(hwnd: HWND, id: i32, combination: Combination) -> HotkeyStatus {
    let name = combination.to_string();
    if hwnd.is_null() {
        // Without a window the hotkey would belong to the thread and never be heard.
        let problem = Some("The hotkey could not be set up.".to_string());
        return HotkeyStatus { combination: name, state: HotkeyState::Failed, problem };
    }
    // MOD_NOREPEAT: holding the keys down counts as one press.
    let registered = unsafe { RegisterHotKey(hwnd, id, combination.modifiers | MOD_NOREPEAT, combination.key) } != 0;
    let (state, problem) = if registered {
        (HotkeyState::Active, None)
    } else {
        match unsafe { GetLastError() } {
            ERROR_HOTKEY_ALREADY_REGISTERED => {
                (HotkeyState::Taken, Some(format!("{name} is in use by another program, so it does not open quick add.")))
            }
            code => (HotkeyState::Failed, Some(format!("Windows did not accept {name} as a hotkey (error {code})."))),
        }
    };
    HotkeyStatus { combination: name, state, problem }
}

/// Tries again for a combination another program was holding.
fn retry() {
    let hwnd = window();
    let (changed, still_waiting) = {
        let mut current = lock();
        match current.as_mut() {
            Some(Current { wanted: Some(combination), status }) if status.state == HotkeyState::Taken => {
                let now = register(hwnd, HOTKEY_ID, *combination);
                let changed = now != *status;
                *status = now;
                (changed, status.state == HotkeyState::Taken)
            }
            // Nothing is waiting any more: the setting was changed meanwhile.
            _ => (false, false),
        }
    };
    if !still_waiting {
        unsafe {
            KillTimer(hwnd, RETRY_TIMER);
        }
    }
    if changed {
        notify(HotkeyEvent::StatusChanged);
    }
}

fn remember(wanted: Option<Combination>, status: HotkeyStatus) -> HotkeyStatus {
    *lock() = Some(Current { wanted, status: status.clone() });
    status
}

fn window() -> HWND {
    win::hwnd(WINDOW.load(Relaxed))
}

fn lock() -> MutexGuard<'static, Option<Current>> {
    // A panic while holding the lock leaves what it guards intact.
    CURRENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Never called with the lock held: listeners read `status()`.
fn notify(event: HotkeyEvent) {
    if let Some(listener) = LISTENER.get() {
        listener(event);
    }
}

unsafe extern "system" fn hotkey_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_HOTKEY if wparam as i32 == HOTKEY_ID => {
            notify(HotkeyEvent::Pressed);
            return 0;
        }
        WM_TIMER if wparam == RETRY_TIMER => {
            retry();
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tidy(text: &str) -> String {
        parse(text).unwrap().unwrap().to_string()
    }

    #[test]
    fn reads_combinations_however_they_are_written() {
        assert_eq!(tidy("Ctrl+Alt+T"), "Ctrl+Alt+T");
        assert_eq!(tidy(" alt + CONTROL + t "), "Ctrl+Alt+T");
        assert_eq!(tidy("win+shift+f12"), "Shift+Win+F12");
        assert_eq!(tidy("Alt+Space"), "Alt+Space");
        assert_eq!(tidy("ctrl+pagedown"), "Ctrl+PageDown");
        assert_eq!(tidy("Ctrl+Shift+7"), "Ctrl+Shift+7");
        assert_eq!(tidy("Super+F24"), "Win+F24");
        // The default has to be readable, or a new installation would have no hotkey.
        assert_eq!(tidy(DEFAULT), DEFAULT);
    }

    #[test]
    fn gives_windows_the_right_codes() {
        let combination = parse("Ctrl+Alt+T").unwrap().unwrap();
        assert_eq!(combination, Combination { modifiers: MOD_CONTROL | MOD_ALT, key: 0x54 });
        assert_eq!(parse("Win+F2").unwrap().unwrap(), Combination { modifiers: MOD_WIN, key: 0x71 });
        assert_eq!(parse("Alt+Enter").unwrap().unwrap(), Combination { modifiers: MOD_ALT, key: 0x0D });
    }

    #[test]
    fn an_empty_setting_means_no_hotkey() {
        assert_eq!(parse(""), Ok(None));
        assert_eq!(parse("   "), Ok(None));
    }

    #[test]
    fn refuses_what_could_not_work() {
        // A hotkey that fires on a plain or capital letter would get in the way of typing.
        assert_eq!(parse("T"), Err(ParseError::NoModifier));
        assert_eq!(parse("Shift+T"), Err(ParseError::NoModifier));
        assert_eq!(parse("Ctrl+Alt"), Err(ParseError::NoKey));
        assert_eq!(parse("Ctrl+"), Err(ParseError::NoKey));
        assert_eq!(parse("Ctrl+A+B"), Err(ParseError::SeveralKeys));
        assert_eq!(parse("Ctrl+Foo"), Err(ParseError::UnknownKey("Foo".into())));
        assert_eq!(parse("Ctrl+F25"), Err(ParseError::UnknownKey("F25".into())));
        assert_eq!(parse("Ctrl+F0"), Err(ParseError::UnknownKey("F0".into())));
        assert_eq!(parse("Ctrl+é"), Err(ParseError::UnknownKey("é".into())));
    }

    #[test]
    fn warns_about_combinations_programs_use_themselves() {
        let copy = caution("Ctrl+C").unwrap();
        assert!(copy.starts_with("Many programs use Ctrl+C themselves."), "{copy}");
        assert!(caution("alt+f4").unwrap().contains("Alt+F4"));
        // Two modifier keys, or the Windows key, are what hotkeys are made of.
        assert_eq!(shortcut_caution(parse("Ctrl+Shift+Y").unwrap().unwrap()), None);
        assert_eq!(shortcut_caution(parse("Ctrl+Alt+T").unwrap().unwrap()), None);
        assert_eq!(shortcut_caution(parse("Win+Y").unwrap().unwrap()), None);
        // No combination, no warning: that it cannot be used is said elsewhere.
        assert_eq!(caution(""), None);
        assert_eq!(caution("Ctrl+Nope"), None);
        assert_eq!(caution("Shift+T"), None);
    }

    #[test]
    fn altgr_is_ctrl_and_alt_with_or_without_shift() {
        assert!(is_altgr(MOD_CONTROL | MOD_ALT));
        assert!(is_altgr(MOD_CONTROL | MOD_ALT | MOD_SHIFT));
        assert!(!is_altgr(MOD_CONTROL));
        assert!(!is_altgr(MOD_ALT | MOD_SHIFT));
        assert!(!is_altgr(MOD_CONTROL | MOD_ALT | MOD_WIN));
    }

    #[test]
    fn asking_the_installed_keyboards_does_not_fail() {
        // What they answer depends on the keyboards of the PC the test runs on.
        for layout in keyboard_layouts() {
            for key in [0x54, 0x45, 0x32] {
                if let Some(character) = typed_with_altgr(layout, key, false) {
                    assert!(!character.is_control());
                }
            }
            assert_ne!(language_of(layout).as_deref(), Some(""));
        }
        if let Some(warning) = caution("Ctrl+Alt+E") {
            assert!(warning.contains("AltGr+E types"), "{warning}");
        }
    }

    /// Uses the real `RegisterHotKey`, with a combination nobody is likely to
    /// have. The only test that touches the registration kept in this module.
    #[test]
    fn a_combination_held_elsewhere_is_reported_and_picked_up_once_free() {
        const RARE: &str = "Ctrl+Alt+Shift+F19";
        const OTHER: &str = "Ctrl+Alt+Shift+F18";
        const HELD_ELSEWHERE: i32 = 77;
        let rare = parse(RARE).unwrap().unwrap();
        // "Elsewhere" is this thread itself, which is all the same to Windows.
        // If something really does hold it, there is nothing to learn here.
        if unsafe { RegisterHotKey(null_mut(), HELD_ELSEWHERE, rare.modifiers, rare.key) } == 0 {
            return;
        }

        install(|_| {}).unwrap();
        let taken = apply(RARE);
        assert_eq!(taken.state, HotkeyState::Taken);
        assert_eq!(taken.combination, RARE);
        assert!(taken.problem.unwrap().contains("in use by another program"));
        // Changing to it is refused, and so is nonsense; neither disturbs what is set.
        assert!(switch_to(RARE).unwrap_err().contains("in use by another program"));
        assert!(switch_to("Ctrl+Nope").unwrap_err().contains("cannot be used as a hotkey"));
        assert_eq!(status().state, HotkeyState::Taken);

        unsafe {
            UnregisterHotKey(null_mut(), HELD_ELSEWHERE);
        }
        retry();
        assert_eq!(status(), HotkeyStatus { combination: RARE.into(), state: HotkeyState::Active, problem: None });

        // A free combination can be changed to, and the old one is then free again.
        if let Ok(changed) = switch_to(OTHER) {
            assert_eq!(changed, HotkeyStatus { combination: OTHER.into(), state: HotkeyState::Active, problem: None });
            assert_ne!(unsafe { RegisterHotKey(null_mut(), HELD_ELSEWHERE, rare.modifiers, rare.key) }, 0);
            unsafe {
                UnregisterHotKey(null_mut(), HELD_ELSEWHERE);
            }
        }

        let invalid = apply("Ctrl+Nope");
        assert_eq!(invalid.state, HotkeyState::Invalid);
        assert!(invalid.problem.unwrap().contains("“Nope” is not a key that can be used"));
        assert_eq!(apply("").state, HotkeyState::Off);
    }
}
