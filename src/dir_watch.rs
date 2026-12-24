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
    active: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    stop_fd: Option<std::sync::Arc<std::os::fd::OwnedFd>>,
}

impl DirWatcher {
    pub fn start(path: &Path, context: &egui::Context) -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            use std::{
                ffi::CString,
                os::{
                    fd::{AsRawFd, FromRawFd, OwnedFd},
                    unix::ffi::OsStrExt,
                },
            };

            let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
            let watch_path = path.to_path_buf();
            let network = is_network_mount(path);
            let stop = Arc::new(AtomicBool::new(false));
            let thread_stop = Arc::clone(&stop);
            let active = Arc::new(AtomicBool::new(false));
            let thread_active = Arc::clone(&active);
            let event_fd_raw = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
            let stop_fd = (event_fd_raw >= 0).then(|| {
                // SAFETY: eventfd returned a valid owned file descriptor.
                Arc::new(unsafe { OwnedFd::from_raw_fd(event_fd_raw) })
            });
            let thread_stop_fd = stop_fd.clone();
            let context = context.clone();
            let (sender, events) = mpsc::sync_channel(1);
            std::thread::spawn(move || {
                let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
                if fd < 0 {
                    return;
                }
                // SAFETY: inotify_init1 returned a valid owned file descriptor.
                let descriptor = unsafe { OwnedFd::from_raw_fd(fd) };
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
                thread_active.store(true, Ordering::Relaxed);
                let mut buffer = [0u8; 8192];
                let mut pending_since: Option<Instant> = None;
                let mut last_sig = network.then(|| dir_signature(&watch_path)).flatten();
                let mut last_check = Instant::now();
                let mut watch_valid = true;
                while watch_valid && !thread_stop.load(Ordering::Relaxed) {
                    let timeout_ms = if pending_since.is_some() {
                        50
                    } else if network {
                        2000
                    } else if thread_stop_fd.is_some() {
                        -1
                    } else {
                        250
                    };
                    let mut pollfds = [
                        libc::pollfd {
                            fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: thread_stop_fd.as_ref().map_or(-1, |f| f.as_raw_fd()),
                            events: libc::POLLIN,
                            revents: 0,
                        },
                    ];
                    let nfds = if thread_stop_fd.is_some() { 2 } else { 1 };
                    let ready = unsafe { libc::poll(pollfds.as_mut_ptr(), nfds, timeout_ms) };
                    if ready > 0 && nfds == 2 && pollfds[1].revents & libc::POLLIN != 0 {
                        break;
                    }
                    if ready > 0 && pollfds[0].revents & libc::POLLIN != 0 {
                        let length =
                            unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                        if length > 0 {
                            if pending_since.is_none() {
                                pending_since = Some(Instant::now());
                            }
                            if contains_ignored(&buffer[..length as usize], watch_id) {
                                thread_active.store(false, Ordering::Relaxed);
                                watch_valid = false;
                            }
                        }
                    }
                    if let Some(since) = pending_since
                        && since.elapsed() >= DEBOUNCE
                    {
                        pending_since = None;
                        let _ = sender.try_send(());
                        context.request_repaint();
                    }
                    if network && last_check.elapsed() >= Duration::from_secs(2) {
                        last_check = Instant::now();
                        let sig = dir_signature(&watch_path);
                        if sig != last_sig {
                            last_sig = sig;
                            let _ = sender.try_send(());
                            context.request_repaint();
                        }
                    }
                }
                thread_active.store(false, Ordering::Relaxed);
                unsafe {
                    libc::inotify_rm_watch(fd, watch_id);
                }
                drop(descriptor);
            });
            Some(Self {
                path: path.to_path_buf(),
                events,
                stop,
                active,
                stop_fd,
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

    pub fn is_watching(&self, path: &Path) -> bool {
        self.path == path && self.active.load(Ordering::Relaxed)
    }

    pub fn take_changed(&self) -> bool {
        let mut changed = false;
        while self.events.try_recv().is_ok() {
            changed = true;
        }
        changed
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn is_network_mount(path: &Path) -> bool {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: c_path is NUL-terminated and stat points to valid writable memory.
    if unsafe { libc::statfs(c_path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: statfs succeeded and initialized `stat`.
    let fs_type = unsafe { stat.assume_init().f_type } as u64;
    matches!(fs_type, 0xfe53_4d42 | 0xff53_4d42 | 0x6969 | 0x6573_5546)
}

#[cfg(target_os = "linux")]
fn dir_signature(path: &Path) -> Option<(Option<std::time::SystemTime>, usize)> {
    let modified = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
    let count = std::fs::read_dir(path).ok()?.count();
    Some((modified, count))
}

#[cfg(target_os = "linux")]
fn contains_ignored(buffer: &[u8], watch_id: i32) -> bool {
    let header = std::mem::size_of::<libc::inotify_event>();
    let mut offset = 0;
    while let Some(bytes) = buffer.get(offset..offset + header) {
        // SAFETY: bounds checked; read_unaligned handles arbitrary buffer alignment.
        let event = unsafe {
            bytes
                .as_ptr()
                .cast::<libc::inotify_event>()
                .read_unaligned()
        };
        let end = offset
            .saturating_add(header)
            .saturating_add(event.len as usize);
        if end > buffer.len() {
            break;
        }
        if event.wd == watch_id && event.mask & libc::IN_IGNORED != 0 {
            return true;
        }
        offset = end;
    }
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn is_network_mount(_path: &Path) -> bool {
    false
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Relaxed);
        self.stop.store(true, Ordering::Relaxed);
        #[cfg(target_os = "linux")]
        if let Some(fd) = self.stop_fd.as_ref() {
            use std::os::fd::AsRawFd;
            let one: u64 = 1;
            let bytes = one.to_ne_bytes();
            // SAFETY: bytes is an initialized 8-byte buffer and fd is a valid eventfd.
            unsafe {
                libc::write(fd.as_raw_fd(), bytes.as_ptr().cast(), bytes.len());
            }
        }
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
        let watch_ready = Instant::now() + Duration::from_secs(2);
        while !watcher.is_watching(&dir) && Instant::now() < watch_ready {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(watcher.is_watching(&dir));
        assert!(!watcher.is_watching(Path::new("/")));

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

    #[test]
    fn drop_wakes_local_watcher_immediately() {
        let dir =
            std::env::temp_dir().join(format!("ricefield-dir-watch-drop-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let watcher = DirWatcher::start(&dir, &ctx).expect("inotify watcher starts");
        let ready = Instant::now() + Duration::from_secs(2);
        while !watcher.is_watching(&dir) && Instant::now() < ready {
            std::thread::sleep(Duration::from_millis(5));
        }
        let active_flag = Arc::clone(&watcher.active);
        let started = Instant::now();
        drop(watcher);
        assert!(started.elapsed() < Duration::from_millis(150));
        let deadline = Instant::now() + Duration::from_millis(250);
        while active_flag.load(Ordering::Relaxed) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!active_flag.load(Ordering::Relaxed));
        let _ = fs::remove_dir_all(&dir);
    }
}
