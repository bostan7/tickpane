//! "Start with Windows": the program's entry among the current user's startup
//! programs, the `Run` key in the registry. It needs no administrator rights
//! and is what Task Manager lists under "Startup apps".
//!
//! Nothing here is remembered in the settings file. The registry is asked each
//! time, so the switch on the settings screen shows what Windows will really do.
//!
//! The entry holds the full path of the copy that was running when the switch
//! was turned on. A program that is later installed somewhere else therefore
//! needs the entry pointed at its new place: `status` says when the entry
//! starts another copy, the settings screen offers to correct it, and `repair`
//! does so by itself when the old copy is gone.

use std::path::Path;

use serde::Serialize;

use crate::registry;
use crate::source;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Windows notes that the user switched an entry off in Task Manager or
/// under Settings > Apps > Startup. The entry itself stays in `RUN_KEY`.
const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// The name of the entry, which `identity::run_value` gives a build without
/// a test identity. The installer writes and removes the same one
/// (src-tauri/installer/hooks.nsh); the tests hold both to it.
#[cfg(test)]
const ENTRY: &str = "Tickpane";
/// The entry of a test run against a mock API, which never touches the real
/// one, and of the installer's test build.
#[cfg(test)]
const MOCK_ENTRY: &str = "Tickpane (mock API)";

/// `ENTRY`, `MOCK_ENTRY` in a test run, or a debug build's test identity's
/// own name (identity.rs), such as "Tickpane test main (mock API)".
fn entry_name() -> &'static str {
    crate::identity::run_value(source::mock_mode())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AutostartState {
    /// Windows does not start Tickpane.
    Off,
    /// Windows starts this copy of the program.
    On,
    /// Windows starts a Tickpane, but another copy than the one that is running.
    Elsewhere,
    /// There is an entry, and the user has switched it off in Windows' own
    /// list of startup apps, so nothing is started.
    Disabled,
}

/// What Windows will do when the user signs in. Mirrored by `Autostart` in
/// src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Autostart {
    pub state: AutostartState,
    /// The program the entry starts, when that is not the one that is running.
    pub other_program: Option<String>,
    /// The name of the entry in the registry.
    pub entry: &'static str,
}

/// Reads what is registered.
pub fn status() -> Autostart {
    let entry = entry_name();
    let command = registry::read_string(RUN_KEY, entry).unwrap_or_else(|code| {
        eprintln!("autostart: could not read the startup entry (error {code})");
        None
    });
    let approval = registry::read_binary(APPROVED_KEY, entry).ok().flatten();
    let this = std::env::current_exe().unwrap_or_default();
    let (state, other_program) = describe(command.as_deref(), approval.as_deref(), &this);
    Autostart { state, other_program, entry }
}

/// Makes Windows start this copy of the program when the user signs in, or
/// stop starting any. Returns what is registered afterwards; the error is a
/// sentence for the user.
pub fn set(enabled: bool) -> Result<Autostart, String> {
    let entry = entry_name();
    let outcome = if enabled {
        let program = std::env::current_exe()
            .map_err(|error| format!("Tickpane could not find out where its program file is ({error})."))?;
        registry::write_string(RUN_KEY, entry, &command_for(&program))
            // "Switched off in Startup apps" is kept apart from the entry;
            // turning the switch on here has to undo that as well.
            .and_then(|()| registry::delete_value(APPROVED_KEY, entry))
    } else {
        registry::delete_value(RUN_KEY, entry).and_then(|()| registry::delete_value(APPROVED_KEY, entry))
    };
    outcome.map_err(|code| format!("Windows did not let Tickpane change its startup entry (error {code})."))?;
    Ok(status())
}

