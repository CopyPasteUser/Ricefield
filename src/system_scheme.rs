//! Desktop dark/light preference, shared with the RiceBowl rice that is running.
//!
//! Source of truth is the XDG Desktop Portal `org.freedesktop.appearance color-scheme`
//! (`1` = dark, `2` = light, `0` = no preference, treated as light). It is read once at
//! start with a bounded timeout. Changes arrive event-driven from a `gdbus monitor` child
//! (no polling) and are forwarded over a channel plus `Context::request_repaint`.
//! Fallbacks when the portal is unavailable: gsettings
//! `org.gnome.desktop.interface color-scheme`, then `GTK_THEME` ending in `:dark`.
//! An explicit `RICEBOWL_COLOR_SCHEME` (never exported by RiceBowl) overrides everything.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const QUERY_TIMEOUT: Duration = Duration::from_millis(1500);

/// `uint32` portal value to "is dark". `0` and `2` are light; unknown values say nothing.
pub fn portal_value_is_dark(value: u32) -> Option<bool> {
    match value {
        0 | 2 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Parses `(<<uint32 1>>,)` (Settings.Read), `<uint32 1>` and monitor lines. For
/// `SettingChanged` lines the namespace and key must be the colour scheme.
pub fn parse_portal_text(text: &str) -> Option<bool> {
    let text = text.trim();
    if text.contains("SettingChanged")
        && !(text.contains("org.freedesktop.appearance") && text.contains("color-scheme"))
    {
        return None;
    }
    let tail = &text[text.find("uint32")? + "uint32".len()..];
    let digits: String = tail
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    portal_value_is_dark(digits.parse().ok()?)
}

/// gsettings value such as `'prefer-dark'` (quotes optional).
pub fn parse_scheme_name(value: &str) -> Option<bool> {
    match value.trim().trim_matches('\'').trim_matches('"') {
        "prefer-dark" | "dark" => Some(true),
        "prefer-light" | "light" | "default" => Some(false),
        _ => None,
    }
}

pub fn gtk_theme_is_dark(theme: &str) -> Option<bool> {
    let lower = theme.trim().to_ascii_lowercase();
    (lower.ends_with(":dark") || lower.ends_with("-dark")).then_some(true)
}

fn run_bounded(program: &str, args: &[&str]) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stdout.read_to_string(&mut out);
        out
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = reader.join().ok()?;
                return status.success().then_some(out);
            }
            Ok(None) if start.elapsed() < QUERY_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn query_portal() -> Option<bool> {
    let out = run_bounded(
        "gdbus",
        &[
            "call",
            "--session",
            "--dest",
            PORTAL_DEST,
            "--object-path",
            PORTAL_PATH,
            "--method",
            "org.freedesktop.portal.Settings.Read",
            "org.freedesktop.appearance",
            "color-scheme",
        ],
    )?;
    parse_portal_text(&out)
}

fn query_gsettings() -> Option<bool> {
    let out = run_bounded(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "color-scheme"],
    )?;
    parse_scheme_name(&out)
}

/// Resolution order is a pure function of its inputs so it can be tested.
pub fn resolve(
    portal: Option<bool>,
    gsettings: impl FnOnce() -> Option<bool>,
    env: impl Fn(&str) -> Option<String>,
) -> Option<bool> {
    // An explicit RICEBOWL_COLOR_SCHEME (set by a human or a test harness; RiceBowl itself
    // never exports it) wins, otherwise the live portal value.
    if let Some(dark) = env("RICEBOWL_COLOR_SCHEME")
        .as_deref()
        .and_then(parse_scheme_name)
    {
        return Some(dark);
    }
    if let Some(dark) = portal {
        return Some(dark);
    }
    if let Some(dark) = gsettings() {
        return Some(dark);
    }
    env("GTK_THEME").as_deref().and_then(gtk_theme_is_dark)
}

static CACHED: AtomicU8 = AtomicU8::new(0);

