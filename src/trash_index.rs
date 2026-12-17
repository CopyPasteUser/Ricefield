//! Fast desktop Trash listing.
//!
//! `trash::os_limited::list` stats a `.Trash` folder on every mount point,
//! including systemd automount points whose backing share is offline. Each of
//! those stats blocks for the whole mount timeout (10-15 s for an unreachable
//! CIFS share), so every trash, undo or Trash-view action stalled. This lister
//! reads the home Trash plus the per-volume Trash of file systems that are
//! already mounted, and never touches a waiting automount or a FUSE bridge.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

#[cfg(not(target_os = "linux"))]
pub fn list() -> Result<Vec<trash::TrashItem>, trash::Error> {
    trash::os_limited::list()
}

#[cfg(target_os = "linux")]
pub fn list() -> Result<Vec<trash::TrashItem>, trash::Error> {
    let mut items = Vec::new();
    if let Some(home) = home_trash() {
        read_trash_folder(&home, None, &mut items);
    }
    let uid = unsafe { libc::getuid() };
    for topdir in mounted_topdirs(&fs::read_to_string("/proc/self/mounts").unwrap_or_default()) {
        let shared = topdir.join(".Trash").join(uid.to_string());
        read_trash_folder(&shared, Some(&topdir), &mut items);
        let own = topdir.join(format!(".Trash-{uid}"));
        read_trash_folder(&own, Some(&topdir), &mut items);
    }
    Ok(items)
}

#[cfg(target_os = "linux")]
fn home_trash() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
        })?;
    Some(data.join("Trash"))
}

/// Mount points that are really mounted now. A path whose only entry is an
/// `autofs` trigger is skipped: touching it would wake an offline share.
#[cfg(target_os = "linux")]
pub(crate) fn mounted_topdirs(mounts: &str) -> Vec<PathBuf> {
    const SKIP: &[&str] = &[
        "autofs",
        "proc",
        "sysfs",
        "devtmpfs",
        "devpts",
        "tmpfs",
        "cgroup",
        "cgroup2",
        "securityfs",
        "pstore",
        "bpf",
        "debugfs",
        "tracefs",
        "configfs",
        "fusectl",
        "mqueue",
        "hugetlbfs",
        "rpc_pipefs",
        "binfmt_misc",
        "efivarfs",
        "squashfs",
        "nsfs",
        "ramfs",
        "overlay",
    ];
    let mut real: Vec<PathBuf> = Vec::new();
    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        let (Some(_source), Some(target), Some(kind)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if SKIP.contains(&kind) || kind.starts_with("fuse.") {
            continue;
        }
        let path = PathBuf::from(unescape_mount_field(target));
        if !real.contains(&path) {
            real.push(path);
        }
    }
    real
}

#[cfg(target_os = "linux")]
fn unescape_mount_field(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\'
            && index + 3 < bytes.len()
            && bytes[index + 1..index + 4]
                .iter()
                .all(|digit| (b'0'..=b'7').contains(digit))
        {
            let value = bytes[index + 1..index + 4]
                .iter()
                .fold(0u32, |acc, digit| acc * 8 + u32::from(digit - b'0'));
            out.push(value as u8);
            index += 4;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(target_os = "linux")]
fn read_trash_folder(folder: &Path, topdir: Option<&Path>, items: &mut Vec<trash::TrashItem>) {
    let Ok(entries) = fs::read_dir(folder.join("info")) else {
        return;
    };
    for entry in entries.flatten() {
        let info_path = entry.path();
        if info_path.extension().is_none_or(|ext| ext != "trashinfo")
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(&info_path) else {
            continue;
        };
        if let Some(item) = parse_trash_info(&text, &info_path, topdir) {
            items.push(item);
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn parse_trash_info(
    text: &str,
    info_path: &Path,
    topdir: Option<&Path>,
) -> Option<trash::TrashItem> {
    use std::os::unix::ffi::OsStringExt;
    let mut path = None;
    let mut deleted = 0;
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[Trash Info]";
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Path" if path.is_none() => {
                let decoded =
                    PathBuf::from(OsString::from_vec(percent_decode(value.trim().as_bytes())));
                path = Some(if decoded.is_absolute() {
                    decoded
                } else {
                    topdir?.join(decoded)
                });
            }
            "DeletionDate" if deleted == 0 => deleted = parse_local_time(value.trim()).unwrap_or(0),
            _ => {}
        }
    }
    let path = path?;
    Some(trash::TrashItem {
        id: info_path.as_os_str().to_owned(),
        name: path.file_name()?.to_owned(),
        original_parent: path.parent()?.to_path_buf(),
        time_deleted: deleted,
    })
}

#[cfg(target_os = "linux")]
fn percent_decode(bytes: &[u8]) -> Vec<u8> {
    let hex = |byte: u8| (byte as char).to_digit(16).map(|value| value as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            out.push(high * 16 + low);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

/// `YYYY-MM-DDThh:mm:ss` in local time, as the Trash spec writes it.
#[cfg(target_os = "linux")]
fn parse_local_time(value: &str) -> Option<i64> {
    let (date, time) = value.split_once('T')?;
    let mut date = date.split('-').map(str::parse::<i32>);
    let mut time = time.split(':').map(str::parse::<i32>);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = date.next()?.ok()? - 1900;
    tm.tm_mon = date.next()?.ok()? - 1;
    tm.tm_mday = date.next()?.ok()?;
    tm.tm_hour = time.next()?.ok()?;
    tm.tm_min = time.next()?.ok()?;
    tm.tm_sec = time.next()?.ok()?;
    tm.tm_isdst = -1;
    let seconds = unsafe { libc::mktime(&mut tm) };
    (seconds != -1).then_some(seconds as i64)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_automount_and_fuse_bridges_are_never_listed() {
        let mounts = "/dev/nvme0n1p2 / ext4 rw 0 0\n\
            systemd-1 /mnt/medien autofs rw 0 0\n\
            gvfsd-fuse /run/user/1000/gvfs fuse.gvfsd-fuse rw 0 0\n\
            /dev/sdb1 /media/simon/USB\\040Stick vfat rw 0 0\n";
        assert_eq!(
            mounted_topdirs(mounts),
            vec![PathBuf::from("/"), PathBuf::from("/media/simon/USB Stick")]
        );
    }

    #[test]
    fn a_mounted_automount_is_listed() {
        let mounts = "systemd-1 /mnt/medien autofs rw 0 0\n//nas/medien /mnt/medien cifs rw 0 0\n";
        assert_eq!(mounted_topdirs(mounts), vec![PathBuf::from("/mnt/medien")]);
    }

    #[test]
    fn trash_info_is_decoded() {
        let info = Path::new("/home/u/.local/share/Trash/info/a b.txt.trashinfo");
        let item = parse_trash_info(
            "[Trash Info]\nPath=/home/u/a%20b.txt\nDeletionDate=2026-01-02T03:04:05\n",
            info,
            None,
        )
        .unwrap();
        assert_eq!(item.original_path(), PathBuf::from("/home/u/a b.txt"));
        assert_eq!(item.id, info.as_os_str());
        assert!(item.time_deleted > 0);
        let relative = parse_trash_info(
            "[Trash Info]\nPath=docs/x.txt\nDeletionDate=2026-01-02T03:04:05\n",
            info,
            Some(Path::new("/media/usb")),
        )
        .unwrap();
        assert_eq!(
            relative.original_path(),
            PathBuf::from("/media/usb/docs/x.txt")
        );
        assert!(parse_trash_info("[Other]\nPath=/x\n", info, None).is_none());
    }
}
