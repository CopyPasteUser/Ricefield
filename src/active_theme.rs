//! RiceBowl live theme protocol (`active-theme.toml` v1) with 0-idle-wakeup watcher.
//!
//! Reads `$XDG_CONFIG_HOME/ricebowl/active-theme.toml` strictly (owner-private,
//! regular file, no symlinks, bounded to 8 KiB) and watches both the theme file
//! and `recipes/.active-recipe` using Linux `inotify` + `eventfd` (`poll(-1)`).

use eframe::egui;
use serde::Deserialize;
use std::{
    env,
    ffi::CString,
    fs,
    io::Read,
    os::{
        fd::FromRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

pub const FORMAT_VERSION: u32 = 1;
const MAX_BYTES: u64 = 8192;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct CustomPalette {
    pub surface: String,
    pub surface_alt: String,
    pub canvas: String,
    pub text: String,
    pub subtle: String,
    pub accent: String,
    pub accent_text: String,
    pub border: String,
    pub error: String,
    pub corner_radius: u8,
    pub border_width: u8,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct ActiveTheme {
    pub format_version: u32,
    pub recipe_id: String,
    pub name: String,
    pub base_theme: String,
    pub color_mode: String,
    pub use_custom_palette: bool,
    pub palette: CustomPalette,
}

/// Parse a strict `#RRGGBB` hex color string.
pub fn parse_hex_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

pub fn path_from(get_var: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let base = get_var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            get_var("HOME")
                .filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })?;
    Some(base.join("ricebowl/active-theme.toml"))
}

pub fn path() -> Option<PathBuf> {
    path_from(|k| env::var(k).ok())
}

pub fn validate(theme: &ActiveTheme) -> bool {
    if theme.format_version != FORMAT_VERSION {
        return false;
    }
    if !matches!(
        theme.base_theme.as_str(),
        "windows10" | "xp-luna" | "macos" | "phantom"
    ) {
        return false;
    }
    if !matches!(theme.color_mode.as_str(), "dark" | "light") {
        return false;
    }
    let p = &theme.palette;
    [
        &p.surface,
        &p.surface_alt,
        &p.canvas,
        &p.text,
        &p.subtle,
        &p.accent,
        &p.accent_text,
        &p.border,
        &p.error,
    ]
    .iter()
    .all(|c| parse_hex_color(c).is_some())
        && p.corner_radius <= 16
        && (1..=3).contains(&p.border_width)
}

pub fn load_from(file_path: &Path) -> Option<ActiveTheme> {
    let meta = fs::symlink_metadata(file_path).ok()?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    if !meta.file_type().is_file()
        || meta.uid() != euid
        || meta.mode() & 0o077 != 0
        || meta.len() > MAX_BYTES
    {
        return None;
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file_path)
        .ok()?;
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAX_BYTES {
        return None;
    }
    let parsed: ActiveTheme = toml::from_str(&text).ok()?;
    validate(&parsed).then_some(parsed)
}

pub fn load() -> Option<ActiveTheme> {
    load_from(&path()?)
}

/// Zero-idle-wakeup watcher for `active-theme.toml` and `recipes/.active-recipe`.
pub struct Watcher {
    changed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    wake_fd: i32,
    handle: Option<JoinHandle<()>>,
}

impl Watcher {
    pub fn start(ctx: egui::Context) -> Option<Self> {
        let theme_path = path()?;
        let watch_dir = theme_path.parent()?.to_path_buf();
        let recipes_dir = watch_dir.join("recipes");
        let efd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if efd < 0 {
            return None;
        }
        let changed = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let c_flag = Arc::clone(&changed);
        let s_flag = Arc::clone(&stop);

        let handle = std::thread::Builder::new()
            .name("rice-theme-watch".into())
            .spawn(move || {
                let ifd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
                if ifd < 0 {
                    return;
                }
                // SAFETY: ifd is owned solely by this thread.
                let _ifd_guard = unsafe { std::os::fd::OwnedFd::from_raw_fd(ifd) };
                let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE;
                let mut targets: Vec<(CString, Vec<u8>)> = Vec::new();
                if let Ok(p) = CString::new(watch_dir.as_os_str().as_bytes()) {
                    targets.push((p, b"active-theme.toml".to_vec()));
                }
                if let Ok(p) = CString::new(recipes_dir.as_os_str().as_bytes()) {
                    targets.push((p, b".active-recipe".to_vec()));
                }
                let mut wds: Vec<(i32, Vec<u8>)> = Vec::new();
                for (dir, fname) in &targets {
                    let wd = unsafe { libc::inotify_add_watch(ifd, dir.as_ptr(), mask) };
                    if wd >= 0 {
                        wds.push((wd, fname.clone()));
                    }
                }
                if wds.is_empty() {
                    return;
                }
                let mut buf = [0u8; 4096];
                while !s_flag.load(Ordering::Relaxed) {
                    let mut fds = [
                        libc::pollfd {
                            fd: ifd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: efd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                    ];
                    let ret = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
                    if ret <= 0 || s_flag.load(Ordering::Relaxed) {
                        continue;
                    }
                    if fds[1].revents & libc::POLLIN != 0 {
                        break;
                    }
                    if fds[0].revents & libc::POLLIN != 0 {
                        let n = unsafe { libc::read(ifd, buf.as_mut_ptr().cast(), buf.len()) };
                        if n > 0 && matches_any(&buf[..n as usize], &wds) {
                            c_flag.store(true, Ordering::Release);
                            ctx.request_repaint();
                        }
                    }
                }
            })
            .ok()?;

        Some(Self {
            changed,
            stop,
            wake_fd: efd,
            handle: Some(handle),
        })
    }

    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let one: u64 = 1;
        unsafe {
            let _ = libc::write(self.wake_fd, (&one as *const u64).cast(), 8);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        unsafe {
            let _ = libc::close(self.wake_fd);
        }
    }
}

fn matches_any(buffer: &[u8], wds: &[(i32, Vec<u8>)]) -> bool {
    let hdr = std::mem::size_of::<libc::inotify_event>();
    let mut off = 0;
    while let Some(slice) = buffer.get(off..off + hdr) {
        // SAFETY: slice length is checked and read_unaligned allows any alignment.
        let ev = unsafe { slice.as_ptr().cast::<libc::inotify_event>().read_unaligned() };
        let end = off.saturating_add(hdr).saturating_add(ev.len as usize);
        if end > buffer.len() {
            break;
        }
        let name = buffer[off + hdr..end].split(|b| *b == 0).next();
        if wds
            .iter()
            .any(|(wd, target)| *wd == ev.wd && name == Some(target.as_slice()))
        {
            return true;
        }
        off = end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn sample_toml(custom: bool) -> String {
        format!(
            r##"format_version = 1
recipe_id = "cyber-mint"
name = "Cyber Mint"
base_theme = "windows10"
color_mode = "dark"
use_custom_palette = {custom}

[palette]
surface = "#101820"
surface_alt = "#222c35"
canvas = "#0c1218"
text = "#e6f7f2"
subtle = "#89a39f"
accent = "#00d4a0"
accent_text = "#0a0a0c"
border = "#3d4e55"
error = "#ff453a"
corner_radius = 4
border_width = 1
"##
        )
    }

    #[test]
    fn loads_valid_private_file_and_rejects_unsafe() {
        let dir = env::temp_dir().join(format!("rice-active-theme-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("active-theme.toml");
        fs::write(&file, sample_toml(true)).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();

        let loaded = load_from(&file).unwrap();
        assert_eq!(loaded.recipe_id, "cyber-mint");
        assert!(loaded.use_custom_palette);
        assert_eq!(parse_hex_color(&loaded.palette.accent), Some([0, 212, 160]));

        // Group-readable rejected.
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(load_from(&file).is_none());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();

        // Symlink rejected.
        let link = dir.join("link.toml");
        symlink(&file, &link).unwrap();
        assert!(load_from(&link).is_none());

        // Oversize rejected.
        let big = dir.join("big.toml");
        fs::write(&big, "#".repeat(MAX_BYTES as usize + 8)).unwrap();
        fs::set_permissions(&big, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(load_from(&big).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_drops_cleanly_without_hang() {
        let w = Watcher::start(egui::Context::default());
        drop(w);
    }
}