/// Called when the app starts. An entry that points at a program file that is
/// no longer there, because its folder was moved or deleted, would start
/// nothing; it is pointed at the copy that is running. An entry for another
/// copy that still exists is left alone: which of two copies should start is
/// the user's decision.
pub fn repair() {
    let entry = entry_name();
    let Ok(Some(command)) = registry::read_string(RUN_KEY, entry) else {
        return;
    };
    let Ok(this) = std::env::current_exe() else {
        return;
    };
    let registered = program_of(&command);
    if same_program(registered, &this) || Path::new(registered).exists() {
        return;
    }
    match registry::write_string(RUN_KEY, entry, &command_for(&this)) {
        Ok(()) => eprintln!("autostart: {registered} is gone, so the startup entry now starts {}", this.display()),
        Err(code) => eprintln!("autostart: could not correct the startup entry (error {code})"),
    }
}

/// Works out the state from what the registry holds: the entry's command, and
/// the note Windows keeps when the user switches an entry off.
fn describe(command: Option<&str>, approval: Option<&[u8]>, this: &Path) -> (AutostartState, Option<String>) {
    let Some(command) = command else {
        return (AutostartState::Off, None);
    };
    let program = program_of(command);
    let other = (!same_program(program, this)).then(|| program.to_string());
    let state = if switched_off(approval) {
        AutostartState::Disabled
    } else if other.is_some() {
        AutostartState::Elsewhere
    } else {
        AutostartState::On
    };
    (state, other)
}

/// The command Windows runs: the program file, in quotes because the path may have spaces.
fn command_for(program: &Path) -> String {
    format!("\"{}\"", program.display())
}

/// The program file in a startup command, which may be quoted and may be followed by arguments.
fn program_of(command: &str) -> &str {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split('"').next().unwrap_or(rest);
    }
    // Without quotes the program ends at ".exe"; what follows are its arguments.
    match command.to_ascii_lowercase().find(".exe") {
        Some(index) => &command[..index + ".exe".len()],
        None => command,
    }
}

/// Windows does not tell capitals from small letters in a path, nor one kind of slash from the other.
fn same_program(registered: &str, this: &Path) -> bool {
    let tidy = |path: &str| path.trim().replace('/', "\\").to_lowercase();
    !registered.trim().is_empty() && tidy(registered) == tidy(&this.to_string_lossy())
}

