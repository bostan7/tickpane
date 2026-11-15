//! "On this PC, no account": one click makes `Documents\Tickpane` with a
//! starter note and uses it as the Markdown notes source.
//!
//! - Where "Documents" is, is decided by `decide`, which never asks Windows in
//!   a limited run (a debug test run): there it is `<test root>\Documents`,
//!   made inside the test root. Otherwise it is Windows' own Documents folder
//!   (`SHGetKnownFolderPath`), wherever it is redirected, OneDrive included.
//! - `prepare` makes the `Tickpane` folder, and the inbox note in it only when
//!   the folder was made just now. A folder that is there already is used
//!   exactly as it is: nothing in it is made, changed or read here.
//!
//! Nothing here logs a path, a folder's or a note's name: kinds only.

use std::ffi::{c_void, OsString};
use std::fs;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, FOLDERID_Documents, KF_FLAG_DEFAULT, KF_FLAG_DONT_VERIFY, KNOWN_FOLDER_FLAG};

use crate::diagnostics;
use crate::markdown::files;
use crate::source;
use crate::source::markdown::{checked_options, MarkdownOptions, DEFAULT_INBOX};

/// The folder "On this PC" makes in Documents.
pub const FOLDER_NAME: &str = "Tickpane";

/// What the starter note holds: two lines of text, then an empty line, so
/// that the first task added comes after a blank line. UTF-8, no BOM, LF.
pub const STARTER: &str = "Tickpane keeps your tasks in this file. Each task is one line: \"- [ ]\" marks a task to do and \"- [x]\" one that is done.\n\
You can open and change this file in any text editor, such as Notepad, or open its folder in Obsidian. Tickpane picks up your changes by itself.\n\
\n";

const NO_DOCUMENTS: &str = "Tickpane could not find your Documents folder. Choose another folder instead.";
const NO_TEST_FOLDER: &str = "This test run has no test folder for Markdown notes.";
const FILE_IN_THE_WAY: &str =
    "There is a file named Tickpane in your Documents folder, so Tickpane cannot make its folder there. Choose another folder instead.";
const BROKEN_LINK: &str = "There is a shortcut named Tickpane in your Documents folder that leads to a folder that is not there any more, \
so Tickpane cannot make its folder there. Choose another folder instead.";

/// What went wrong on the disk, in words for a sentence.
fn in_words(kind: io::ErrorKind) -> &'static str {
    match kind {
        io::ErrorKind::PermissionDenied => "Windows did not allow it",
        io::ErrorKind::NotFound => "the folder is not there",
        io::ErrorKind::ReadOnlyFilesystem => "the drive is read-only",
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => "the drive is full",
        io::ErrorKind::NetworkUnreachable | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkDown | io::ErrorKind::TimedOut => {
            "the drive cannot be reached"
        }
        _ => "Windows reported an error",
    }
}

/// Where "Documents" is in this run, decided without the file system.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Base {
    /// A test run: `documents` is `<root>\Documents`, made inside `root` when used.
    Test { root: PathBuf, documents: PathBuf },
    /// Windows' Documents folder.
    Windows(PathBuf),
}

impl Base {
    fn documents(&self) -> &Path {
        match self {
            Base::Test { documents, .. } => documents,
            Base::Windows(documents) => documents,
        }
    }
}

/// The base of a run: in a limited run `<root>\Documents` (never the real
/// Documents, and `documents` is never asked), an error without a root;
/// otherwise what `documents` (Windows) says. The error is a sentence.
fn decide(limited: bool, root: Option<&Path>, documents: impl FnOnce() -> Option<PathBuf>) -> Result<Base, String> {
    if limited {
        let root = root.ok_or_else(|| NO_TEST_FOLDER.to_string())?;
        // Without `..` or a relative start, as the notes source compares folders;
        // this reads nothing on disk.
        let root = std::path::absolute(root).map_err(|_| NO_TEST_FOLDER.to_string())?;
        let documents = root.join("Documents");
        return Ok(Base::Test { root, documents });
    }
    documents().filter(|path| !path.as_os_str().is_empty()).map(Base::Windows).ok_or_else(|| NO_DOCUMENTS.to_string())
}

