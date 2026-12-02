//! Lightweight Linux inotify directory watcher for live folder auto-refresh.
//!
//! Runs on a single background thread per watched directory, debouncing rapid
//! filesystem bursts so external tools (terminals, downloads, editors) update
//! the open folder automatically without blocking the egui render thread.

use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

const DEBOUNCE: Duration = Duration::from_millis(160);

pub struct DirWatcher {
    path: PathBuf,
    events: Receiver<()>,
    stop: Arc<AtomicBool>,
}

impl DirWatcher {
    pub fn start(path: &Path, context: &egui::Context) -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            use std::{
                ffi::CString,
                os::{fd::FromRawFd, unix::ffi::OsStrExt},
            };

            let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
            let stop = Arc::new(AtomicBool::new(false));
            let thread_stop = Arc::clone(&stop);
            let context = context.clone();
            let (sender, events) = mpsc::sync_channel(1);
            std::thread::spawn(move || {
                let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
                if fd < 0 {
                    return;
                }
                // SAFETY: inotify_init1 returned a valid owned file descriptor.
                let descriptor = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
                let mask = libc::IN_CREATE
                    | libc::IN_DELETE
                    | libc::IN_MOVED_FROM
                    | libc::IN_MOVED_TO
                    | libc::IN_CLOSE_WRITE
                    | libc::IN_ATTRIB
                    | libc::IN_DELETE_SELF
                    | libc::IN_MOVE_SELF;
                let watch_id = unsafe { libc::inotify_add_watch(fd, c_path.as_ptr(), mask) };
                if watch_id < 0 {
                    drop(descriptor);
                    return;
                }
                let mut buffer = [0u8; 8192];
                let mut pending_since: Option<Instant> = None;
                while !thread_stop.load(Ordering::Relaxed) {
                    let timeout_ms = if pending_since.is_some() { 50 } else { 250 };
                    let mut pollfd = libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    let ready = unsafe { libc::poll(&mut pollfd, 1, timeout_ms) };
                    if ready > 0 {
                        let length =
                            unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                        if length > 0 && pending_since.is_none() {
                            pending_since = Some(Instant::now());
                        }
                    }
                    if let Some(since) = pending_since
                        && since.elapsed() >= DEBOUNCE
                    {
                        pending_since = None;
                        let _ = sender.try_send(());
                        context.request_repaint();
                    }
                }
                unsafe {
                    libc::inotify_rm_watch(fd, watch_id);
                }
                drop(descriptor);
            });
            Some(Self {
                path: path.to_path_buf(),
                events,
                stop,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (path, context);
            None
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn take_changed(&self) -> bool {
        let mut changed = false;
        while self.events.try_recv().is_ok() {
            changed = true;
        }
        changed
    }
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn detects_external_file_creation_in_watched_directory() {
        let dir =
            std::env::temp_dir().join(format!("ricefield-dir-watch-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let watcher = DirWatcher::start(&dir, &ctx).expect("inotify watcher starts");
        assert_eq!(watcher.path(), dir.as_path());

        std::thread::sleep(Duration::from_millis(60));
        fs::write(dir.join("external.txt"), b"hello").unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut notified = false;
        while Instant::now() < deadline {
            if watcher.take_changed() {
                notified = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        drop(watcher);
        let _ = fs::remove_dir_all(&dir);
        assert!(
            notified,
            "expected inotify notification on external file creation"
        );
    }
}
