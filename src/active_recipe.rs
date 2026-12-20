//! RiceBowl's live rice selection (`ricebowl/recipes/.active-recipe`).
//!
//! RiceBowl rewrites this small JSON file on every live switch, so it is the
//! current source for "which rice is running". The file is only trusted when it
//! is a private regular file of the current user; anything else is ignored.

use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 2048;

/// `$XDG_CONFIG_HOME` only when set and absolute, else `$HOME/.config`.
pub fn path_from(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let base = env("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env("HOME")
                .filter(|home| !home.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    Some(base.join("ricebowl/recipes/.active-recipe"))
}

/// Extract the strict `"active":"<id>"` value from the selection file.
fn parse_active(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return None;
    }
    let marker = "\"active\"";
    let rest = trimmed.get(trimmed.find(marker)? + marker.len()..)?;
    // Only one `active` key is accepted.
    if rest.contains(marker) {
        return None;
    }
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let id = &rest[..rest.find('"')?];
    let mut chars = id.chars();
    let valid = (2..=32).contains(&id.len())
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    valid.then(|| id.to_owned())
}

/// Read the active recipe id from `path`; every problem yields `None`.
pub fn read_active(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file()
        || meta.len() > MAX_BYTES
        || meta.mode() & 0o077 != 0
        // SAFETY: geteuid has no preconditions and cannot fail.
        || meta.uid() != unsafe { libc::geteuid() }
    {
        return None;
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAX_BYTES {
        return None;
    }
    parse_active(&text)
}

/// RiceField's bundled look for a RiceBowl recipe id.
pub fn theme_for_recipe(recipe: &str) -> Option<&'static str> {
    match recipe {
        "win10" => Some("win10"),
        "xp-luna-columns" | "xp-luna" => Some("xp-luna"),
        "meridian" => Some("macos"),
        "phantom" => Some("phantom"),
        _ => None,
    }
}

/// Live answer for the running session, `None` when the file says nothing usable.
pub fn live_theme_id() -> Option<&'static str> {
    live_theme_id_from(|key| std::env::var(key).ok(), read_active)
}

pub fn live_theme_id_from(
    env: impl Fn(&str) -> Option<String>,
    read: impl Fn(&Path) -> Option<String>,
) -> Option<&'static str> {
    let recipe = read(&path_from(env)?)?;
    theme_for_recipe(&recipe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ricefield-active-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str, mode: u32) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn recipes_map_to_looks() {
        for (recipe, theme) in [
            ("win10", "win10"),
            ("xp-luna-columns", "xp-luna"),
            ("xp-luna", "xp-luna"),
            ("meridian", "macos"),
            ("phantom", "phantom"),
        ] {
            let json =
                format!(r#"{{"schema_version":2,"active":"{recipe}","previous":"phantom"}}"#);
            assert_eq!(parse_active(&json).as_deref(), Some(recipe));
            assert_eq!(theme_for_recipe(recipe), Some(theme));
        }
        assert_eq!(theme_for_recipe("custom"), None);
    }

    #[test]
    fn malformed_values_are_rejected() {
        for bad in [
            "",
            "not json",
            r#"{"active":"Phantom"}"#,
            r#"{"active":"p"}"#,
            r#"{"active":"1phantom"}"#,
            r#"{"active":"a b"}"#,
            r#"{"active":"phantom","active":"win10"}"#,
            r#"{"active":5}"#,
        ] {
            assert_eq!(parse_active(bad), None, "{bad}");
        }
    }

    #[test]
    fn path_prefers_absolute_xdg_config_home() {
        let env = |xdg: Option<&'static str>| {
            move |key: &str| match key {
                "XDG_CONFIG_HOME" => xdg.map(str::to_owned),
                "HOME" => Some("/home/u".into()),
                _ => None,
            }
        };
        let suffix = "ricebowl/recipes/.active-recipe";
        assert_eq!(
            path_from(env(Some("/x/cfg"))),
            Some(Path::new("/x/cfg").join(suffix))
        );
        assert_eq!(
            path_from(env(Some("rel"))),
            Some(Path::new("/home/u/.config").join(suffix))
        );
        assert_eq!(
            path_from(env(None)),
            Some(Path::new("/home/u/.config").join(suffix))
        );
    }

    #[test]
    fn only_private_regular_files_of_the_user_are_read() {
        let dir = scratch("files");
        let file = dir.join("ok");
        write(
            &file,
            r#"{"schema_version":1,"active":"phantom","previous":"win10"}"#,
            0o600,
        );
        assert_eq!(read_active(&file).as_deref(), Some("phantom"));

        let open = dir.join("open");
        write(&open, r#"{"active":"phantom"}"#, 0o644);
        assert_eq!(read_active(&open), None);

        let big = dir.join("big");
        write(
            &big,
            &format!(r#"{{"active":"phantom","pad":"{}"}}"#, "x".repeat(3000)),
            0o600,
        );
        assert_eq!(read_active(&big), None);

        let link = dir.join("link");
        symlink(&file, &link).unwrap();
        assert_eq!(read_active(&link), None);
        assert_eq!(read_active(&dir.join("missing")), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_id_uses_injected_environment_and_reader() {
        let env = |key: &str| (key == "HOME").then(|| "/home/fake".to_owned());
        let read = |path: &Path| {
            assert!(path.starts_with("/home/fake/.config/ricebowl/recipes"));
            Some("phantom".to_owned())
        };
        assert_eq!(live_theme_id_from(env, read), Some("phantom"));
        assert_eq!(live_theme_id_from(env, |_| Some("odd".into())), None);
    }
}
