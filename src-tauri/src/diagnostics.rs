//! A local log for finding out what went wrong, without telemetry: nothing
//! leaves the PC unless the user copies it (Settings → Copy diagnostics).
//!
//! It records ids, kinds of errors and timings. Never a token, a secret, an
//! authorization code, a task's name or description: callers pass only ids,
//! kinds and numbers, and `scrub` takes out anything that looks like a secret
//! and the user's own folder besides, as a second line of defence.
//!
//! The log is `tickpane.log` in the `logs` folder of the app's local data
//! folder (a test run's is in its `mock` folder), at most `MAX_BYTES`, then
//! renamed to `tickpane.1.log` and so on; `KEPT` files are kept in all. The
//! most recent warnings and errors are also kept in memory for the report.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = "tickpane.log";
/// One file grows to this size before the next one is begun.
const MAX_BYTES: u64 = 256 * 1024;
/// `tickpane.log`, `tickpane.1.log`, `tickpane.2.log`.
const KEPT: usize = 3;
/// Warnings and errors kept in memory for the diagnostics report.
const RECENT: usize = 40;
/// A run of this many letters, digits and token punctuation is taken for a
/// secret: Todoist's tokens are 40 characters, Notion's and Google's longer.
/// Ids the log names (Todoist's, Google's, a Notion id with its dashes) are shorter.
const SECRET_RUN: usize = 32;
/// One line is cut to this many characters.
const MAX_LINE: usize = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    fn word(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

struct Log {
    folder: PathBuf,
    /// The user's own folder, replaced by `%USERPROFILE%` in every line.
    profile: Option<String>,
    recent: VecDeque<String>,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// Starts the log in `folder`, which is made if need be. Until then, and if
/// it cannot be made, lines are only kept in memory.
pub fn init(folder: &Path) {
    if let Err(error) = fs::create_dir_all(folder) {
        eprintln!("diagnostics: could not make the log folder ({error})");
    }
    let profile = std::env::var("USERPROFILE").ok().filter(|path| path.len() > 3);
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    let recent = log.take().map(|earlier| earlier.recent).unwrap_or_default();
    *log = Some(Log { folder: folder.to_path_buf(), profile, recent });
}

/// Where the log is, once `init` has run.
pub fn folder() -> Option<PathBuf> {
    LOG.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|log| log.folder.clone())
}

/// Writes one line: the time (UTC), the level, the area ("sync", "queue",
/// "calendar", …) and the message, which names ids, kinds and timings only.
pub fn log(level: Level, area: &str, message: &str) {
    let mut guard = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    let profile = guard.as_ref().and_then(|log| log.profile.clone());
    let line = format!("{} {} {area}: {}", timestamp(now_ms()), level.word(), scrub(message, profile.as_deref()));
    let line: String = line.chars().take(MAX_LINE).collect();
    if cfg!(debug_assertions) {
        eprintln!("log: {line}");
    }
    let Some(log) = guard.as_mut() else {
        return;
    };
    if level != Level::Info {
        if log.recent.len() == RECENT {
            log.recent.pop_front();
        }
        log.recent.push_back(line.clone());
    }
    if let Err(error) = append(&log.folder, &line) {
        // Said once per failure on the console; the log itself cannot say it.
        eprintln!("diagnostics: could not write the log ({error})");
    }
}

pub fn info(area: &str, message: &str) {
    log(Level::Info, area, message);
}

pub fn warn(area: &str, message: &str) {
    log(Level::Warn, area, message);
}

pub fn error(area: &str, message: &str) {
    log(Level::Error, area, message);
}

/// The latest warnings and errors, oldest first.
pub fn recent() -> Vec<String> {
    LOG.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|log| log.recent.iter().cloned().collect()).unwrap_or_default()
}

fn append(folder: &Path, line: &str) -> std::io::Result<()> {
    let path = folder.join(FILE);
    if fs::metadata(&path).is_ok_and(|meta| meta.len() >= MAX_BYTES) {
        rotate(folder)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    writeln!(file, "{line}")
}

/// `tickpane.log` becomes `tickpane.1.log`, that one `tickpane.2.log`, and the oldest goes.
fn rotate(folder: &Path) -> std::io::Result<()> {
    let name = |index: usize| if index == 0 { folder.join(FILE) } else { folder.join(format!("tickpane.{index}.log")) };
    let oldest = name(KEPT - 1);
    if oldest.exists() {
        fs::remove_file(&oldest)?;
    }
    for index in (0..KEPT - 1).rev() {
        let from = name(index);
        if from.exists() {
            fs::rename(&from, name(index + 1))?;
        }
    }
    Ok(())
}

/// Takes out of a line what must never be in the log: long runs that look
/// like tokens or secrets become `[…]`, and the user's folder `%USERPROFILE%`.
pub fn scrub(text: &str, profile: Option<&str>) -> String {
    let text = match profile {
        Some(profile) => replace_ignoring_case(text, profile, "%USERPROFILE%"),
        None => text.to_string(),
    };
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.chars().count() >= SECRET_RUN && !is_id(run) {
            out.push_str("[…]");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '+' | '=' | '~') {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            // Line breaks would let one entry look like several.
            out.push(if c == '\n' || c == '\r' { ' ' } else { c });
        }
    }
    flush(&mut run, &mut out);
    out
}