/// The base, ready to make a folder in: a test run's `Documents` is made
/// inside the test root, which must be there.
fn ready(base: Base) -> Result<PathBuf, String> {
    match base {
        Base::Test { root, documents } => {
            if !fs::metadata(&root).is_ok_and(|metadata| metadata.is_dir()) {
                return Err(NO_TEST_FOLDER.to_string());
            }
            fs::create_dir_all(&documents)
                .map_err(|error| format!("This test run could not make its Documents folder inside the test folder: {}.", in_words(error.kind())))?;
            Ok(documents)
        }
        Base::Windows(documents) => Ok(documents),
    }
}

/// Whether this run keeps to the test folder: every debug build does, so that
/// one started without the rig (`tauri dev`, a debug exe started by hand)
/// can never make a folder in the real Documents; without a test folder it
/// makes none. Release builds use Windows' Documents.
fn limited_run() -> bool {
    cfg!(debug_assertions) || source::markdown_folders_limited()
}

/// The Documents folder of this run, for making the folder in (it may touch
/// the file system, and Windows verifies the folder: not on the main thread).
pub fn base() -> Result<PathBuf, String> {
    let base = decide(limited_run(), source::markdown_test_root(), || known_documents(KF_FLAG_DEFAULT))?;
    ready(base)
}

/// The folder "On this PC" would use, for showing: decided as `base` is, but
/// Windows is asked without checking the folder (no file system access, so
/// an offline network Documents cannot stall the main thread). Asked each
/// time, which is cheap, so that a Documents folder moved meanwhile (into
/// OneDrive, say) shows where the click will make it. `None` when it cannot
/// be known.
pub fn shown_folder() -> Option<String> {
    shown_with(limited_run(), source::markdown_test_root(), || known_documents(KF_FLAG_DONT_VERIFY)).map(|folder| folder.display().to_string())
}

fn shown_with(limited: bool, root: Option<&Path>, documents: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    decide(limited, root, documents).ok().map(|base| base.documents().join(FOLDER_NAME))
}

/// Windows' Documents folder for the user, wherever it is redirected.
fn known_documents(flags: KNOWN_FOLDER_FLAG) -> Option<PathBuf> {
    // SAFETY: `FOLDERID_Documents` is a constant that outlives the call, and
    // no token means the current user. On success Windows hands over a
    // NUL-terminated string it allocated with CoTaskMemAlloc: it is read here
    // while it is valid, copied, and freed once with CoTaskMemFree, and the
    // pointer is not used afterwards. Microsoft's documentation asks callers
    // to free the pointer whether the call succeeds or not; on failure the
    // `windows` crate's wrapper returns only the error and not the pointer,
    // which Windows sets to NULL then, so there is nothing to free (and no
    // way to reach it here).
    let path = unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, flags, None) }.ok()?;
    if path.is_null() {
        return None;
    }
    // SAFETY: as above; `as_wide` reads up to the NUL of the string Windows made.
    let wide = unsafe { OsString::from_wide(path.as_wide()) };
    // SAFETY: allocated by Windows with CoTaskMemAlloc and freed exactly once.
    unsafe { CoTaskMemFree(Some(path.0 as *const c_void)) };
    let path = PathBuf::from(wide);
    (!path.as_os_str().is_empty()).then_some(path)
}

/// What `prepare` made, or found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub folder: PathBuf,
    /// The inbox note: where the tasks go, made or not.
    pub note: PathBuf,
    pub made_folder: bool,
    pub made_note: bool,
}

/// The inbox as the notes source uses it: a name it would refuse is the default.
fn usable_inbox(inbox: &str) -> String {
    checked_options(MarkdownOptions { inbox: inbox.to_string(), ..MarkdownOptions::default() })
        .map_or_else(|_| DEFAULT_INBOX.to_string(), |options| options.inbox)
}