/// Windows marks an entry the user switched off with an odd first byte (3,
/// against 2 for one that is on). No note at all means on.
fn switched_off(approval: Option<&[u8]>) -> bool {
    approval.and_then(|bytes| bytes.first()).is_some_and(|flag| flag & 1 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const ON: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const OFF: [u8; 12] = [3, 0, 0, 0, 0x10, 0x32, 0x54, 0x76, 0x98, 0xBA, 0xDC, 0x01];

    fn this() -> PathBuf {
        PathBuf::from(r"C:\Users\Ana\AppData\Local\Tickpane\tickpane.exe")
    }

    #[test]
    fn finds_the_program_in_a_startup_command() {
        assert_eq!(program_of(r#""C:\Program Files\Tickpane\tickpane.exe""#), r"C:\Program Files\Tickpane\tickpane.exe");
        assert_eq!(program_of(r#"  "C:\Apps\tickpane.exe" --minimized "#), r"C:\Apps\tickpane.exe");
        assert_eq!(program_of(r"C:\Apps\Tickpane.EXE --minimized"), r"C:\Apps\Tickpane.EXE");
        assert_eq!(program_of(r"C:\Apps\tickpane.exe"), r"C:\Apps\tickpane.exe");
        assert_eq!(program_of("tickpane"), "tickpane");
        assert_eq!(program_of(""), "");
    }

    #[test]
    fn the_command_it_writes_is_the_one_it_recognises() {
        let command = command_for(&this());
        assert_eq!(command, r#""C:\Users\Ana\AppData\Local\Tickpane\tickpane.exe""#);
        assert!(same_program(program_of(&command), &this()));
    }

    #[test]
    fn tells_this_copy_from_another() {
        assert!(same_program(r"c:\users\ana\appdata\local\tickpane\TICKPANE.EXE", &this()));
        assert!(same_program(r"C:/Users/Ana/AppData/Local/Tickpane/tickpane.exe", &this()));
        assert!(!same_program(r"D:\Work\tickpane\target\release\tickpane.exe", &this()));
        assert!(!same_program("", &this()));
        // A name with letters outside ASCII, as user folders often have.
        let named = PathBuf::from(r"C:\Users\Ștefan\tickpane.exe");
        assert!(same_program(r"C:\Users\ȘTEFAN\tickpane.exe", &named));
    }

    #[test]
    fn says_what_windows_will_do() {
        let here = command_for(&this());
        let there = r#""D:\Work\tickpane\target\release\tickpane.exe""#;

        assert_eq!(describe(None, None, &this()), (AutostartState::Off, None));
        // A note without an entry is left over from an entry that was removed.
        assert_eq!(describe(None, Some(&OFF), &this()), (AutostartState::Off, None));

        assert_eq!(describe(Some(&here), None, &this()), (AutostartState::On, None));
        assert_eq!(describe(Some(&here), Some(&ON), &this()), (AutostartState::On, None));
        assert_eq!(describe(Some(&here), Some(&OFF), &this()), (AutostartState::Disabled, None));

        let other = Some(r"D:\Work\tickpane\target\release\tickpane.exe".to_string());
        assert_eq!(describe(Some(there), None, &this()), (AutostartState::Elsewhere, other.clone()));
        // Switched off in Windows counts first: nothing is started, whichever copy it names.
        assert_eq!(describe(Some(there), Some(&OFF), &this()), (AutostartState::Disabled, other));
    }

    #[test]
    fn reads_the_note_windows_keeps_for_a_switched_off_entry() {
        assert!(!switched_off(None));
        assert!(!switched_off(Some(&[])));
        assert!(!switched_off(Some(&ON)));
        assert!(switched_off(Some(&OFF)));
        // Windows also writes 6 and 7 for entries it manages itself.
        assert!(!switched_off(Some(&[6, 0, 0, 0])));
        assert!(switched_off(Some(&[7, 0, 0, 0])));
    }

    #[test]
    fn the_installer_uses_the_entry_this_reads() {
        // The installer cannot ask this code, so it carries the names itself.
        let hooks = include_str!("../installer/hooks.nsh");
        assert!(hooks.contains(&format!(r#"!define /ifndef TICKPANE_RUN_VALUE "{ENTRY}""#)));
        assert!(hooks.contains(&format!(r#"!define TICKPANE_RUN_KEY "{RUN_KEY}""#)));
        assert!(hooks.contains(&format!(r#"!define TICKPANE_APPROVED_KEY "{APPROVED_KEY}""#)));
        // It writes the command as `command_for` does: the program, in quotes.
        assert!(hooks.contains(r#"'"$INSTDIR\${TICKPANE_EXE}"'"#));
        // Its test build uses the entry of test runs, never the real one.
        let test_hooks = include_str!("../../tools/installer-test/hooks.nsh");
        assert!(test_hooks.contains(&format!(r#"!define TICKPANE_RUN_VALUE "{MOCK_ENTRY}""#)));
        assert_ne!(ENTRY, MOCK_ENTRY);
        // A build without a test identity (the installer's builds) reads those
        // names; a test identity's are its own and never these.
        assert_eq!(crate::identity::entry_prefix(None, false), ENTRY);
        assert_eq!(crate::identity::entry_prefix(None, true), MOCK_ENTRY);
        let main = crate::identity::Identity::new("main");
        assert_ne!(crate::identity::entry_prefix(main.as_ref(), false), ENTRY);
        assert_ne!(crate::identity::entry_prefix(main.as_ref(), true), MOCK_ENTRY);
    }

    #[test]
    fn a_test_build_reads_the_registry_without_error() {
        // Whatever is registered on this PC, asking must not fail or change it.
        let before = status();
        assert_eq!(before, status());
        assert!(before.entry.starts_with("Tickpane"));
    }
}
