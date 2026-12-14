//! Local MIME handler discovery through the desktop's existing GIO registry.
//! Never parse Exec= lines or invoke a shell; `gio launch` resolves desktop IDs.

use crate::volume;
use std::{path::Path, process::Command, sync::atomic::AtomicBool, time::Duration};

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

/// One entry of the Open With list.
#[derive(Clone, Debug)]
pub struct Handler {
    pub id: String,
    /// Localized `Name=` from the desktop entry, or the ID without `.desktop`.
    pub name: String,
    pub is_default: bool,
}

fn default_id(text: &str) -> Option<String> {
    text.lines()
        .find(|line| line.starts_with("Default application for"))
        .and_then(|line| line.rsplit_once(':'))
        .map(|(_, id)| id.trim().to_owned())
        .filter(|id| valid_desktop_id(id))
}

/// `Name=` (localized when possible) from a desktop entry's main group.
pub fn parse_desktop_name(text: &str, language: &str) -> Option<String> {
    let localized = format!("Name[{language}]=");
    let mut plain = None;
    let mut found = None;
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some(value) = line.strip_prefix(&localized) {
            found = Some(value.trim().to_owned());
        } else if let Some(value) = line.strip_prefix("Name=") {
            plain = Some(value.trim().to_owned());
        }
    }
    found
        .or(plain)
        .filter(|name| !name.is_empty() && name.len() <= 120 && !name.chars().any(char::is_control))
}

fn handler_for(id: &str, default: Option<&str>) -> Handler {
    let language = std::env::var("LC_MESSAGES")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    let language = language
        .split(['_', '.', '@'])
        .next()
        .unwrap_or("")
        .to_owned();
    let name = crate::launch::resolve_desktop_file(id)
        .and_then(|file| std::fs::read(file).ok())
        .filter(|bytes| bytes.len() <= 128 * 1024)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| parse_desktop_name(&text, &language))
        .unwrap_or_else(|| id.trim_end_matches(".desktop").to_owned());
    Handler {
        id: id.to_owned(),
        name,
        is_default: default == Some(id),
    }
}

pub fn applications_with_mime(
    path: &Path,
    cancelled: &AtomicBool,
) -> Result<(String, Vec<Handler>), String> {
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
    let mime = parse_mime(output)
        .ok_or("Desktop could not determine this file's MIME type")?
        .to_owned();

    let mut query = Command::new("gio");
    query.args(["mime", &mime]).env("LC_ALL", "C");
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
    let default = default_id(output);
    let mut handlers: Vec<Handler> = apps
        .iter()
        .map(|id| handler_for(id, default.as_deref()))
        .collect();
    // The default first, the rest by name, like a Finder "Open With" list.
    handlers.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok((mime, handlers))
}

#[allow(dead_code)]
pub fn applications(path: &Path, cancelled: &AtomicBool) -> Result<Vec<String>, String> {
    applications_with_mime(path, cancelled)
        .map(|(_, apps)| apps.into_iter().map(|handler| handler.id).collect())
}

pub fn set_default(mime: &str, desktop_id: &str) -> Result<(), String> {
    if parse_mime(&format!("standard::content-type: {mime}")).is_none()
        || !valid_desktop_id(desktop_id)
    {
        return Err("Invalid MIME type or desktop application ID".into());
    }
    let status = Command::new("gio")
        .args(["mime", mime, desktop_id])
        .env("LC_ALL", "C")
        .status()
        .map_err(|error| format!("Cannot run gio mime: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "gio mime refused setting {desktop_id} as default for {mime}"
        ))
    }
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
        assert!(
            crate::launch::launch_with_blocking("../../evil.desktop", Path::new("/tmp/test"))
                .is_err()
        );
    }
}
