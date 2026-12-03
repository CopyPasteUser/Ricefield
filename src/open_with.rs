//! Local MIME handler discovery through the desktop's existing GIO registry.
//! Never parse Exec= lines or invoke a shell; `gio launch` resolves desktop IDs.

use crate::volume;
use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    thread,
    time::Duration,
};

fn valid_desktop_id(id: &str) -> bool {
    id.len() >= 9
        && id.len() <= 180
        && !id.starts_with('-')
        && id.ends_with(".desktop")
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

fn parse_mime(text: &str) -> Option<&str> {
    text.lines().find_map(|line| {
        let mime = line.trim().strip_prefix("standard::content-type:")?.trim();
        let (kind, subtype) = mime.split_once('/')?;
        (mime.len() <= 128
            && !kind.is_empty()
            && !subtype.is_empty()
            && !subtype.contains('/')
            && kind != "."
            && kind != ".."
            && subtype != "."
            && subtype != ".."
            && mime.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'+' | b'-' | b'_')
            }))
        .then_some(mime)
    })
}

fn parse_handlers(text: &str) -> Vec<String> {
    let mut apps = Vec::new();
    let mut listing = false;
    for line in text.lines() {
        let clean = line.trim();
        if clean == "Registered applications:" {
            listing = true;
            continue;
        }
        if clean == "Recommended applications:" {
            listing = true;
            continue;
        }
        let candidate = if line.starts_with("Default application for") {
            line.rsplit_once(':').map(|(_, app)| app.trim())
        } else if listing {
            Some(clean)
        } else {
            None
        };
        if let Some(id) = candidate
            && valid_desktop_id(id)
            && !apps.iter().any(|existing| existing == id)
        {
            apps.push(id.to_owned());
        }
        if apps.len() >= 32 {
            break;
        }
    }
    apps
}

pub fn applications(path: &Path, cancelled: &AtomicBool) -> Result<Vec<String>, String> {
    if !path.is_absolute() {
        return Err("Open With requires a local absolute file path".into());
    }
    let mut info = Command::new("gio");
    info.args(["info", "-a", "standard::content-type"])
        .arg(path)
        .env("LC_ALL", "C");
    let output = volume::capture_gio(
        info,
        32 * 1024,
        Duration::from_secs(8),
        cancelled,
        "File MIME type",
    )?;
    let output = std::str::from_utf8(&output).map_err(|error| error.to_string())?;
    let mime = parse_mime(output).ok_or("Desktop could not determine this file's MIME type")?;

    let mut query = Command::new("gio");
    query.args(["mime", mime]).env("LC_ALL", "C");
    let output = volume::capture_gio(
        query,
        32 * 1024,
        Duration::from_secs(8),
        cancelled,
        "Registered applications",
    )?;
    let output = std::str::from_utf8(&output).map_err(|error| error.to_string())?;
    let apps = parse_handlers(output);
    if apps.is_empty() {
        return Err(format!("No registered desktop application for {mime}"));
    }
    Ok(apps)
}

fn xdg_application_dirs(
    data_home: Option<&str>,
    home: Option<&str>,
    data_dirs: Option<&str>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home_data) = data_home.filter(|value| !value.is_empty()) {
        dirs.push(PathBuf::from(home_data).join("applications"));
    } else if let Some(home) = home.filter(|value| !value.is_empty()) {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    let system_dirs = data_dirs
        .filter(|value| !value.is_empty())
        .unwrap_or("/usr/local/share:/usr/share");
    for entry in system_dirs.split(':').filter(|value| !value.is_empty()) {
        dirs.push(PathBuf::from(entry).join("applications"));
    }
    dirs
}

fn resolve_desktop_file_in(desktop_id: &str, app_dirs: &[PathBuf]) -> Option<PathBuf> {
    if !valid_desktop_id(desktop_id) {
        return None;
    }
    for dir in app_dirs {
        let direct = dir.join(desktop_id);
        if direct.is_file() {
            return Some(direct);
        }
        // Desktop Entry Spec: a desktop ID with '-' may map to a subdirectory.
        if desktop_id.contains('-') {
            let nested = dir.join(desktop_id.replace('-', "/"));
            if nested.is_file() {
                return Some(nested);
            }
        }
    }
    None
}