/// Remember the latest known preference process-wide (`None` = unknown).
pub fn publish(dark: Option<bool>) {
    CACHED.store(dark.map_or(0, |d| if d { 1 } else { 2 }), Ordering::Relaxed);
}

/// Latest published preference, for code that has no handle on the app state.
pub fn cached() -> Option<bool> {
    match CACHED.load(Ordering::Relaxed) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// Current desktop preference; `None` when nothing says anything (treat as light).
pub fn current() -> Option<bool> {
    resolve(query_portal(), query_gsettings, |k| std::env::var(k).ok())
}

/// Event-driven watcher. Dropping it stops the `gdbus monitor` child.
pub struct Watcher {
    rx: Receiver<bool>,
    child: Option<Child>,
}

impl Watcher {
    pub fn start(ctx: eframe::egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut command = Command::new("gdbus");
        command
            .args([
                "monitor",
                "--session",
                "--dest",
                PORTAL_DEST,
                "--object-path",
                PORTAL_PATH,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // The app may exit without running destructors (process::exit, signals): make the
        // kernel end the monitor with its parent instead of leaving an orphan.
        // SAFETY: only async-signal-safe libc calls between fork and exec.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                if libc::getppid() == 1 {
                    libc::_exit(0);
                }
                Ok(())
            });
        }
        let spawned = command.spawn();
        let Ok(mut child) = spawned else {
            return Self { rx, child: None };
        };
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some(dark) = parse_portal_text(&line)
                        .filter(|_| line.contains("SettingChanged"))
                    {
                        publish(Some(dark));
                        if tx.send(dark).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                }
            });
        }
        Self {
            rx,
            child: Some(child),
        }
    }

    /// Most recent change since the last call, if any.
    pub fn take_change(&self) -> Option<bool> {
        self.rx.try_iter().last()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_portal_read_and_monitor_lines() {
        assert_eq!(parse_portal_text("(<<uint32 1>>,)\n"), Some(true));
        assert_eq!(parse_portal_text("(<<uint32 2>>,)"), Some(false));
        assert_eq!(parse_portal_text("(<<uint32 0>>,)"), Some(false));
        assert_eq!(parse_portal_text("(<<uint32 7>>,)"), None);
        assert_eq!(parse_portal_text("garbage"), None);
        let line = "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged ('org.freedesktop.appearance', 'color-scheme', <uint32 1>)";
        assert_eq!(parse_portal_text(line), Some(true));
        let other = "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged ('org.freedesktop.appearance', 'accent-color', <uint32 1>)";
        assert_eq!(parse_portal_text(other), None);
    }

    #[test]
    fn monitor_child_is_killed_on_drop() {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        drop(Watcher {
            rx: mpsc::channel().1,
            child: Some(child),
        });
        // `wait()` in Drop reaped it, so the pid no longer exists.
        assert_ne!(unsafe { libc::kill(pid as i32, 0) }, 0);
    }

    #[test]
    fn fallback_order() {
        let none = |_: &str| None;
        assert_eq!(resolve(Some(true), || Some(false), none), Some(true));
        let env = |k: &str| (k == "RICEBOWL_COLOR_SCHEME").then(|| "prefer-dark".to_string());
        assert_eq!(resolve(Some(false), || Some(false), env), Some(true));
        assert_eq!(resolve(None, || Some(true), none), Some(true));
        let gtk = |k: &str| (k == "GTK_THEME").then(|| "Adwaita:dark".to_string());
        assert_eq!(resolve(None, || None, gtk), Some(true));
        assert_eq!(resolve(None, || None, none), None);
        publish(Some(true));
        assert_eq!(cached(), Some(true));
        publish(None);
        assert_eq!(cached(), None);
        assert_eq!(parse_scheme_name("'prefer-light'\n"), Some(false));
        assert_eq!(parse_scheme_name("'default'"), Some(false));
    }
}