/// Makes `base\Tickpane` and, only when it was made just now, the inbox note
/// in it holding `STARTER`. A folder of that name that is there already is
/// used exactly as it is. A note that cannot be made is not a failure: the
/// first task added makes it. The error is a sentence for the user.
pub fn prepare(base: &Path, inbox: &str) -> Result<Prepared, String> {
    if !fs::metadata(base).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(NO_DOCUMENTS.to_string());
    }
    let folder = base.join(FOLDER_NAME);
    let made_folder = match fs::metadata(&folder) {
        Ok(metadata) if metadata.is_dir() => false,
        Ok(_) => return Err(FILE_IN_THE_WAY.to_string()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => match fs::create_dir(&folder) {
            Ok(()) => true,
            // Made by another program a moment ago, or a link of that name
            // that leads nowhere (it reads as not found, yet the name is taken).
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => match fs::metadata(&folder) {
                Ok(metadata) if metadata.is_dir() => false,
                _ if fs::symlink_metadata(&folder).is_ok_and(|metadata| metadata.file_type().is_symlink()) => {
                    return Err(BROKEN_LINK.to_string())
                }
                _ => return Err(FILE_IN_THE_WAY.to_string()),
            },
            Err(error) => {
                return Err(format!(
                    "Tickpane could not make its folder in your Documents folder: {}. Choose another folder instead.",
                    in_words(error.kind())
                ))
            }
        },
        Err(error) => {
            return Err(format!("Tickpane could not look in your Documents folder: {}. Choose another folder instead.", in_words(error.kind())))
        }
    };
    let note = folder.join(usable_inbox(inbox).replace('/', "\\"));
    let made_note = made_folder
        && match files::create_note(&note, STARTER.as_bytes()) {
            Ok(()) => true,
            Err(failure) => {
                // `WriteFailure` holds kinds and error numbers only, never a path.
                diagnostics::warn("markdown", &format!("this PC: the starter note was not made ({failure:?})"));
                false
            }
        };
    let (folder_word, note_word) = (if made_folder { "made" } else { "used" }, if made_note { "made" } else { "not made" });
    diagnostics::info("markdown", &format!("this PC: folder {folder_word}, note {note_word}"));
    Ok(Prepared { folder, note, made_folder, made_note })
}

/// `use_this_pc`'s answer. Mirrored by `ThisPc` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThisPc {
    /// The notes folder now connected.
    pub folder: String,
    /// The inbox note in it, for the one-click folder; `None` for a folder chosen in the dialog.
    pub note: Option<String>,
    pub made_folder: bool,
    pub made_note: bool,
}

impl ThisPc {
    /// A folder the user chose: connected as it is, nothing made.
    pub fn chosen(folder: String) -> ThisPc {
        ThisPc { folder, note: None, made_folder: false, made_note: false }
    }
}

