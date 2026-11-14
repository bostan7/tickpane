//! The notes folder on disk: walking it for the notes it holds, reading one,
//! and writing one back whole and at once.
//!
//! - The walk leaves out every folder and file whose name starts with `.`
//!   (Obsidian leaves them out too: `.obsidian`, `.trash`, Tickpane's own
//!   temporary files), whatever the ignore patterns match, and every
//!   junction and symbolic link, which are never followed. A note is a
//!   `*.md` file (case-blind). A note OneDrive keeps only online is not read,
//!   since reading it would download it; it is counted.
//! - Reading shares the file with everyone (Obsidian and OneDrive may hold
//!   it), and a note another program holds without sharing counts as locked:
//!   its previous tasks stay, and it is read again next time.
//! - A note read for a change is held from the read to the write: others may
//!   read it, but not write it or put another file in its place
//!   (`read_for_change`); a note changed all the same is not written.
//! - A write never leaves half a note, nor no note: the new content goes to a
//!   temporary file in the same folder (`.<name>.tickpane-<random>.tmp`), is
//!   flushed to the disk, and then takes the note's place with `ReplaceFileW`,
//!   which moves the note aside to a backup name of its own (`.bak`) and keeps
//!   its creation time, attributes and permissions; where that cannot be used,
//!   with `MoveFileExW`. If the swap fails, the note is put back; a temporary
//!   file is never dropped while the note is missing. Hidden files left by a
//!   crash are swept an hour later, while their note is there (`walk`).
//!
//! Nothing here logs a path or a name.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, ReplaceFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    REPLACEFILE_IGNORE_MERGE_ERRORS,
};

use super::glob::Ignore;

/// A note larger than this is not read (nobody keeps tasks in one).
pub const MAX_NOTE_BYTES: u64 = 8 * 1024 * 1024;
/// A folder with more notes than this is not a vault but a whole drive or so.
pub const MAX_NOTES: usize = 50_000;

const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
/// OneDrive's (and other cloud clients') "kept only online": reading the data downloads it.
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

const ERROR_FILE_NOT_FOUND: i32 = 2;
const ERROR_PATH_NOT_FOUND: i32 = 3;
const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;
const ERROR_ALREADY_EXISTS: i32 = 183;
const ERROR_FILE_EXISTS: i32 = 80;
const ERROR_UNABLE_TO_REMOVE_REPLACED: i32 = 1175;
const ERROR_UNABLE_TO_MOVE_REPLACEMENT: i32 = 1176;
const ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: i32 = 1177;
const ERROR_USER_MAPPED_FILE: i32 = 1224;

/// One note the walk found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    /// Its path inside the notes folder, with `/` between names, as on disk.
    pub relative: String,
    pub size: u64,
    /// Last written, as a file time (100 ns since 1601).
    pub modified: u64,
    /// Kept only online: not to be read.
    pub online_only: bool,
}

/// What a walk found.
#[derive(Debug, Default)]
pub struct Walk {
    pub notes: Vec<Stat>,
    /// Folders inside that could not be listed (left out).
    pub unlisted_folders: usize,
    /// Tickpane's hidden files left over beside a note, old enough to go (`remove_leftovers`).
    pub leftovers: Vec<PathBuf>,
}

#[derive(Debug)]
pub enum WalkError {
    /// The notes folder itself cannot be listed (gone, a drive unplugged).
    Unreachable,
    /// More than `MAX_NOTES` notes.
    TooMany,
}

