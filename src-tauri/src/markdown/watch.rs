//! Noticing that a note changed: Windows tells a thread of its own about any
//! change in the notes folder and the folders under it (a file made, removed,
//! renamed, written or resized), and, once the changes have stopped coming
//! for a moment, the thread wakes the engine, which reads what changed. Only
//! the changed notes are read again; a change Tickpane made itself costs one
//! look at the folder.
//!
//! The thread stops when it is dropped, or by itself once no read has asked
//! for it for a while (the notes are not the source in use any more).

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};

/// Changes that come this close together are read together.
const DEBOUNCE: Duration = Duration::from_millis(400);
/// Changes that never stop (a sync client at work) are read at least this often.
const MOST_DEBOUNCE: Duration = Duration::from_secs(3);
/// With no read for this long, the notes are not in use: the watch stops.
pub const IDLE: Duration = Duration::from_secs(3 * 60);
/// How often the thread looks whether it is idle.
const IDLE_CHECK: Duration = Duration::from_secs(20);

pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// A handle the thread may hold: an event or a change notification.
struct Handle(HANDLE);
// SAFETY: Windows handles of events and change notifications may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

pub struct Watch {
    folder: PathBuf,
    stop: Arc<Handle>,
    running: Arc<AtomicBool>,
    /// When a read last asked for the watch (ms since `epoch`).
    used: Arc<AtomicU64>,
    epoch: Instant,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    /// Starts watching `folder` and the folders under it. The error is the OS error's kind.
    pub fn start(folder: &Path, wake: Waker) -> std::io::Result<Watch> {
        Watch::start_with(folder, wake, IDLE)
    }

    pub fn start_with(folder: &Path, wake: Waker, idle: Duration) -> std::io::Result<Watch> {
        let path: Vec<u16> = folder.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        // SAFETY: a NUL-terminated path that lives for the length of the call.
        let change = unsafe { FindFirstChangeNotificationW(path.as_ptr(), 1, what) };
        if change == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: an unnamed manual-reset event, no security attributes.
        let stop = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if stop.is_null() {
            let error = std::io::Error::last_os_error();
            unsafe { FindCloseChangeNotification(change) };
            return Err(error);
        }
        let stop = Arc::new(Handle(stop));
        let change = Handle(change);
        let running = Arc::new(AtomicBool::new(true));
        let used = Arc::new(AtomicU64::new(0));
        let epoch = Instant::now();
        let thread = {
            let (stop, running, used) = (stop.clone(), running.clone(), used.clone());
            std::thread::Builder::new()
                .name("markdown-watch".into())
                .spawn(move || {
                    watch_loop(&change, &stop, &wake, &used, epoch, idle);
                    unsafe { FindCloseChangeNotification(change.0) };
                    running.store(false, Ordering::Release);
                })?
        };
        Ok(Watch { folder: folder.to_path_buf(), stop, running, used, epoch, thread: Some(thread) })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Whether it still watches (it stops by itself when idle).
    pub fn running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// A read asked for it: it is not idle.
    pub fn touch(&self) {
        self.used.store(self.epoch.elapsed().as_millis() as u64, Ordering::Release);
    }
}

fn watch_loop(change: &Handle, stop: &Handle, wake: &Waker, used: &AtomicU64, epoch: Instant, idle: Duration) {
    let handles: [HANDLE; 2] = [stop.0, change.0];
    let wait = |timeout: Duration| -> u32 {
        // SAFETY: two valid handles, for the length of the call.
        unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32) }
    };
    loop {
        match wait(IDLE_CHECK.min(idle)) {
            WAIT_OBJECT_0 => return,
            r if r == WAIT_OBJECT_0 + 1 => {
                if unsafe { FindNextChangeNotification(change.0) } == 0 {
                    return;
                }
                // Further changes within the debounce are the same change.
                let began = Instant::now();
                loop {
                    let left = MOST_DEBOUNCE.saturating_sub(began.elapsed());
                    if left.is_zero() {
                        break;
                    }
                    match wait(DEBOUNCE.min(left)) {
                        WAIT_OBJECT_0 => return,
                        r if r == WAIT_OBJECT_0 + 1 => {
                            if unsafe { FindNextChangeNotification(change.0) } == 0 {
                                return;
                            }
                        }
                        WAIT_TIMEOUT => break,
                        _ => return,
                    }
                }
                wake();
            }
            WAIT_TIMEOUT => {
                let last = Duration::from_millis(used.load(Ordering::Acquire));
                if epoch.elapsed().saturating_sub(last) >= idle {
                    return;
                }
            }
            _ => return,
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { SetEvent(self.stop.0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        unsafe { CloseHandle(self.stop.0) };
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::markdown::testdir::TestDir;

    fn counter() -> (Arc<AtomicUsize>, Waker) {
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        (count, Arc::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }))
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(10), "waited in vain for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn an_edit_in_a_note_wakes_the_engine_once_the_changes_stop() {
        let dir = TestDir::new("watch");
        let note = dir.write("Daily/a.md", "- [ ] a\n");
        let (count, wake) = counter();
        let watch = Watch::start(dir.path(), wake).unwrap();
        watch.touch();
        assert!(watch.running());
        // Several writes in a row come as one wake.
        for round in 0..3 {
            std::fs::write(&note, format!("- [ ] a {round}\n")).unwrap();
        }
        until("the watch to wake the engine", || count.load(Ordering::SeqCst) >= 1);
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        // A new note in a new folder.
        dir.write("New/b.md", "- [ ] b\n");
        until("a new note to wake the engine", || count.load(Ordering::SeqCst) >= 2);
        drop(watch);
        let before = count.load(Ordering::SeqCst);
        std::fs::write(&note, "- [ ] after\n").unwrap();
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(count.load(Ordering::SeqCst), before, "a stopped watch wakes nothing");
    }

    #[test]
    fn a_watch_no_read_asks_for_stops_by_itself() {
        let dir = TestDir::new("watch-idle");
        let (_, wake) = counter();
        let watch = Watch::start_with(dir.path(), wake, Duration::from_millis(200)).unwrap();
        until("the idle watch to stop", || !watch.running());
    }

    #[test]
    fn a_folder_that_is_not_there_cannot_be_watched() {
        let dir = TestDir::new("watch-missing");
        let (_, wake) = counter();
        assert!(Watch::start(&dir.path().join("nope"), wake).is_err());
    }
}