impl From<Prepared> for ThisPc {
    fn from(prepared: Prepared) -> ThisPc {
        ThisPc {
            folder: prepared.folder.display().to_string(),
            note: Some(prepared.note.display().to_string()),
            made_folder: prepared.made_folder,
            made_note: prepared.made_note,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;
    use crate::markdown::index;
    use crate::markdown::testdir::TestDir;
    use crate::markdown::write;

    fn never() -> Option<PathBuf> {
        panic!("a limited run must never ask Windows for the Documents folder");
    }

    /// Every file and folder under `dir`, relative, sorted.
    fn listing(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(next) = stack.pop() {
            for entry in fs::read_dir(&next).unwrap().flatten() {
                let path = entry.path();
                out.push(path.strip_prefix(dir).unwrap().display().to_string());
                if entry.file_type().unwrap().is_dir() {
                    stack.push(path);
                }
            }
        }
        out.sort();
        out
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn a_limited_run_uses_its_test_root_and_never_asks_windows() {
        let root = TestDir::new("local-start-base");
        let base = decide(true, Some(root.path()), never).unwrap();
        assert_eq!(base, Base::Test { root: root.path().to_path_buf(), documents: root.path().join("Documents") });
        // Decided without the file system: nothing is made until it is used.
        assert!(!root.path().join("Documents").exists());
        let documents = ready(base).unwrap();
        assert_eq!(documents, root.path().join("Documents"));
        assert!(documents.is_dir());
        assert!(documents.starts_with(root.path()));
        // Without a root, no folder at all.
        assert_eq!(decide(true, None, never).unwrap_err(), "This test run has no test folder for Markdown notes.");
        assert_eq!(shown_with(true, None, never), None);
        // A root that is not there is not made.
        let gone = root.path().join("not there");
        assert_eq!(ready(decide(true, Some(&gone), never).unwrap()).unwrap_err(), "This test run has no test folder for Markdown notes.");
        assert!(!gone.exists());
        // What Settings shows, without making anything.
        let other = TestDir::new("local-start-shown");
        assert_eq!(shown_with(true, Some(other.path()), never), Some(other.path().join("Documents").join("Tickpane")));
        assert!(listing(other.path()).is_empty());
    }

    #[test]
    fn otherwise_the_base_is_what_windows_says() {
        let documents = PathBuf::from(r"C:\Users\Someone\OneDrive\Documents");
        assert_eq!(decide(false, None, || Some(documents.clone())).unwrap(), Base::Windows(documents.clone()));
        // The test root counts only in a limited run.
        assert_eq!(decide(false, Some(Path::new(r"D:\root")), || Some(documents.clone())).unwrap(), Base::Windows(documents.clone()));
        assert_eq!(shown_with(false, None, || Some(documents.clone())), Some(documents.join("Tickpane")));
        let error = "Tickpane could not find your Documents folder. Choose another folder instead.";
        assert_eq!(decide(false, None, || None).unwrap_err(), error);
        assert_eq!(decide(false, None, || Some(PathBuf::new())).unwrap_err(), error);
        assert_eq!(shown_with(false, None, || None), None);
    }

    #[test]
    fn a_fresh_base_gets_the_folder_and_the_starter_note_byte_for_byte() {
        let base = TestDir::new("local-start-fresh");
        let prepared = prepare(base.path(), "Tickpane.md").unwrap();
        let folder = base.path().join("Tickpane");
        assert_eq!(prepared, Prepared { folder: folder.clone(), note: folder.join("Tickpane.md"), made_folder: true, made_note: true });
        assert_eq!(fs::read(folder.join("Tickpane.md")).unwrap(), STARTER.as_bytes());
        // Nothing else: no temporary file is left beside it.
        assert_eq!(listing(base.path()), ["Tickpane", r"Tickpane\Tickpane.md"]);
        let shown = ThisPc::from(prepared);
        assert_eq!(serde_json::to_value(&shown).unwrap()["madeNote"], true);
        assert_eq!(shown.note, Some(folder.join("Tickpane.md").display().to_string()));
    }

    #[test]
    fn an_inbox_in_a_subfolder_is_made_there_and_one_that_cannot_be_used_is_the_default() {
        let base = TestDir::new("local-start-inbox");
        let prepared = prepare(base.path(), "Inbox/Tasks.md").unwrap();
        let note = base.path().join("Tickpane").join("Inbox").join("Tasks.md");
        assert_eq!(prepared.note, note);
        assert!(prepared.made_note);
        assert_eq!(fs::read_to_string(&note).unwrap(), STARTER);

        let odd = TestDir::new("local-start-odd-inbox");
        let prepared = prepare(odd.path(), "../outside.md").unwrap();
        assert_eq!(prepared.note, odd.path().join("Tickpane").join("Tickpane.md"));
        assert_eq!(listing(odd.path()), ["Tickpane", r"Tickpane\Tickpane.md"]);
    }

    #[test]
    fn an_existing_empty_folder_is_used_and_nothing_is_made_in_it() {
        let base = TestDir::new("local-start-empty");
        fs::create_dir(base.path().join("Tickpane")).unwrap();
        let prepared = prepare(base.path(), "Tickpane.md").unwrap();
        assert!(!prepared.made_folder && !prepared.made_note);
        assert_eq!(prepared.folder, base.path().join("Tickpane"));
        assert_eq!(listing(base.path()), ["Tickpane"]);
    }

    #[test]
    fn an_existing_folder_with_the_user_s_note_is_left_exactly_as_it_is() {
        let base = TestDir::new("local-start-kept");
        let mine = "My own list\r\n- [ ] Call the bank\r\n";
        let note = base.write("Tickpane/Tickpane.md", mine);
        base.write("Tickpane/Ideas.md", "- [ ] Paint the shed\n");
        let before = modified(&note);
        let prepared = prepare(base.path(), "Tickpane.md").unwrap();
        assert!(!prepared.made_folder && !prepared.made_note);
        assert_eq!(prepared.note, note);
        assert_eq!(fs::read(&note).unwrap(), mine.as_bytes());
        assert_eq!(modified(&note), before);
        assert_eq!(listing(base.path()), ["Tickpane", r"Tickpane\Ideas.md", r"Tickpane\Tickpane.md"]);
    }

    #[test]
    fn a_file_named_tickpane_or_a_missing_base_is_said_in_a_sentence() {
        let base = TestDir::new("local-start-file");
        base.write("Tickpane", "not a folder");
        assert_eq!(
            prepare(base.path(), "Tickpane.md").unwrap_err(),
            "There is a file named Tickpane in your Documents folder, so Tickpane cannot make its folder there. Choose another folder instead."
        );
        assert_eq!(fs::read_to_string(base.path().join("Tickpane")).unwrap(), "not a folder");
        let missing = base.path().join("No Documents");
        assert_eq!(prepare(&missing, "Tickpane.md").unwrap_err(), "Tickpane could not find your Documents folder. Choose another folder instead.");
        assert!(!missing.exists());
        // A base that is a file is no Documents folder either.
        assert!(prepare(&base.path().join("Tickpane"), "Tickpane.md").unwrap_err().contains("could not find your Documents folder"));
    }

    #[test]
    fn the_starter_note_holds_no_task_and_the_first_add_comes_after_a_blank_line() {
        assert!(index::scan(STARTER, None).tasks.is_empty());
        assert!(index::scan(STARTER, None).headings.is_empty());
        assert!(!STARTER.starts_with('\u{feff}') && !STARTER.contains('\r'));
        assert!(STARTER.ends_with(".\n\n"));
        assert_eq!(STARTER.lines().count(), 3);
        let (text, line) = write::add_line(Some(STARTER), "- [ ] Buy milk", None);
        assert_eq!(text, STARTER.to_string() + "- [ ] Buy milk\n");
        assert_eq!(line, 3);
        let added = index::scan(&text, None);
        assert_eq!(added.tasks.len(), 1);
        assert_eq!(added.tasks[0].text, "- [ ] Buy milk");
    }

    #[test]
    fn a_debug_build_never_reaches_the_real_documents() {
        // Tests are a debug build: limited even with no mock and no test folder set.
        assert!(limited_run());
        if source::markdown_test_root().is_none() {
            assert_eq!(base().unwrap_err(), "This test run has no test folder for Markdown notes.");
            assert_eq!(shown_folder(), None);
        }
    }

    #[test]
    fn disk_errors_are_said_in_words() {
        assert_eq!(in_words(io::ErrorKind::PermissionDenied), "Windows did not allow it");
        assert_eq!(in_words(io::ErrorKind::StorageFull), "the drive is full");
        assert_eq!(in_words(io::ErrorKind::Other), "Windows reported an error");
        for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::NotFound, io::ErrorKind::Interrupted] {
            assert!(!in_words(kind).contains("Denied") && !in_words(kind).contains('('), "{kind:?}");
        }
    }

    #[test]
    fn a_link_named_tickpane_that_leads_nowhere_is_said_as_such_and_left_alone() {
        let base = TestDir::new("local-start-broken-link");
        let target = base.path().join("Gone");
        fs::create_dir(&target).unwrap();
        let link = base.path().join("Tickpane");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output().is_ok_and(|output| output.status.success());
        if !made {
            eprintln!("NOTE: a junction could not be made here, so this test checked nothing");
            return;
        }
        fs::remove_dir(&target).unwrap();
        let error = prepare(base.path(), "Tickpane.md").unwrap_err();
        assert!(error.starts_with("There is a shortcut named Tickpane"), "{error}");
        // The link is still there, untouched, and nothing was made.
        assert!(fs::symlink_metadata(&link).is_ok_and(|metadata| metadata.file_type().is_symlink()));
        assert_eq!(listing(base.path()), ["Tickpane"]);
        fs::remove_dir(&link).unwrap();
    }

    #[test]
    fn a_chosen_folder_is_answered_as_it_was_given() {
        let chosen = ThisPc::chosen(r"D:\Vault".into());
        let value = serde_json::to_value(&chosen).unwrap();
        assert_eq!(value, serde_json::json!({ "folder": r"D:\Vault", "note": null, "madeFolder": false, "madeNote": false }));
    }
}