/// An id the log may name although it is long: a UUID (a change's id, a
/// Notion page's) or a Notion id written without its dashes. No token of the
/// services has either shape: Todoist's are 40 hex digits, Notion's and
/// Google's carry a prefix and other characters.
fn is_id(run: &str) -> bool {
    let hex = |part: &str| part.chars().all(|c| c.is_ascii_hexdigit());
    let parts: Vec<&str> = run.split('-').collect();
    let uuid = parts.len() == 5 && parts.iter().map(|part| part.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|part| hex(part));
    uuid || (run.len() == 32 && hex(run))
}

fn replace_ignoring_case(text: &str, what: &str, with: &str) -> String {
    let (lower_text, lower_what) = (text.to_lowercase(), what.to_lowercase());
    // Lower-casing can change lengths outside ASCII; then the text is left as it is.
    if lower_text.len() != text.len() || lower_what.is_empty() {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = 0;
    while let Some(found) = lower_text[rest..].find(&lower_what) {
        let start = rest + found;
        out.push_str(&text[rest..start]);
        out.push_str(with);
        rest = start + lower_what.len();
    }
    out.push_str(&text[rest..]);
    out
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

/// `2026-11-12T18:40:01.123Z` for Unix milliseconds.
pub fn timestamp(ms: u64) -> String {
    let (days, in_day) = ((ms / 86_400_000) as i64, ms % 86_400_000);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (hours, minutes, seconds, millis) = (in_day / 3_600_000, in_day / 60_000 % 60, in_day / 1000 % 60, in_day % 1000);
    format!("{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}.{millis:03}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_the_user_s_folder_never_reach_a_line() {
        // Shaped like a Todoist token (40 hex digits), made here so that no such string is in the source.
        let made_up = "0123456789abcdef".repeat(3);
        let todoist = &made_up[..40];
        let line = format!("connect failed token={todoist} at C:\\Users\\Someone\\AppData\\Local\\x");
        let scrubbed = scrub(&line, Some(r"C:\Users\Someone"));
        assert!(!scrubbed.contains(todoist), "{scrubbed}");
        assert!(!scrubbed.contains("Someone"), "{scrubbed}");
        assert!(scrubbed.contains("%USERPROFILE%\\AppData"), "{scrubbed}");
        for secret in ["ntn_1234567890abcdefghijklmnopqrstuvwxyzABCD", "1//0gAbCdEfGhIjKlMnOpQrStUvWxYz0123456789", "GOCSPX-abcdefghijklmnopqrstuvwxyz12", "ya29.a0AfH6SMBabcdefghijklmnopqrstuvwxyz"] {
            assert!(!scrub(&format!("x {secret} y"), None).contains(secret), "{secret}");
        }
        // Ids the log names stay readable.
        let ids = "task 6X7fGh2Jk9 change 1c2b4a6e-0000-4a5b-9c8d-123456789abc page 1c2b4a6e00004a5b9c8d123456789abc list MDk3NjU0MzIxMDk4NzY1NDMy";
        assert_eq!(scrub(ids, None), ids);
        assert_eq!(scrub("one\ntwo\r\nthree", None), "one two  three");
    }

    #[test]
    fn the_time_is_written_in_utc() {
        assert_eq!(timestamp(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(timestamp(1_794_503_933_190), "2026-11-12T17:18:53.190Z");
        assert_eq!(timestamp(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn the_log_is_capped_and_rotated() {
        let folder = std::env::temp_dir().join(format!("tickpane-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let line = "x".repeat(1000);
        for _ in 0..(3 * MAX_BYTES as usize / 1000 + 10) {
            append(&folder, &line).unwrap();
        }
        let mut names: Vec<String> = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["tickpane.1.log", "tickpane.2.log", "tickpane.log"]);
        for name in &names {
            assert!(fs::metadata(folder.join(name)).unwrap().len() <= MAX_BYTES + 1001, "{name}");
        }
        let _ = fs::remove_dir_all(&folder);
    }
}