/// The notes in `root` and every folder under it, by the rules above. The
/// order is the file system's.
pub fn walk(root: &Path, ignore: &Ignore) -> Result<Walk, WalkError> {
    let mut walk = Walk::default();
    let mut folders: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    let mut first = true;
    while let Some((folder, prefix)) = folders.pop() {
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(_) if first => return Err(WalkError::Unreachable),
            Err(_) => {
                walk.unlisted_folders += 1;
                continue;
            }
        };
        first = false;
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let name = entry.file_name();
            // A name that is not Unicode cannot be written into a link or the index.
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with('.') {
                // Tickpane's own hidden files left from a crash or a failed
                // swap: swept once they are old, and only while their note is there.
                if leftover_of(name).is_some_and(|note| folder.join(note).is_file()) {
                    let old = entry.metadata().ok().filter(|metadata| metadata.is_file()).and_then(|metadata| metadata.modified().ok()).and_then(|at| at.elapsed().ok());
                    if old.is_some_and(|age| age >= LEFTOVER_AGE) {
                        walk.leftovers.push(entry.path());
                    }
                }
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            // Junctions and symbolic links (reparse points that stand for
            // another name) are never followed. Files OneDrive manages are
            // reparse points too, of another kind, and are read as files.
            if kind.is_symlink() {
                continue;
            }
            let relative = if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
            if kind.is_dir() {
                if !ignore.ignores(&relative, true) {
                    folders.push((entry.path(), relative));
                }
                continue;
            }
            if !kind.is_file() || !is_note_name(name) || ignore.ignores(&relative, false) {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let attributes = metadata.file_attributes();
            walk.notes.push(Stat {
                relative,
                size: metadata.len(),
                modified: metadata.last_write_time(),
                online_only: attributes & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_OFFLINE) != 0,
            });
            if walk.notes.len() > MAX_NOTES {
                return Err(WalkError::TooMany);
            }
        }
    }
    Ok(walk)
}

/// `*.md`, case-blind, with a name before it.
pub fn is_note_name(name: &str) -> bool {
    name.len() > 3 && name.get(name.len() - 3..).is_some_and(|end| end.eq_ignore_ascii_case(".md"))
}

/// The path of a note inside the notes folder.
pub fn note_path(root: &Path, relative: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        path.push(part);
    }
    path
}

/// Why a note was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadFailure {
    /// It is not there (any more).
    Gone,
    /// Another program holds it without sharing it: try again later.
    Locked,
    TooBig,
    NotUtf8,
    /// Not allowed to read it: lasting, until the user changes that.
    Denied,
    /// Its drive or share cannot be reached just now: try again later.
    Unreachable,
    /// Anything else, by kind: taken as lasting.
    Other(io::ErrorKind),
}

/// Reads a note whole, as text, sharing it with everyone. The text keeps a
/// byte-order mark if the file has one (it is U+FEFF at its start). A note
/// over `MAX_NOTE_BYTES` is not read at all.
pub fn read_note(path: &Path) -> Result<String, ReadFailure> {
    let file = fs::File::open(path).map_err(|error| read_failure(&error))?;
    read_open(&file).map(|(text, _)| text)
}

/// What a read saw of a note: its size and last-written time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub size: u64,
    pub modified: u64,
}

/// A note read for a change, held open until the change is written: others
/// may read it, and it may be renamed or deleted (so that `ReplaceFileW` can
/// swap it), but no other program can write it meanwhile. What it was when
/// read is in `seen`, to tell a save by another program that came in another
/// way (a new file put in its place).
pub struct HeldNote {
    /// Never read again: held for the hold.
    _file: fs::File,
    pub seen: Seen,
}

/// Reads a note for a change and keeps it from other writers (`HeldNote`).
/// A note another program has open for writing counts as locked.
pub fn read_for_change(path: &Path) -> Result<(String, HeldNote), ReadFailure> {
    let file = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE).open(path).map_err(|error| read_failure(&error))?;
    let (text, seen) = read_open(&file)?;
    Ok((text, HeldNote { _file: file, seen }))
}

