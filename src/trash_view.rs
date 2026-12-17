//! Desktop Trash inspection, safe no-overwrite restore and permanent purge.
//!
//! All operations run on background workers, never blocking the egui render
//! thread. Restoring on Linux uses atomic `RENAME_NOREPLACE` via
//! `filesystem::rename_without_overwrite` so an existing file at the original
//! path is never silently overwritten.

use crate::filesystem;
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct TrashEntry {
    pub id: OsString,
    pub name: String,
    pub original_path: PathBuf,
    pub time_deleted: i64,
}

pub fn list_trash() -> Result<Vec<TrashEntry>, String> {
    let mut items = crate::trash_index::list()
        .map_err(|error| format!("Cannot read desktop Trash: {error}"))?;
    items.sort_by_key(|item| std::cmp::Reverse(item.time_deleted));
    Ok(items
        .into_iter()
        .map(|item| {
            let original_path = item.original_path();
            let name = item.name.to_string_lossy().into_owned();
            TrashEntry {
                id: item.id,
                name,
                original_path,
                time_deleted: item.time_deleted,
            }
        })
        .collect())
}

/// Safely restore a trashed item to its original path without overwriting an
/// existing destination. Creates missing parent directories if needed.
pub fn restore_entry(id: &OsString) -> Result<PathBuf, String> {
    let items = crate::trash_index::list()
        .map_err(|error| format!("Cannot read desktop Trash: {error}"))?;
    let item = items
        .into_iter()
        .find(|entry| &entry.id == id)
        .ok_or_else(|| "Trash item is no longer present".to_owned())?;
    let original = item.original_path();

    #[cfg(target_os = "linux")]
    {
        if fs::symlink_metadata(&original).is_ok() {
            return Err(format!(
                "Destination already exists: {} (refusing to overwrite)",
                original.display()
            ));
        }
        let data_path = filesystem::trash_data_path(&item)
            .ok_or_else(|| "Cannot resolve Trash data path for this entry".to_owned())?;
        if let Some(parent) = original.parent()
            && !parent.exists()
        {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Cannot create parent folder: {error}"))?;
        }
        filesystem::rename_without_overwrite(&data_path, &original)
            .map_err(|error| format!("Cannot restore {}: {error}", original.display()))?;
        let info_path = Path::new(&item.id);
        let _ = fs::remove_file(info_path);
        Ok(original)
    }

    #[cfg(not(target_os = "linux"))]
    {
        if fs::symlink_metadata(&original).is_ok() {
            return Err(format!(
                "Destination already exists: {} (refusing to overwrite)",
                original.display()
            ));
        }
        trash::os_limited::restore_all([item])
            .map_err(|error| format!("Cannot restore {}: {error}", original.display()))?;
        Ok(original)
    }
}

pub fn purge_entries(ids: &[OsString]) -> Result<usize, String> {
    if ids.is_empty() {
        return Ok(0);
    }
    let items = crate::trash_index::list()
        .map_err(|error| format!("Cannot read desktop Trash: {error}"))?;
    let selected: Vec<_> = items
        .into_iter()
        .filter(|item| ids.iter().any(|id| id == &item.id))
        .collect();
    let count = selected.len();
    if count == 0 {
        return Ok(0);
    }
    trash::os_limited::purge_all(selected)
        .map_err(|error| format!("Cannot permanently delete Trash items: {error}"))?;
    Ok(count)
}

pub fn empty_trash() -> Result<usize, String> {
    let items = crate::trash_index::list()
        .map_err(|error| format!("Cannot read desktop Trash: {error}"))?;
    let count = items.len();
    if count == 0 {
        return Ok(0);
    }
    trash::os_limited::purge_all(items).map_err(|error| format!("Cannot empty Trash: {error}"))?;
    Ok(count)
}

pub fn format_deleted_time(unix_seconds: i64) -> String {
    if unix_seconds <= 0 {
        return "Unknown".to_owned();
    }
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(unix_seconds as u64);
    filesystem::age(Some(time))
}

#[allow(dead_code)]
fn _assert_io_error_compat(_: io::Error) {}
