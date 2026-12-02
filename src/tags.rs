//! Lightweight Linux file tags stored in the standard `user.xdg.tags` extended
//! attribute (comma-separated UTF-8 tag names, interoperable with Dolphin/KDE
//! and other XDG-aware tools). Requires no background daemon or database.

use std::path::Path;

pub const MAX_TAG_COUNT: usize = 16;
pub const MAX_TAG_LEN: usize = 32;
pub const PRESET_TAGS: &[&str] = &["Important", "Work", "Personal", "Archive", "Review"];

#[cfg(target_os = "linux")]
const XATTR_KEY: &std::ffi::CStr = c"user.xdg.tags";

pub fn normalize_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_TAG_LEN
        || trimmed.contains([',', '\0', '\n', '\r'])
    {
        return None;
    }
    Some(trimmed.to_owned())
}

pub fn parse_tags(raw: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for part in raw.split(',') {
        if let Some(tag) = normalize_tag(part)
            && !tags
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(&tag))
        {
            tags.push(tag);
            if tags.len() >= MAX_TAG_COUNT {
                break;
            }
        }
    }
    tags
}

pub fn read_tags(path: &Path) -> Result<Vec<String>, String> {
    #[cfg(target_os = "linux")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| "Path contains an interior NUL byte".to_owned())?;
        let mut buf = [0u8; 1024];
        // SAFETY: c_path and XATTR_KEY are NUL-terminated; buf is valid writable memory.
        let len = unsafe {
            libc::lgetxattr(
                c_path.as_ptr(),
                XATTR_KEY.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if len < 0 {
            let err = std::io::Error::last_os_error();
            let raw = err.raw_os_error();
            if raw == Some(libc::ENODATA) || raw == Some(libc::EOPNOTSUPP) {
                return Ok(Vec::new());
            }
            return Err(format!("Cannot read tags: {err}"));
        }
        let text = std::str::from_utf8(&buf[..len as usize])
            .map_err(|_| "Existing user.xdg.tags attribute is not valid UTF-8".to_owned())?;
        Ok(parse_tags(text))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        Ok(Vec::new())
    }
}

pub fn write_tags(path: &Path, tags: &[String]) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let cleaned = parse_tags(&tags.join(","));
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| "Path contains an interior NUL byte".to_owned())?;
        if cleaned.is_empty() {
            // SAFETY: c_path and XATTR_KEY are NUL-terminated.
            let rc = unsafe { libc::lremovexattr(c_path.as_ptr(), XATTR_KEY.as_ptr()) };
            if rc < 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::ENODATA) {
                    return Err(format!("Cannot clear tags: {err}"));
                }
            }
            return Ok(());
        }
        let encoded = cleaned.join(",");
        // SAFETY: c_path, XATTR_KEY, and encoded bytes are valid for the duration of the call.
        let rc = unsafe {
            libc::lsetxattr(
                c_path.as_ptr(),
                XATTR_KEY.as_ptr(),
                encoded.as_ptr().cast(),
                encoded.len(),
                0,
            )
        };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            return Err(format!(
                "Cannot save tags (filesystem xattr required): {err}"
            ));
        }
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (path, tags);
        Err("File tags require Linux extended attributes".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_deduplicates_tags() {
        assert_eq!(
            parse_tags(" Work, important, work , , Archive "),
            vec!["Work", "important", "Archive"]
        );
        assert_eq!(normalize_tag("bad,tag"), None);
        assert_eq!(normalize_tag("   "), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn roundtrips_tags_when_xattrs_are_supported() {
        let path = std::env::temp_dir().join(format!("ricefield-tags-test-{}", std::process::id()));
        std::fs::write(&path, b"tag me").unwrap();
        if write_tags(&path, &["Work".into(), "Important".into()]).is_ok() {
            assert_eq!(read_tags(&path).unwrap(), vec!["Work", "Important"]);
            write_tags(&path, &[]).unwrap();
            assert!(read_tags(&path).unwrap().is_empty());
        }
        let _ = std::fs::remove_file(&path);
    }
}