fn read_open(file: &fs::File) -> Result<(String, Seen), ReadFailure> {
    let metadata = file.metadata().map_err(|error| read_failure(&error))?;
    if metadata.len() > MAX_NOTE_BYTES {
        return Err(ReadFailure::TooBig);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    // Never more than the limit, should it grow while being read.
    file.take(MAX_NOTE_BYTES + 1).read_to_end(&mut bytes).map_err(|error| read_failure(&error))?;
    if bytes.len() as u64 > MAX_NOTE_BYTES {
        return Err(ReadFailure::TooBig);
    }
    let text = String::from_utf8(bytes).map_err(|_| ReadFailure::NotUtf8)?;
    Ok((text, Seen { size: metadata.len(), modified: metadata.last_write_time() }))
}

fn read_failure(error: &io::Error) -> ReadFailure {
    match error.raw_os_error() {
        Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION) => ReadFailure::Locked,
        Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => ReadFailure::Gone,
        Some(ERROR_ACCESS_DENIED) => ReadFailure::Denied,
        code if passes(code, error.kind()) => ReadFailure::Unreachable,
        _ if error.kind() == io::ErrorKind::NotFound => ReadFailure::Gone,
        _ => ReadFailure::Other(error.kind()),
    }
}

/// An error that passes by itself: a drive or a network share away for now.
fn passes(code: Option<i32>, kind: io::ErrorKind) -> bool {
    // ERROR_NOT_READY, BAD_NETPATH, DEV_NOT_EXIST, UNEXP_NET_ERR, NETNAME_DELETED, BAD_NET_NAME,
    // SEM_TIMEOUT, DEVICE_NOT_CONNECTED, NETWORK_UNREACHABLE, NO_SYSTEM_RESOURCES.
    matches!(code, Some(21 | 53 | 55 | 59 | 64 | 67 | 121 | 1167 | 1231 | 1450)) || matches!(kind, io::ErrorKind::TimedOut | io::ErrorKind::Interrupted)
}

/// A note's size and last-written time now.
pub fn stat_note(path: &Path) -> io::Result<(u64, u64)> {
    let metadata = fs::metadata(path)?;
    Ok((metadata.len(), metadata.last_write_time()))
}

/// Whether the note is marked read-only.
pub fn is_read_only(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_READONLY != 0)
}

/// Why a note was not written. In every case but `Other` after a failed
/// swap (which the log tells), the note is as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteFailure {
    /// Another program holds it (Obsidian or OneDrive saving it): try again later.
    Locked,
    /// It changed since it was read (another program saved it): try again later, on its new text.
    Changed,
    ReadOnly,
    /// Not allowed to write it: lasting, until the user changes that.
    Denied,
    /// The note is not there (to replace), or already there (to create).
    Gone,
    Exists,
    /// Its drive or share cannot be reached just now: try again later.
    Unreachable,
    /// Anything else, as the OS error's number, never a path: taken as lasting.
    Other(String),
}

