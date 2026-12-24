//! Pure transfer, drag/drop, and clipboard-reconciliation helpers.

use super::{Clipboard, RetryProposal};
use crate::clipboard;
use crate::filesystem::{self, Action, ConflictPolicy};
use std::fs;
use std::path::{Path, PathBuf};

// Like Explorer and Finder: a drop moves within one file system and copies
// onto another one. Shift forces a move, Ctrl forces a copy.
pub(super) fn drop_moves(paths: &[PathBuf], destination: &Path, shift: bool, ctrl: bool) -> bool {
    if shift || ctrl {
        return shift;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(target) = fs::metadata(destination) else {
            return false;
        };
        paths
            .iter()
            .all(|path| fs::symlink_metadata(path).is_ok_and(|source| source.dev() == target.dev()))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

// The action for a drop; `move_requested` comes from `drop_moves`. Never turn a drag onto the source
// directory into a duplicate, and never copy a folder into its own subtree.
pub(super) fn drop_action(
    paths: &[PathBuf],
    destination: &Path,
    move_requested: bool,
) -> Result<Option<Action>, &'static str> {
    if paths.is_empty() || paths.iter().any(|path| !path.is_absolute()) {
        return Err("Drag requires local files or folders with absolute paths");
    }
    if paths.iter().any(|path| destination.starts_with(path)) {
        return Err("Cannot drop a folder into itself or a descendant");
    }
    let sources: Vec<_> = paths
        .iter()
        .filter(|path| path.parent() != Some(destination))
        .cloned()
        .collect();
    if sources.is_empty() {
        return Ok(None);
    }
    Ok(Some(if move_requested {
        Action::Move {
            sources,
            destination: destination.to_path_buf(),
            conflict: ConflictPolicy::KeepBoth,
        }
    } else {
        Action::Copy {
            sources,
            destination: destination.to_path_buf(),
            conflict: ConflictPolicy::KeepBoth,
        }
    }))
}

pub(super) fn prune_vanished_transfer_sources(action: Action) -> (Option<Action>, usize) {
    let is_present = |path: &Path| !matches!(fs::symlink_metadata(path), Err(err) if err.kind() == std::io::ErrorKind::NotFound);
    match action {
        Action::Move {
            sources,
            destination,
            conflict,
        } if sources.len() > 1 => {
            let orig = sources.len();
            let kept: Vec<PathBuf> = sources.into_iter().filter(|p| is_present(p)).collect();
            let vanished = orig - kept.len();
            if kept.is_empty() {
                (None, vanished)
            } else {
                (
                    Some(Action::Move {
                        sources: kept,
                        destination,
                        conflict,
                    }),
                    vanished,
                )
            }
        }
        Action::Copy {
            sources,
            destination,
            conflict,
        } if sources.len() > 1 => {
            let orig = sources.len();
            let kept: Vec<PathBuf> = sources.into_iter().filter(|p| is_present(p)).collect();
            let vanished = orig - kept.len();
            if kept.is_empty() {
                (None, vanished)
            } else {
                (
                    Some(Action::Copy {
                        sources: kept,
                        destination,
                        conflict,
                    }),
                    vanished,
                )
            }
        }
        Action::MoveWithRules {
            sources,
            destination,
            conflict,
            rules,
        } if sources.len() > 1 && sources.len() == rules.len() => {
            let orig = sources.len();
            let (kept_sources, kept_rules): (Vec<PathBuf>, Vec<filesystem::TransferRule>) = sources
                .into_iter()
                .zip(rules)
                .filter(|(p, _)| is_present(p))
                .unzip();
            let vanished = orig - kept_sources.len();
            if kept_sources.is_empty() {
                (None, vanished)
            } else {
                (
                    Some(Action::MoveWithRules {
                        sources: kept_sources,
                        destination,
                        conflict,
                        rules: kept_rules,
                    }),
                    vanished,
                )
            }
        }
        Action::CopyWithRules {
            sources,
            destination,
            conflict,
            rules,
        } if sources.len() > 1 && sources.len() == rules.len() => {
            let orig = sources.len();
            let (kept_sources, kept_rules): (Vec<PathBuf>, Vec<filesystem::TransferRule>) = sources
                .into_iter()
                .zip(rules)
                .filter(|(p, _)| is_present(p))
                .unzip();
            let vanished = orig - kept_sources.len();
            if kept_sources.is_empty() {
                (None, vanished)
            } else {
                (
                    Some(Action::CopyWithRules {
                        sources: kept_sources,
                        destination,
                        conflict,
                        rules: kept_rules,
                    }),
                    vanished,
                )
            }
        }
        other => (Some(other), 0),
    }
}

pub(super) fn retry_unstarted_items(
    action: &Action,
    items: &[filesystem::ItemResult],
) -> Option<RetryProposal> {
    let (sources, destination, conflict, rules, cut) = match action {
        Action::Copy {
            sources,
            destination,
            conflict,
        } => (sources, destination, *conflict, None, false),
        Action::Move {
            sources,
            destination,
            conflict,
        } => (sources, destination, *conflict, None, true),
        Action::CopyWithRules {
            sources,
            destination,
            conflict,
            rules,
        } => (sources, destination, *conflict, Some(rules), false),
        Action::MoveWithRules {
            sources,
            destination,
            conflict,
            rules,
        } => (sources, destination, *conflict, Some(rules), true),
        _ => return None,
    };
    if items.len() != sources.len() || rules.is_some_and(|rules| rules.len() != sources.len()) {
        return None;
    }
    let mut paths = Vec::new();
    let mut selected_rules = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if item.source != sources[index] {
            return None;
        }
        if item.state == filesystem::ItemState::NotStarted {
            paths.push(item.source.clone());
            selected_rules.push(rules.map_or(filesystem::TransferRule::Global, |rules| {
                rules[index].clone()
            }));
        }
    }
    (!paths.is_empty()).then_some(RetryProposal {
        clipboard: Clipboard { paths, cut },
        destination: destination.clone(),
        conflict,
        rules: selected_rules,
    })
}

pub(super) fn choose_paste_clipboard(
    desktop: Option<clipboard::Files>,
    internal: Option<Clipboard>,
    consumed_cut_paths: Option<&[PathBuf]>,
) -> Option<Clipboard> {
    let desktop = desktop.map(|files| Clipboard {
        paths: files.paths,
        cut: files.cut,
    });
    if desktop
        .as_ref()
        .is_some_and(|files| files.cut && consumed_cut_paths == Some(files.paths.as_slice()))
    {
        // The external cut clipboard may still contain a batch that already
        // moved partially. Never replay completed sources from that batch.
        return internal;
    }
    desktop.or(internal)
}

/// Reconcile cut paths after any result, including a partially failed batch.
/// A verified cross-device copy also consumes the cut intent, avoiding
/// accidental duplicate pastes while leaving its original file untouched.
/// `None` means no cut item was completed or safely copied.
pub(super) fn remaining_cut_paths(items: &[filesystem::ItemResult]) -> Option<Vec<PathBuf>> {
    if !items.iter().any(|item| {
        matches!(
            item.state,
            filesystem::ItemState::Completed | filesystem::ItemState::CopiedSourceRetained
        )
    }) {
        return None;
    }
    Some(
        items
            .iter()
            .filter(|item| {
                !matches!(
                    item.state,
                    filesystem::ItemState::Completed | filesystem::ItemState::CopiedSourceRetained
                )
            })
            .map(|item| item.source.clone())
            .collect(),
    )
}
