//! Lightweight native Windows directory watcher (`FindFirstChangeNotificationW`).
//!
//! Event-driven with zero idle CPU usage and a short debounce window so burst
//! writes (e.g. batch copies or image generation) coalesce cleanly into a single
//! UI refresh. Non-Windows platforms compile as a harmless no-op.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

/// Watches a single directory for file/folder additions, removals, or renames
/// and wakes the `egui` event loop when changes occur.
pub struct DirWatcher {
    ctx: egui::Context,
    watched_path: Option<PathBuf>,
    dirty: Arc<AtomicBool>,
    #[cfg(windows)]
    stop_event: Option<usize>,
    worker: Option<thread::JoinHandle<()>>,
}

impl DirWatcher {
    /// Creates an idle watcher bound to `ctx`.
    pub fn new(ctx: egui::Context) -> Self {
        Self {
            ctx,
            watched_path: None,
            dirty: Arc::new(AtomicBool::new(false)),
            #[cfg(windows)]
            stop_event: None,
            worker: None,
        }
    }

    /// Updates the watched directory. Calling with the same path is a cheap no-op.
    pub fn set_path(&mut self, path: Option<&Path>) {
        let same = match (self.watched_path.as_deref(), path) {
            (None, None) => true,
            (Some(a), Some(b)) => a
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.to_string_lossy()),
            _ => false,
        };
        if same {
            return;
        }

        self.stop_worker();
        self.dirty.store(false, Ordering::Release);
        let owned = path.map(Path::to_path_buf);
        self.watched_path = owned.clone();

        if let Some(dir) = owned.filter(|p| p.is_dir()) {
            self.start_worker(dir);
        }
    }

    /// Returns `true` once if the watched directory has changed since the last check.
    pub fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::AcqRel)
    }

    #[cfg(windows)]
    fn start_worker(&mut self, dir: PathBuf) {
        use windows::Win32::System::Threading::CreateEventW;

        let Ok(event_handle) = (unsafe { CreateEventW(None, true, false, None) }) else {
            return;
        };
        let stop_raw = event_handle.0 as usize;
        self.stop_event = Some(stop_raw);

        let dirty = Arc::clone(&self.dirty);
        let ctx = self.ctx.clone();

        let handle = thread::Builder::new()
            .name("dir-watcher".to_string())
            .spawn(move || watch_loop_windows(dir, stop_raw, dirty, ctx))
            .ok();

        if handle.is_some() {
            self.worker = handle;
        } else {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(event_handle);
            }
            self.stop_event = None;
        }
    }

    #[cfg(not(windows))]
    fn start_worker(&mut self, _dir: PathBuf) {}

    #[cfg(windows)]
    fn stop_worker(&mut self) {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::Threading::SetEvent;

        if let Some(stop_raw) = self.stop_event {
            unsafe {
                let _ = SetEvent(HANDLE(stop_raw as *mut std::ffi::c_void));
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(stop_raw) = self.stop_event.take() {
            unsafe {
                let _ = CloseHandle(HANDLE(stop_raw as *mut std::ffi::c_void));
            }
        }
    }

    #[cfg(not(windows))]
    fn stop_worker(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

#[cfg(windows)]
fn watch_loop_windows(
    dir: PathBuf,
    stop_raw: usize,
    dirty: Arc<AtomicBool>,
    ctx: egui::Context,
) {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    };
    use windows::Win32::System::Threading::{WaitForMultipleObjects, INFINITE};

    const DEBOUNCE_MS: u32 = 160;
    let stop_handle = HANDLE(stop_raw as *mut std::ffi::c_void);
    let path_h = HSTRING::from(dir.as_os_str());
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME;

    let Ok(change_handle) =
        (unsafe { FindFirstChangeNotificationW(PCWSTR(path_h.as_ptr()), false, filter) })
    else {
        return;
    };

    let handles = [stop_handle, change_handle];

    loop {
        let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if wait == WAIT_OBJECT_0 {
            break;
        }
        if wait == windows::Win32::Foundation::WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
            if unsafe { FindNextChangeNotification(change_handle) }.is_err() {
                dirty.store(true, Ordering::Release);
                ctx.request_repaint();
                break;
            }

            // Coalesce burst events (e.g. multi-file copy or temp-file rename)
            // while remaining immediately interruptible by `stop_handle`.
            loop {
                let debounce = unsafe { WaitForMultipleObjects(&handles, false, DEBOUNCE_MS) };
                if debounce == WAIT_OBJECT_0 {
                    unsafe {
                        let _ = FindCloseChangeNotification(change_handle);
                    }
                    return;
                }
                if debounce == WAIT_TIMEOUT {
                    break;
                }
                if debounce == windows::Win32::Foundation::WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                    if unsafe { FindNextChangeNotification(change_handle) }.is_err() {
                        break;
                    }
                } else {
                    break;
                }
            }

            dirty.store(true, Ordering::Release);
            ctx.request_repaint();
        } else {
            break;
        }
    }

    unsafe {
        let _ = FindCloseChangeNotification(change_handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn detects_newly_added_file_in_watched_directory() {
        let unique = format!(
            "xivaview_watch_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let ctx = egui::Context::default();
        let mut watcher = DirWatcher::new(ctx);
        watcher.set_path(Some(dir.as_path()));

        // Give the watcher thread a moment to arm FindFirstChangeNotificationW.
        thread::sleep(Duration::from_millis(80));
        assert!(!watcher.take_dirty());

        let file_path = dir.join("added_sample.png");
        std::fs::write(&file_path, b"dummy").expect("write file");

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut detected = false;
        while Instant::now() < deadline {
            if watcher.take_dirty() {
                detected = true;
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }

        watcher.set_path(None);
        let _ = std::fs::remove_dir_all(&dir);

        assert!(detected, "DirWatcher should detect newly created files");
    }
}