/// Puts `bytes` in the note's place at once: a temporary file beside it,
/// flushed, then swapped in with `ReplaceFileW`, which moves the note aside
/// to a backup name of its own so that, whatever fails, both are still there
/// to put back. `held` is the note as `read_for_change` read it: if the note
/// is not that any more, nothing is written (`Changed`). The note is never
/// left missing while a copy of it is beside it.
///
/// `ReplaceFileW`'s errors, with a backup name given (Microsoft's documentation):
/// 1175 (UNABLE_TO_REMOVE_REPLACED) and 1176 (UNABLE_TO_MOVE_REPLACEMENT): both
/// files keep their names; 1177 (UNABLE_TO_MOVE_REPLACEMENT_2): the note is
/// under the backup name and the new content still under its temporary one,
/// so the note is moved back. Without a backup name, 1176 would mean the note
/// is gone and only the temporary file holds the text: never without one here.
pub fn replace_note(path: &Path, bytes: &[u8], held: Option<HeldNote>) -> Result<(), WriteFailure> {
    if is_read_only(path) {
        return Err(WriteFailure::ReadOnly);
    }
    if !path.exists() {
        return Err(WriteFailure::Gone);
    }
    // `ReplaceFileW` needs only the right to delete the note, so it would swap
    // a note its permissions keep from being written: such a note is refused.
    if !may_write(path) {
        return Err(WriteFailure::Denied);
    }
    let temporary = write_temporary(path, bytes, "tmp")?;
    // Not the note that was read any more (saved again, or another file put in its place).
    if let Some(held) = &held {
        if stat_note(path).ok() != Some((held.seen.size, held.seen.modified)) {
            drop_temporary(path, &temporary);
            return Err(WriteFailure::Changed);
        }
    }
    let backup = leftover_name(path, "bak");
    let (target, replacement, aside) = (wide(path.as_os_str()), wide(temporary.as_os_str()), wide(backup.as_os_str()));
    // SAFETY: three NUL-terminated paths that live for the length of the call; no reserved pointers.
    let replaced = unsafe { ReplaceFileW(target.as_ptr(), replacement.as_ptr(), aside.as_ptr(), REPLACEFILE_IGNORE_MERGE_ERRORS, std::ptr::null(), std::ptr::null()) };
    // SAFETY: reads the calling thread's last error, right after the call that set it.
    let code = if replaced != 0 { 0 } else { (unsafe { GetLastError() }) as i32 };
    // Others may write it again (the backup, now, if the swap was made).
    drop(held);
    if replaced != 0 {
        // The note as it was: no longer needed. One that cannot go now is swept later (`walk`).
        let _ = fs::remove_file(&backup);
        return Ok(());
    }
    match code {
        ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 => {
            // The note is under the backup name: back to its own, and the new content goes.
            match move_file(&backup, path, MOVEFILE_WRITE_THROUGH) {
                Ok(()) => {
                    drop_temporary(path, &temporary);
                    Err(WriteFailure::Locked)
                }
                // Not even that: the new content takes the note's name, so that it is not missing.
                Err(back) => match move_file(&temporary, path, MOVEFILE_WRITE_THROUGH) {
                    Ok(()) => {
                        crate::diagnostics::warn("markdown", &format!("a note was written after a failed replace (errors 1177, {back}); its old content is in a hidden backup file beside it"));
                        Ok(())
                    }
                    Err(again) => {
                        crate::diagnostics::error(
                            "markdown",
                            &format!("a note could not be put back after a failed replace (errors 1177, {back}, {again}); its old and its new content are in hidden files beside it"),
                        );
                        Err(WriteFailure::Other(format!("error 1177, then {back} and {again}")))
                    }
                },
            }
        }
        // Both files keep their names.
        ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_UNABLE_TO_REMOVE_REPLACED | ERROR_UNABLE_TO_MOVE_REPLACEMENT | ERROR_USER_MAPPED_FILE => {
            drop_temporary(path, &temporary);
            Err(WriteFailure::Locked)
        }
        ERROR_ACCESS_DENIED => {
            drop_temporary(path, &temporary);
            Err(if may_write(path) { WriteFailure::Locked } else { WriteFailure::Denied })
        }
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => {
            drop_temporary(path, &temporary);
            Err(WriteFailure::Gone)
        }
        code if passes(Some(code), io::ErrorKind::Other) => {
            drop_temporary(path, &temporary);
            Err(WriteFailure::Unreachable)
        }
        // A file system that cannot replace (some network shares): an ordinary
        // move over the note, which is still all at once.
        _ => match move_file(&temporary, path, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) {
            Ok(()) => Ok(()),
            Err(moved) => {
                drop_temporary(path, &temporary);
                match moved {
                    ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => Err(WriteFailure::Locked),
                    ERROR_ACCESS_DENIED if may_write(path) => Err(WriteFailure::Locked),
                    ERROR_ACCESS_DENIED => Err(WriteFailure::Denied),
                    other => Err(WriteFailure::Other(format!("error {code}, then {other}"))),
                }
            }
        },
    }
}

/// Whether the note may be written at all, as the user's account: "access
/// denied" from a swap also comes from a program that holds the note for a
/// moment, which this tells from a lasting refusal. Nothing is written.
fn may_write(path: &Path) -> bool {
    match OpenOptions::new().write(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).open(path) {
        Ok(_) => true,
        Err(error) => error.raw_os_error() != Some(ERROR_ACCESS_DENIED),
    }
}