fn resolve_desktop_file(desktop_id: &str) -> Option<PathBuf> {
    let data_home = env::var("XDG_DATA_HOME").ok();
    let home = env::var("HOME").ok();
    let data_dirs = env::var("XDG_DATA_DIRS").ok();
    let app_dirs = xdg_application_dirs(data_home.as_deref(), home.as_deref(), data_dirs.as_deref());
    resolve_desktop_file_in(desktop_id, &app_dirs)
}

/// Open a local file with the desktop's default handler.
///
/// Prefers `gio open` over `xdg-open` because `xdg-open` falls back to its
/// generic shell parser on wlroots/labwc sessions (e.g. `XDG_CURRENT_DESKTOP=RiceBowl`),
/// which breaks on quoted `Exec=` paths (such as AppImage `.desktop` files).
pub fn open_default(path: &Path) -> io::Result<()> {
    let spawned = match Command::new("gio").arg("open").arg(path).spawn() {
        Ok(child) => Ok(child),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Command::new("xdg-open").arg(path).spawn()
        }
        Err(error) => Err(error),
    };
    let mut child = spawned?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn launch(desktop_id: &str, path: &Path) -> io::Result<()> {
    if !valid_desktop_id(desktop_id) || !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid Open With application or file path",
        ));
    }
    let desktop_path = resolve_desktop_file(desktop_id).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("Desktop entry not found: {desktop_id}"),
        )
    })?;
    let mut child = Command::new("gio")
        .arg("launch")
        .arg(&desktop_path)
        .arg(path)
        .spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gio_mime_registry_without_shell_or_untrusted_desktop_paths() {
        assert_eq!(
            parse_mime("display name: image.png\n  standard::content-type: image/png\n"),
            Some("image/png")
        );
        assert_eq!(parse_mime("standard::content-type: x/../../evil"), None);
        let data = "Default application for ‘image/png’: viewer.desktop\n\
                    Registered applications:\n\
                    \tviewer.desktop\n\
                    \torg.example.Photos.desktop\n\
                    \t../../evil.desktop\n\
                    \t--flag.desktop\n\
                    Recommended applications:\n\
                    \tother.desktop\n";
        assert_eq!(
            parse_handlers(data),
            vec![
                "viewer.desktop",
                "org.example.Photos.desktop",
                "other.desktop"
            ]
        );
        assert!(launch("../../evil.desktop", Path::new("/tmp/test")).is_err());
    }

    #[test]
    fn resolves_desktop_files_across_xdg_application_dirs() {
        let root = env::temp_dir().join(format!(
            "ricefield-open-with-test-{}",
            std::process::id()
        ));
        let user_apps = root.join("user/applications");
        let sys_apps = root.join("sys/applications");
        let nested_dir = sys_apps.join("vendor");
        std::fs::create_dir_all(&user_apps).unwrap();
        std::fs::create_dir_all(&nested_dir).unwrap();
        let sys_pix = sys_apps.join("pix.desktop");
        let nested_app = nested_dir.join("viewer.desktop");
        std::fs::write(&sys_pix, "[Desktop Entry]\nType=Application\n").unwrap();
        std::fs::write(&nested_app, "[Desktop Entry]\nType=Application\n").unwrap();

        let dirs = vec![user_apps.clone(), sys_apps.clone()];
        assert_eq!(resolve_desktop_file_in("pix.desktop", &dirs), Some(sys_pix.clone()));
        assert_eq!(
            resolve_desktop_file_in("vendor-viewer.desktop", &dirs),
            Some(nested_app.clone())
        );
        assert_eq!(resolve_desktop_file_in("missing.desktop", &dirs), None);
        assert_eq!(resolve_desktop_file_in("../pix.desktop", &dirs), None);

        // User-local override wins over system entry.
        let user_pix = user_apps.join("pix.desktop");
        std::fs::write(&user_pix, "[Desktop Entry]\nType=Application\n").unwrap();
        assert_eq!(resolve_desktop_file_in("pix.desktop", &dirs), Some(user_pix));

        let _ = std::fs::remove_dir_all(&root);
    }
}
