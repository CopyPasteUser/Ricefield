//! Opening files: default handler and "Open With", observed instead of fire-and-forget.
//!
//! `gio launch` needs the path of a `.desktop` file, not a desktop ID, so IDs coming from
//! the MIME registry are resolved through the XDG data directories first. Field codes
//! (`%f %F %u %U ...`) are expanded by GLib, never by a shell here. Every launch runs
//! on a helper thread and its failure is reported back to the window.

use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::Sender,
    thread,
};

/// `(message, is_error)` shown in the status bar.
pub type LaunchReport = (String, bool);

fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    match env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        Some(home) => dirs.push(PathBuf::from(home)),
        None => {
            if let Some(home) = env::var_os("HOME") {
                dirs.push(PathBuf::from(home).join(".local/share"));
            }
        }
    }
    let system = env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(
        system
            .split(':')
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from),
    );
    dirs
}

/// Find `applications/<id>` for a desktop ID. Per the Desktop Entry spec a dash in the
/// ID may stand for a directory separator (`kde-foo.desktop` is `kde/foo.desktop`).
pub fn resolve_desktop_file(id: &str) -> Option<PathBuf> {
    resolve_in(id, &data_dirs())
}

fn resolve_in(id: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if id.is_empty() || id.contains('/') || !id.ends_with(".desktop") {
        return None;
    }
    let mut candidates = vec![id.to_owned()];
    let stem = &id[..id.len() - ".desktop".len()];
    // Each dash may or may not be a directory separator: try the common single-split forms.
    for (index, _) in stem.match_indices('-') {
        let mut path = stem.to_owned();
        path.replace_range(index..=index, "/");
        candidates.push(format!("{path}.desktop"));
    }
    for dir in dirs {
        for candidate in &candidates {
            let file = dir.join("applications").join(candidate);
            if file.is_file() {
                return Some(file);
            }
        }
    }
    None
}

/// Run `command` to completion and turn a failure into a readable message.
fn run_checked(mut command: Command, what: &str) -> Result<(), String> {
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("{what}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    let detail = detail
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("the application did not start")
        .trim();
    Err(format!("{what}: {detail}"))
}

/// Launch `desktop_id` with `file`; the result arrives on `report`.
pub fn launch_with(desktop_id: String, file: PathBuf, report: Sender<LaunchReport>) {
    thread::spawn(move || {
        let message = match launch_with_blocking(&desktop_id, &file) {
            Ok(()) => (format!("Launched {desktop_id}"), false),
            Err(error) => (error, true),
        };
        let _ = report.send(message);
    });
}

pub fn launch_with_blocking(desktop_id: &str, file: &Path) -> Result<(), String> {
    if !file.is_absolute() {
        return Err("Open With needs an absolute file path".into());
    }
    let desktop = resolve_desktop_file(desktop_id)
        .ok_or_else(|| format!("Cannot find {desktop_id} in the application folders"))?;
    let mut command = Command::new("gio");
    command.arg("launch").arg(&desktop).arg(file);
    run_checked(command, &format!("Cannot launch {desktop_id}"))
}

/// Open `file` with the default application (`gio open`, then `xdg-open`).
pub fn open_default(file: PathBuf, name: String, report: Sender<LaunchReport>) {
    thread::spawn(move || {
        let mut gio = Command::new("gio");
        gio.arg("open").arg(&file);
        let first = run_checked(gio, "gio open");
        let result = match first {
            Ok(()) => Ok(()),
            Err(gio_error) => {
                let mut xdg = Command::new("xdg-open");
                xdg.arg(&file);
                run_checked(xdg, "xdg-open").map_err(|_| gio_error)
            }
        };
        if let Err(error) = result {
            let _ = report.send((
                format!(
                    "Cannot open {name}: {error}. Use Open With… to choose another application."
                ),
                true,
            ));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, thread::sleep, time::Duration};

    fn scratch(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("ricefield-launch-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("applications")).unwrap();
        dir
    }

    #[test]
    fn resolves_ids_including_dash_as_directory() {
        let dir = scratch("resolve");
        fs::create_dir_all(dir.join("applications/kde")).unwrap();
        fs::write(dir.join("applications/plain.desktop"), "x").unwrap();
        fs::write(dir.join("applications/kde/okular.desktop"), "x").unwrap();
        let dirs = vec![dir.clone()];
        assert_eq!(
            resolve_in("plain.desktop", &dirs),
            Some(dir.join("applications/plain.desktop"))
        );
        assert_eq!(
            resolve_in("kde-okular.desktop", &dirs),
            Some(dir.join("applications/kde/okular.desktop"))
        );
        assert_eq!(resolve_in("../x.desktop", &dirs), None);
        assert_eq!(resolve_in("missing.desktop", &dirs), None);
        let _ = fs::remove_dir_all(dir);
    }

    fn gio_available() -> bool {
        Command::new("gio").arg("version").output().is_ok()
    }

    /// Run one synthetic entry through the real launcher and return what the app received.
    fn launched_args(tag: &str, exec_template: &str, file_name: &str) -> Option<String> {
        if !gio_available() {
            return None;
        }
        let dir = scratch(tag);
        let recorder = dir.join("rec.sh");
        fs::write(
            &recorder,
            format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > {}/out\n", dir.display()),
        )
        .unwrap();
        fs::set_permissions(&recorder, fs::Permissions::from_mode(0o755)).unwrap();
        let exec = exec_template.replace("REC", &recorder.display().to_string());
        let desktop = dir.join("applications").join("recorder.desktop");
        fs::write(
            &desktop,
            format!("[Desktop Entry]\nType=Application\nName=Recorder\nExec={exec}\n"),
        )
        .unwrap();
        let file = dir.join(file_name);
        fs::write(&file, "x").unwrap();
        let mut command = Command::new("gio");
        command.arg("launch").arg(&desktop).arg(&file);
        command.status().expect("gio launch");
        for _ in 0..40 {
            if let Ok(text) = fs::read_to_string(dir.join("out")) {
                let _ = fs::remove_dir_all(&dir);
                return Some(text.replace(&dir.display().to_string(), "DIR"));
            }
            sleep(Duration::from_millis(50));
        }
        let _ = fs::remove_dir_all(&dir);
        Some(String::from("<nothing recorded>"))
    }

    #[test]
    fn exec_field_code_variants_receive_the_file() {
        for (tag, exec) in [
            ("f", "REC %f"),
            ("bigf", "REC %F"),
            ("u", "REC %u"),
            ("bigu", "REC %U"),
            ("env", "env RICE=1 REC %f"),
            ("flag", "REC --new-window %F"),
        ] {
            if let Some(args) = launched_args(tag, exec, "My Doc.pdf") {
                assert!(
                    args.contains("My Doc.pdf"),
                    "{exec}: file with a space not delivered: {args:?}"
                );
            }
        }
    }

    #[test]
    fn a_missing_desktop_id_is_a_readable_error_not_silence() {
        let error = launch_with_blocking(
            "definitely-not-installed-ricefield.desktop",
            Path::new("/tmp/x"),
        )
        .unwrap_err();
        assert!(error.contains("Cannot find"), "{error}");
    }
}