/// Removes a temporary file that was not swapped in, unless the note is
/// missing: then the temporary file takes its name rather than go.
fn drop_temporary(path: &Path, temporary: &Path) {
    if path.exists() {
        let _ = fs::remove_file(temporary);
    } else if let Err(code) = move_file(temporary, path, MOVEFILE_WRITE_THROUGH) {
        crate::diagnostics::error("markdown", &format!("a note is missing after a failed write and could not be put back (error {code}); its content is in a hidden file beside it"));
    }
}

/// Makes a note that is not there yet, all at once (a temporary file moved
/// to its name, which fails when the name is taken meanwhile). Its folder is
/// made first.
pub fn create_note(path: &Path, bytes: &[u8]) -> Result<(), WriteFailure> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| WriteFailure::Other(format!("{:?}", error.kind())))?;
    }
    if path.exists() {
        return Err(WriteFailure::Exists);
    }
    let temporary = write_temporary(path, bytes, "tmp")?;
    match move_file(&temporary, path, MOVEFILE_WRITE_THROUGH) {
        Ok(()) => Ok(()),
        Err(code) => {
            // Not `drop_temporary`: there is no note to keep here, and making it now would add the task twice.
            let _ = fs::remove_file(&temporary);
            match code {
                ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS => Err(WriteFailure::Exists),
                ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_ACCESS_DENIED => Err(WriteFailure::Locked),
                code if passes(Some(code), io::ErrorKind::Other) => Err(WriteFailure::Unreachable),
                other => Err(WriteFailure::Other(format!("error {other}"))),
            }
        }
    }
}

/// A hidden file of Tickpane's beside the note: `.<name>.tickpane-<12 hex>.<kind>`.
fn leftover_name(path: &Path, kind: &str) -> PathBuf {
    let name = path.file_name().and_then(OsStr::to_str).unwrap_or("note.md");
    let random = uuid::Uuid::new_v4().simple().to_string();
    path.with_file_name(format!(".{name}.tickpane-{}.{kind}", &random[..12]))
}

/// The note a hidden file of Tickpane's belongs to, by its name
/// (`.<name>.tickpane-<12 hex>.tmp` or `.bak`); `None` for any other name.
pub fn leftover_of(file_name: &str) -> Option<&str> {
    let inner = file_name.strip_prefix('.')?;
    let inner = inner.strip_suffix(".tmp").or_else(|| inner.strip_suffix(".bak"))?;
    let (note, tail) = inner.rsplit_once(".tickpane-")?;
    (tail.len() == 12 && tail.bytes().all(|byte| byte.is_ascii_hexdigit()) && is_note_name(note)).then_some(note)
}

/// A hidden file of Tickpane's this old is left from a crash or a failed swap.
pub const LEFTOVER_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Removes the hidden files of Tickpane's that `walk` found left over; returns how many went.
pub fn remove_leftovers(paths: &[PathBuf]) -> usize {
    paths.iter().filter(|path| fs::remove_file(path).is_ok()).count()
}

/// The temporary file beside `path`, written and flushed to the disk.
fn write_temporary(path: &Path, bytes: &[u8], kind: &str) -> Result<PathBuf, WriteFailure> {
    let temporary = leftover_name(path, kind);
    let written = (|| -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    match written {
        Ok(()) => Ok(temporary),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(match error.raw_os_error() {
                Some(ERROR_ACCESS_DENIED) => WriteFailure::ReadOnly,
                _ => WriteFailure::Other(format!("{:?}", error.kind())),
            })
        }
    }
}

/// `MoveFileExW`; the error is the OS error number.
fn move_file(from: &Path, to: &Path, flags: u32) -> Result<(), i32> {
    let (from, to) = (wide(from.as_os_str()), wide(to.as_os_str()));
    // SAFETY: two NUL-terminated paths that live for the length of the call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } != 0 {
        Ok(())
    } else {
        Err(unsafe { GetLastError() } as i32)
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;
    use crate::markdown::testdir::TestDir;

    fn names(walk: &Walk) -> Vec<String> {
        let mut names: Vec<String> = walk.notes.iter().map(|stat| stat.relative.clone()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_walk_finds_notes_and_leaves_out_dot_names_ignored_ones_and_other_files() {
        let dir = TestDir::new("walk");
        dir.write("Inbox.md", "- [ ] a\n");
        dir.write("Upper.MD", "x");
        dir.write("Daily/2026-11-13.md", "x");
        dir.write("Daily/Old/2025-01-01.md", "x");
        dir.write(".hidden.md", "x");
        dir.write(".obsidian/workspace.md", "x");
        dir.write(".stuff/inside.md", "x");
        dir.write("Daily/.note.md.tickpane-0123.tmp", "x");
        dir.write("Archive/old.md", "x");
        dir.write("readme.txt", "x");
        dir.write("md", "x");
        let (ignore, _) = Ignore::new(&["Archive/".to_string(), "**/Old".to_string()]);
        let walk = walk(dir.path(), &ignore).unwrap();
        assert_eq!(names(&walk), ["Daily/2026-11-13.md", "Inbox.md", "Upper.MD"]);
        let inbox = walk.notes.iter().find(|stat| stat.relative == "Inbox.md").unwrap();
        assert_eq!(inbox.size, 8);
        assert!(inbox.modified > 0 && !inbox.online_only);
    }

    #[test]
    fn a_junction_is_never_followed() {
        let dir = TestDir::new("junction");
        dir.write("Vault/Real.md", "- [ ] real\n");
        dir.write("Elsewhere/Outside.md", "- [ ] outside\n");
        let link = dir.path().join("Vault").join("Linked");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(dir.path().join("Elsewhere"))
            .output()
            .is_ok_and(|output| output.status.success());
        if !made {
            eprintln!("NOTE: a junction could not be made here, so this test checked nothing");
            return;
        }
        assert!(link.join("Outside.md").exists(), "the junction leads to the other folder");
        let walk = walk(&dir.path().join("Vault"), &Ignore::default()).unwrap();
        assert_eq!(names(&walk), ["Real.md"]);
        // The junction is removed without touching what it leads to.
        fs::remove_dir(&link).unwrap();
        assert!(dir.path().join("Elsewhere/Outside.md").exists());
    }

    #[test]
    fn a_missing_folder_is_unreachable() {
        let dir = TestDir::new("missing");
        assert!(matches!(walk(&dir.path().join("nope"), &Ignore::default()), Err(WalkError::Unreachable)));
    }

    #[test]
    fn reading_tells_a_locked_note_from_a_gone_or_unreadable_one() {
        let dir = TestDir::new("read");
        let note = dir.write("a.md", "\u{feff}- [ ] a\r\n");
        assert_eq!(read_note(&note).unwrap(), "\u{feff}- [ ] a\r\n");
        assert_eq!(read_note(&dir.path().join("b.md")), Err(ReadFailure::Gone));
        let latin = dir.path().join("latin.md");
        fs::write(&latin, b"- [ ] caf\xe9\n").unwrap();
        assert_eq!(read_note(&latin), Err(ReadFailure::NotUtf8));
        let held = OpenOptions::new().read(true).share_mode(0).open(&note).unwrap();
        assert_eq!(read_note(&note), Err(ReadFailure::Locked));
        drop(held);
        assert!(read_note(&note).is_ok());
    }

    #[test]
    fn a_replace_is_whole_and_a_held_or_read_only_note_stays_as_it_was() {
        let dir = TestDir::new("replace");
        let note = dir.write("a.md", "old\n");
        replace_note(&note, b"new\r\n", None).unwrap();
        assert_eq!(fs::read(&note).unwrap(), b"new\r\n");
        // Held by another program that lets others read it but not change it.
        let held = OpenOptions::new().read(true).share_mode(1).open(&note).unwrap();
        assert_eq!(replace_note(&note, b"newer\n", None), Err(WriteFailure::Locked));
        drop(held);
        assert_eq!(fs::read(&note).unwrap(), b"new\r\n");
        // Read-only.
        let mut permissions = fs::metadata(&note).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&note, permissions.clone()).unwrap();
        assert_eq!(replace_note(&note, b"newer\n", None), Err(WriteFailure::ReadOnly));
        permissions.set_readonly(false);
        fs::set_permissions(&note, permissions).unwrap();
        assert_eq!(fs::read(&note).unwrap(), b"new\r\n");
        // No temporary or backup file is left behind, whatever happened.
        assert_eq!(names_in(dir.path()), ["a.md"]);
        assert_eq!(replace_note(&dir.path().join("gone.md"), b"x", None), Err(WriteFailure::Gone));
    }

    fn names_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_note_read_for_a_change_is_kept_from_other_writers_and_a_save_that_came_meanwhile_is_never_overwritten() {
        let dir = TestDir::new("held");
        let note = dir.write("a.md", "- [ ] a\n");
        // Unchanged since the read: written, and the note's backup goes.
        let (text, held) = read_for_change(&note).unwrap();
        assert_eq!(text, "- [ ] a\n");
        // Meanwhile another program can read the note but not write it.
        assert_eq!(fs::read(&note).unwrap(), b"- [ ] a\n");
        let writer = OpenOptions::new().write(true).open(&note);
        assert_eq!(writer.err().and_then(|error| error.raw_os_error()), Some(ERROR_SHARING_VIOLATION));
        replace_note(&note, b"- [x] a\n", Some(held)).unwrap();
        assert_eq!(fs::read(&note).unwrap(), b"- [x] a\n");
        assert_eq!(names_in(dir.path()), ["a.md"]);

        // Nor can another program put a new file in the note's place meanwhile (a save by rename).
        let (_, held) = read_for_change(&note).unwrap();
        let theirs = dir.write(".their-save", "- [x] a\n- [ ] typed in Obsidian\n");
        assert!(move_file(&theirs, &note, MOVEFILE_REPLACE_EXISTING).is_err());
        fs::remove_file(&theirs).unwrap();
        // What the hold cannot stop (a program that writes only the note's times) the check before the swap sees: nothing is written.
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        let times = OpenOptions::new().access_mode(FILE_WRITE_ATTRIBUTES).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).open(&note).unwrap();
        times.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
        drop(times);
        assert_eq!(replace_note(&note, b"- [ ] a\n", Some(held)), Err(WriteFailure::Changed));
        assert_eq!(fs::read(&note).unwrap(), b"- [x] a\n");
        assert_eq!(names_in(dir.path()), ["a.md"]);

        // Held by another program for writing: locked, nothing read.
        let other = OpenOptions::new().read(true).write(true).open(&note).unwrap();
        assert!(matches!(read_for_change(&note), Err(ReadFailure::Locked)));
        drop(other);
    }

    #[test]
    fn a_note_whose_permissions_deny_writing_is_not_swapped() {
        let dir = TestDir::new("write-denied");
        let note = dir.write("a.md", "- [ ] a\n");
        // Nobody may write its data, as a "Deny write" in its permissions does (reading stays allowed).
        let denied = std::process::Command::new("icacls").arg(&note).args(["/deny", "*S-1-1-0:(WD,AD)"]).output().is_ok_and(|output| output.status.success());
        if !denied {
            eprintln!("NOTE: icacls could not deny writing here, so this test checked nothing");
            return;
        }
        let (_, held) = read_for_change(&note).unwrap();
        let outcome = replace_note(&note, b"- [x] a\n", Some(held));
        let allowed = std::process::Command::new("icacls").arg(&note).args(["/remove:d", "*S-1-1-0"]).output().is_ok_and(|output| output.status.success());
        assert!(allowed, "the test note's permissions were not put back");
        assert_eq!(outcome, Err(WriteFailure::Denied));
        assert_eq!(fs::read(&note).unwrap(), b"- [ ] a\n");
        assert_eq!(names_in(dir.path()), ["a.md"]);
    }

    #[test]
    fn a_note_over_the_limit_is_not_read() {
        let dir = TestDir::new("too-big");
        let note = dir.path().join("big.md");
        let file = fs::File::create(&note).unwrap();
        // A sparse length: nothing is read, so nothing is downloaded or held in memory.
        file.set_len(MAX_NOTE_BYTES + 1).unwrap();
        drop(file);
        assert_eq!(read_note(&note), Err(ReadFailure::TooBig));
        assert!(matches!(read_for_change(&note), Err(ReadFailure::TooBig)));
    }

    #[test]
    fn a_temporary_file_is_never_dropped_while_the_note_is_missing() {
        let dir = TestDir::new("drop-temporary");
        let note = dir.path().join("a.md");
        let temporary = dir.write(".a.md.tickpane-0123456789ab.tmp", "- [ ] the only copy\n");
        drop_temporary(&note, &temporary);
        assert_eq!(fs::read(&note).unwrap(), b"- [ ] the only copy\n");
        assert!(!temporary.exists());
        // With the note there, the temporary file goes.
        let temporary = dir.write(".a.md.tickpane-0123456789ab.tmp", "x");
        drop_temporary(&note, &temporary);
        assert!(!temporary.exists());
        assert_eq!(fs::read(&note).unwrap(), b"- [ ] the only copy\n");
    }

    #[test]
    fn old_hidden_files_of_tickpane_beside_a_note_are_swept_and_no_others() {
        assert_eq!(leftover_of(".Daily.md.tickpane-0123456789ab.tmp"), Some("Daily.md"));
        assert_eq!(leftover_of(".a.b.md.tickpane-abcdef012345.bak"), Some("a.b.md"));
        for name in [".Daily.md.tickpane-0123.tmp", "Daily.md.tickpane-0123456789ab.tmp", ".Daily.md.tickpane-0123456789ag.tmp", ".Daily.txt.tickpane-0123456789ab.tmp", ".obsidian", ".Daily.md.tickpane-0123456789ab.old"] {
            assert_eq!(leftover_of(name), None, "{name}");
        }
        let dir = TestDir::new("leftovers");
        dir.write("Daily.md", "- [ ] a\n");
        let hours_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 60 * 60);
        let aged = |relative: &str| {
            let path = dir.write(relative, "copy");
            fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(hours_ago).unwrap();
            path
        };
        let old_tmp = aged(".Daily.md.tickpane-0123456789ab.tmp");
        let old_bak = aged(".Daily.md.tickpane-abcdef012345.bak");
        // Its note is missing: it may be the only copy, so it stays.
        let orphan = aged(".Gone.md.tickpane-0123456789ab.tmp");
        // Young: a write may be under way.
        let young = dir.write(".Daily.md.tickpane-fedcba987654.tmp", "copy");
        let mut found = walk(dir.path(), &Ignore::default()).unwrap().leftovers;
        found.sort();
        let mut wanted = vec![old_tmp.clone(), old_bak.clone()];
        wanted.sort();
        assert_eq!(found, wanted);
        assert_eq!(remove_leftovers(&found), 2);
        assert!(!old_tmp.exists() && !old_bak.exists() && orphan.exists() && young.exists());
    }

    #[test]
    fn a_new_note_is_made_with_its_folder_and_never_over_one_that_is_there() {
        let dir = TestDir::new("create");
        let note = dir.path().join("Inbox/Tickpane.md");
        create_note(&note, b"- [ ] a\n").unwrap();
        assert_eq!(fs::read(&note).unwrap(), b"- [ ] a\n");
        assert_eq!(create_note(&note, b"other\n"), Err(WriteFailure::Exists));
        assert_eq!(fs::read(&note).unwrap(), b"- [ ] a\n");
    }

    #[test]
    fn note_names_and_paths() {
        assert!(is_note_name("a.md") && is_note_name("B.MD") && is_note_name("é.Md"));
        assert!(!is_note_name(".md") && !is_note_name("a.mdx") && !is_note_name("amd"));
        assert_eq!(note_path(Path::new(r"D:\Vault"), "Daily/x.md"), PathBuf::from(r"D:\Vault\Daily\x.md"));
    }
}
