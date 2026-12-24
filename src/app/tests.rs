use super::{reconcile_with_live_rice, session_theme_id_from};
use crate::theme::Theme;

fn fake_env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |key| {
        pairs
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| (*value).to_owned())
    }
}

#[test]
fn live_rice_selection_precedence() {
    let home = ("HOME", "/home/fake");
    let file = |recipe: &'static str| move |_: &Path| Some(recipe.to_owned());
    // The live file beats a stale recipe variable.
    let stale = [home, ("RICEBOWL_DE_RECIPE", "win10")];
    assert_eq!(
        session_theme_id_from(fake_env(&stale), file("phantom")).as_deref(),
        Some("phantom")
    );
    for (recipe, id) in [
        ("win10", "win10"),
        ("xp-luna-columns", "xp-luna"),
        ("meridian", "macos"),
    ] {
        assert_eq!(
            session_theme_id_from(fake_env(&stale), file(recipe)).as_deref(),
            Some(id)
        );
    }
    // An explicit variable beats the file.
    let explicit = [home, ("RICEBOWL_RICE", "windows7")];
    assert_eq!(
        session_theme_id_from(fake_env(&explicit), file("phantom")).as_deref(),
        Some("win7")
    );
    // No usable file: fall back to the recipe variable, including phantom.
    let none = |_: &Path| None;
    let fallback = [home, ("RICEBOWL_DE_RECIPE", "phantom")];
    assert_eq!(
        session_theme_id_from(fake_env(&fallback), none).as_deref(),
        Some("phantom")
    );
    assert_eq!(session_theme_id_from(fake_env(&[home]), none), None);
}

#[test]
fn live_rice_beats_a_stale_profile_base_look() {
    // Phantom's profile names win7 as its base look.
    let profile = Theme::builtin("win7").unwrap();
    assert_eq!(
        reconcile_with_live_rice(profile, Some("phantom")).id,
        "phantom"
    );
    let matching = Theme::builtin("win10").unwrap();
    assert_eq!(
        reconcile_with_live_rice(matching, Some("win10")).id,
        "win10"
    );
    let unknown = Theme::builtin("win7").unwrap();
    assert_eq!(reconcile_with_live_rice(unknown, None).id, "win7");
}
use super::{
    Action, CLIPBOARD_WAIT, Clipboard, Dialog, Explorer, FileCellLayout, ItemCounts,
    MarqueeSelection, NameMode, PasteMode, PendingPaste, PropertyResult, PropertySnapshot, Tab,
    TabSnapshot, ViewResult, accept_property_result, active_after_swap, choose_paste_clipboard,
    commit_local_view, drop_action, drop_moves, elapsed_label, marquee_from_list_whitespace,
    needs_drop_targets, next_search_repaint_delay, profile_poll_interval, project_local_view,
    properties_dialog_limits, prune_vanished_transfer_sources, read_property_snapshot,
    recovery_notice_digest, recovery_notice_visible, refresh_interval, remaining_cut_paths,
    resolve_split_tabs, retain_visible_selection, retry_unstarted_items, transfer_progress_details,
};
use crate::clipboard;
use crate::config::Config;
use crate::filesystem::{ConflictPolicy, ItemResult, ItemState, Progress, TransferRule};
use crate::location::Location;
use crate::transfer_history;
use crate::volume::RemoteEntry;
use eframe::egui::{Pos2, Rect, Vec2};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

#[test]
fn prune_vanished_transfer_sources_drops_only_missing_entries_and_keeps_rules_aligned() {
    let root =
        std::env::temp_dir().join(format!("ricefield-prune-vanished-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dst = root.join("dst");
    fs::create_dir_all(&dst).unwrap();
    let a = root.join("a.mkv");
    let b = root.join("b.mkv");
    let missing = root.join("temp.hls_video.mp4");
    fs::write(&a, b"a").unwrap();
    fs::write(&b, b"b").unwrap();

    let (kept, vanished) = prune_vanished_transfer_sources(Action::Move {
        sources: vec![a.clone(), missing.clone(), b.clone()],
        destination: dst.clone(),
        conflict: ConflictPolicy::KeepBoth,
    });
    assert_eq!(vanished, 1);
    match kept {
        Some(Action::Move { sources, .. }) => assert_eq!(sources, vec![a.clone(), b.clone()]),
        _ => panic!("expected Move action with surviving sources"),
    }

    let (kept_all_missing, vanished_all) = prune_vanished_transfer_sources(Action::Move {
        sources: vec![missing.clone(), root.join("also_missing.mp4")],
        destination: dst.clone(),
        conflict: ConflictPolicy::KeepBoth,
    });
    assert!(kept_all_missing.is_none());
    assert_eq!(vanished_all, 2);

    let (kept_rules, vanished_rules) = prune_vanished_transfer_sources(Action::MoveWithRules {
        sources: vec![a.clone(), missing.clone(), b.clone()],
        destination: dst.clone(),
        conflict: ConflictPolicy::KeepBoth,
        rules: vec![
            TransferRule::ExactName("first.mkv".into()),
            TransferRule::Global,
            TransferRule::ExactName("second.mkv".into()),
        ],
    });
    assert_eq!(vanished_rules, 1);
    match kept_rules {
        Some(Action::MoveWithRules { sources, rules, .. }) => {
            assert_eq!(sources, vec![a.clone(), b]);
            assert_eq!(
                rules,
                vec![
                    TransferRule::ExactName("first.mkv".into()),
                    TransferRule::ExactName("second.mkv".into()),
                ]
            );
        }
        _ => panic!("expected MoveWithRules action with aligned rules"),
    }

    let (single, vanished_single) = prune_vanished_transfer_sources(Action::Move {
        sources: vec![missing],
        destination: dst,
        conflict: ConflictPolicy::KeepBoth,
    });
    assert_eq!(vanished_single, 0);
    assert!(matches!(single, Some(Action::Move { sources, .. }) if sources.len() == 1));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ricebowl_profile_polling_uses_events_with_fallback() {
    assert_eq!(profile_poll_interval(true), Duration::from_secs(30));
    assert_eq!(profile_poll_interval(false), Duration::from_secs(3));
}

#[test]
fn recovery_reminder_hides_only_the_same_evidence_and_survives_reordering() {
    let current =
        recovery_notice_digest(vec!["upload:id-1".into(), "local:id-2:Prepared".into()]).unwrap();
    assert_eq!(
        recovery_notice_digest(vec!["local:id-2:Prepared".into(), "upload:id-1".into(),]),
        Some(current.clone())
    );
    assert!(recovery_notice_visible(Some(&current), None));
    assert!(!recovery_notice_visible(Some(&current), Some(&current)));
    assert!(!recovery_notice_visible(None, Some(&current)));
    let new_upload = recovery_notice_digest(vec![
        "local:id-2:Prepared".into(),
        "upload:id-1".into(),
        "upload:id-3".into(),
    ])
    .unwrap();
    assert!(recovery_notice_visible(Some(&new_upload), Some(&current)));
    let changed_state =
        recovery_notice_digest(vec!["upload:id-1".into(), "local:id-2:Published".into()]).unwrap();
    assert!(recovery_notice_visible(
        Some(&changed_state),
        Some(&current)
    ));
    let new_error = recovery_notice_digest(vec![
        "upload:id-1".into(),
        "local:id-2:Prepared".into(),
        "remote-error:cannot read journal".into(),
    ])
    .unwrap();
    assert!(recovery_notice_visible(Some(&new_error), Some(&current)));
    assert_eq!(recovery_notice_digest(Vec::new()), None);
}

#[test]
fn marquee_replaces_selection_and_supports_reverse_rectangle() {
    let mut tab = Tab::new(11, PathBuf::from("/tmp"));
    let old = PathBuf::from("/tmp/old");
    let a = PathBuf::from("/tmp/a");
    let b = PathBuf::from("/tmp/b");
    tab.selected.insert(old);
    let mut marquee = MarqueeSelection::begin(&mut tab, Pos2::new(40.0, 50.0), false);
    assert!(tab.selected.is_empty());
    marquee.pointer = Pos2::new(10.0, 20.0);
    assert_eq!(marquee.rect().min, Pos2::new(10.0, 20.0));
    assert_eq!(marquee.rect().max, Pos2::new(40.0, 50.0));
    marquee.apply(&mut tab, BTreeSet::from([a.clone(), b.clone()]));
    assert_eq!(tab.selected, BTreeSet::from([a.clone(), b.clone()]));
    marquee.apply(&mut tab, BTreeSet::from([b.clone()]));
    assert_eq!(tab.selected, BTreeSet::from([b]));
}

#[test]
fn additive_marquee_does_not_erase_previously_selected_files() {
    let mut tab = Tab::new(12, PathBuf::from("/tmp"));
    let preserved = PathBuf::from("/tmp/preserved");
    let touched = PathBuf::from("/tmp/touched");
    tab.selected.insert(preserved.clone());
    tab.selected.insert(touched.clone());
    let mut marquee = MarqueeSelection::begin(&mut tab, Pos2::ZERO, true);
    marquee.apply(&mut tab, BTreeSet::from([touched.clone()]));
    marquee.apply(&mut tab, BTreeSet::new());
    assert_eq!(tab.selected, BTreeSet::from([preserved, touched]));
}

#[test]
fn list_whitespace_allows_selection_in_full_folders_but_preserves_file_drag() {
    let layout = FileCellLayout {
        width: 900.0,
        height: 30.0,
        grid: false,
        row_index: 0,
        diff: None,
    };
    let row = Rect::from_min_size(Pos2::new(210.0, 100.0), Vec2::new(900.0, 30.0));
    assert!(marquee_from_list_whitespace(
        layout,
        row,
        Pos2::new(1000.0, 115.0)
    ));
    assert!(!marquee_from_list_whitespace(
        layout,
        row,
        Pos2::new(250.0, 115.0)
    ));
    assert!(!marquee_from_list_whitespace(
        FileCellLayout {
            grid: true,
            ..layout
        },
        row,
        Pos2::new(1000.0, 115.0)
    ));
}

#[test]
fn saved_nas_shortcuts_show_server_and_share_not_protocol_noise() {
    assert_eq!(
        super::network_favorite_label("smb://nas.home.arpa/medien"),
        "nas.home.arpa / medien"
    );
    assert_eq!(super::network_favorite_label("smb://nas/"), "nas");
}

#[test]
fn individual_move_choices_dispatch_as_move_and_global_choices_keep_legacy_path() {
    let clipboard = Clipboard {
        paths: vec![
            PathBuf::from("/source/first"),
            PathBuf::from("/source/second"),
        ],
        cut: true,
    };
    let destination = PathBuf::from("/target");
    let action = Explorer::paste_action_with_rules(
        clipboard.clone(),
        destination.clone(),
        ConflictPolicy::AbortOnConflict,
        &[TransferRule::SkipExisting, TransferRule::KeepBoth],
    );
    assert!(
        matches!(action, Action::MoveWithRules { sources, destination: target, rules, .. }
        if sources == clipboard.paths && target == destination && rules.len() == 2)
    );
    let action = Explorer::paste_action_with_rules(
        clipboard,
        destination,
        ConflictPolicy::KeepBoth,
        &[TransferRule::Global, TransferRule::Global],
    );
    assert!(matches!(action, Action::Move { .. }));
}

#[test]
fn recovery_review_proposes_only_never_attempted_items() {
    let sources = vec![
        PathBuf::from("/source/completed"),
        PathBuf::from("/source/uncertain"),
        PathBuf::from("/source/unstarted-one"),
        PathBuf::from("/source/unstarted-two"),
    ];
    let rules = vec![
        TransferRule::KeepBoth,
        TransferRule::SkipExisting,
        TransferRule::ExactName("chosen.txt".into()),
        TransferRule::AbortOnConflict,
    ];
    let states = [
        ItemState::Completed,
        ItemState::Failed,
        ItemState::NotStarted,
        ItemState::NotStarted,
    ];
    let items: Vec<ItemResult> = sources
        .iter()
        .zip(states)
        .map(|(source, state)| ItemResult {
            source: source.clone(),
            target: None,
            state,
            detail: None,
        })
        .collect();
    let destination = PathBuf::from("/destination");
    let action = Action::MoveWithRules {
        sources: sources.clone(),
        destination: destination.clone(),
        conflict: ConflictPolicy::SkipExisting,
        rules: rules.clone(),
    };
    let proposal = retry_unstarted_items(&action, &items).unwrap();
    assert!(proposal.clipboard.cut);
    assert_eq!(proposal.clipboard.paths, sources[2..].to_vec());
    assert_eq!(proposal.rules, rules[2..].to_vec());
    assert_eq!(proposal.destination, destination);
    assert_eq!(proposal.conflict, ConflictPolicy::SkipExisting);

    let mut completed = items.clone();
    completed[2].state = ItemState::CopiedSourceRetained;
    completed[3].state = ItemState::Cancelled;
    assert!(retry_unstarted_items(&action, &completed).is_none());
    assert!(retry_unstarted_items(&action, &items[..2]).is_none());
    assert!(retry_unstarted_items(&Action::Delete { paths: sources }, &items).is_none());
}

#[test]
fn drag_drop_moves_within_one_file_system_and_obeys_modifiers() {
    let root = std::env::temp_dir().join(format!("rf-drop-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("target")).unwrap();
    fs::write(root.join("a.txt"), b"a").unwrap();
    let files = vec![root.join("a.txt")];
    assert!(drop_moves(&files, &root.join("target"), false, false));
    assert!(!drop_moves(&files, &root.join("target"), false, true));
    assert!(drop_moves(&files, &root.join("target"), true, false));
    assert!(!drop_moves(&files, Path::new("/proc"), false, false));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn drag_drop_copies_by_default_and_moves_only_on_request() {
    let files = vec![PathBuf::from("/source/report.txt")];
    let destination = Path::new("/target");
    assert!(matches!(
        drop_action(&files, destination, false),
        Ok(Some(Action::Copy { sources, destination, .. }))
            if sources == files && destination == Path::new("/target")
    ));
    assert!(matches!(
        drop_action(&files, destination, true),
        Ok(Some(Action::Move { sources, destination, .. }))
            if sources == files && destination == Path::new("/target")
    ));
}

#[test]
fn drag_drop_cannot_recurse_or_relocate_into_same_directory() {
    assert!(
        drop_action(
            &[PathBuf::from("/home/photos")],
            Path::new("/home/photos/child"),
            false
        )
        .is_err()
    );
    assert!(drop_action(&[PathBuf::from("relative")], Path::new("/tmp"), false).is_err());
    assert!(
        drop_action(
            &[PathBuf::from("/home/report.txt")],
            Path::new("/home"),
            true
        )
        .unwrap()
        .is_none()
    );
    let mixed = [
        PathBuf::from("/home/already.txt"),
        PathBuf::from("/other/new.txt"),
    ];
    assert!(matches!(
        drop_action(&mixed, Path::new("/home"), false),
        Ok(Some(Action::Copy { sources, .. })) if sources == [PathBuf::from("/other/new.txt")]
    ));
}
fn remote_entry(name: &str, directory: bool, size: Option<u64>) -> RemoteEntry {
    RemoteEntry {
        uri: format!("smb://host/share/{name}"),
        name: name.to_owned(),
        is_directory: directory,
        is_regular_file: !directory,
        reported_size: size,
    }
}

#[test]
fn remote_breadcrumbs_keep_encoded_path_segments_and_reject_local_paths() {
    let crumbs = super::remote_breadcrumbs("smb://nas.local/share/My%20Docs/a%2Fb");
    assert_eq!(crumbs.len(), 4);
    assert_eq!(crumbs[0], ("nas.local".into(), "smb://nas.local".into()));
    assert_eq!(
        crumbs[2],
        ("My Docs".into(), "smb://nas.local/share/My%20Docs".into())
    );
    assert_eq!(crumbs[3].1, "smb://nas.local/share/My%20Docs/a%2Fb");
    assert!(super::remote_breadcrumbs("/home/user").is_empty());
}

#[test]
fn remote_sort_groups_folders_and_naturally_orders_filenames() {
    let mut entries = vec![
        remote_entry("file10.txt", false, Some(10)),
        remote_entry("Folder2", true, None),
        remote_entry("file2.txt", false, Some(2)),
        remote_entry("Folder10", true, None),
    ];
    super::sort_remote_entries(&mut entries, super::RemoteSort::Name, false);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["Folder2", "Folder10", "file2.txt", "file10.txt"]
    );
    super::sort_remote_entries(&mut entries, super::RemoteSort::Name, true);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["Folder10", "Folder2", "file10.txt", "file2.txt"]
    );
}

#[test]
fn remote_name_sort_preserves_decoded_order_and_encoded_tiebreakers() {
    let mut entries = vec![
        remote_entry("Photo%2010", false, None),
        remote_entry("Photo%202", false, None),
        remote_entry("Folder%2010", true, None),
        remote_entry("Folder%202", true, None),
    ];
    super::sort_remote_entries(&mut entries, super::RemoteSort::Name, false);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["Folder%202", "Folder%2010", "Photo%202", "Photo%2010"]
    );
}

#[test]
fn remote_size_sort_retains_folder_group_and_unknown_size() {
    let mut entries = vec![
        remote_entry("largest", false, Some(500)),
        remote_entry("folder", true, None),
        remote_entry("unknown", false, None),
        remote_entry("smallest", false, Some(1)),
    ];
    super::sort_remote_entries(&mut entries, super::RemoteSort::Size, false);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["folder", "unknown", "smallest", "largest"]
    );
    super::sort_remote_entries(&mut entries, super::RemoteSort::Size, true);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["folder", "largest", "smallest", "unknown"]
    );
}

#[test]
fn remote_search_filters_display_names_without_changing_network_uris() {
    let entries = vec![
        remote_entry("Family%20Photos", true, None),
        remote_entry("notes.txt", false, Some(12)),
        remote_entry("FAMILY%20BUDGET.csv", false, Some(9)),
    ];
    let indices = super::visible_remote_indices(&entries, "  family ").unwrap();
    assert_eq!(indices, vec![0, 2]);
    assert_eq!(entries[indices[0]].uri, "smb://host/share/Family%20Photos");
    assert_eq!(
        super::visible_remote_indices(&entries, "no match"),
        Some(Vec::<usize>::new())
    );
    assert!(super::visible_remote_indices(&entries, "  ").is_none());
    assert_eq!(
        super::visible_remote_indices(&entries, "notes"),
        Some(vec![1])
    );
}

#[test]
fn remote_search_indices_are_reused_until_query_or_entries_change() {
    let mut tab = Tab::new(1, PathBuf::from("/tmp"));
    tab.remote_entries = vec![
        remote_entry("Family%20Photos", true, None),
        remote_entry("notes", false, None),
    ];
    tab.query = "family".into();
    tab.ensure_remote_visible();
    let original = Arc::clone(tab.remote_visible.as_ref().unwrap());
    assert_eq!(original.as_slice(), &[0]);
    tab.ensure_remote_visible();
    assert!(Arc::ptr_eq(&original, tab.remote_visible.as_ref().unwrap()));
    tab.query = "notes".into();
    tab.ensure_remote_visible();
    assert_eq!(tab.remote_visible.as_ref().unwrap().as_slice(), &[1]);
    tab.remote_entries.clear();
    tab.invalidate_remote_visible();
    tab.ensure_remote_visible();
    assert!(tab.remote_visible.as_ref().unwrap().is_empty());
    tab.query.clear();
    tab.ensure_remote_visible();
    assert!(tab.remote_visible.is_none());
}

#[test]
fn drop_targets_include_external_drag_even_without_internal_drag() {
    assert!(!needs_drop_targets(false, false, false));
    assert!(needs_drop_targets(true, false, false));
    assert!(needs_drop_targets(false, true, false));
    assert!(needs_drop_targets(false, false, true));
}

#[test]
fn background_refresh_is_slow_but_focus_restores_fast_refresh() {
    assert_eq!(refresh_interval(true), Duration::from_secs(3));
    assert_eq!(refresh_interval(false), Duration::from_secs(15));
}

#[test]
fn remote_keyboard_navigation_only_visits_visible_search_results() {
    let entries = vec![
        remote_entry("alpha", true, None),
        remote_entry("file-one.txt", false, Some(1)),
        remote_entry("beta", true, None),
        remote_entry("file-two.txt", false, Some(2)),
    ];
    let first = super::next_remote_selection(&entries, "file", None, true).unwrap();
    assert_eq!(first, entries[1].uri);
    let second = super::next_remote_selection(&entries, "file", Some(&first), true).unwrap();
    assert_eq!(second, entries[3].uri);
    assert_eq!(
        super::next_remote_selection(&entries, "file", Some(&second), true),
        Some(second.clone())
    );
    assert_eq!(
        super::next_remote_selection(&entries, "file", Some(&second), false),
        Some(first)
    );
    assert_eq!(
        super::next_remote_selection(&entries, "file", Some(&entries[0].uri), false),
        Some(second)
    );
    assert_eq!(
        super::next_remote_selection(&entries, "missing", None, true),
        None
    );
}

#[test]
fn a_late_external_theme_result_cannot_replace_a_newer_theme_selection() {
    let path = PathBuf::from("/tmp/ricefield-theme-test.toml");
    let result = super::ThemeReloadResult {
        generation: 42,
        path: path.clone(),
        fingerprint: None,
        theme: Ok(None),
    };
    assert!(super::current_theme_reload(
        Some(path.as_path()),
        Some(42),
        &result
    ));
    assert!(!super::current_theme_reload(None, Some(42), &result));
    assert!(!super::current_theme_reload(
        Some(path.as_path()),
        Some(43),
        &result
    ));
    assert!(!super::current_theme_reload(
        Some(std::path::Path::new("/tmp/new-theme.toml")),
        Some(42),
        &result
    ));
}

#[test]
fn external_theme_bootstraps_without_reading_custom_file() {
    let (theme, status) = super::starting_theme("win7", true);
    assert_eq!(theme.id, "win7");
    assert!(matches!(status, Some((message, false)) if message.contains("background")));
    let (fallback, status) = super::starting_theme("user-custom-theme", true);
    assert_eq!(fallback.id, "win7");
    assert!(matches!(status, Some((message, false)) if message.contains("background")));
    let (_, missing) = super::starting_theme("unknown", false);
    assert!(matches!(missing, Some((message, true)) if message.contains("Unknown")));
}

#[test]
fn session_only_startup_theme_does_not_change_saved_profile() {
    let config = Config {
        theme: "win7".into(),
        ..Config::default()
    };
    let (theme, _) = super::starting_theme(
        super::startup_theme_id(&config.theme, Some("xp-luna")),
        false,
    );
    assert_eq!(theme.id, "xp-luna");
    assert_eq!(config.theme, "win7");
}

#[test]
fn restored_transfer_history_is_read_only_and_never_exposes_undo() {
    let record = transfer_history::Record {
        id: 19,
        label: "Copy 2 items".into(),
        summary: "1 complete, 1 failed".into(),
        outcome: transfer_history::Outcome::Failed,
        finished_unix_seconds: 1_784_000_000,
        elapsed_millis: 900,
        counts: transfer_history::Counts {
            completed: 1,
            failed: 1,
            ..Default::default()
        },
        items: Vec::new(),
    };
    let history = super::CompletedOperation::from_history(record.clone());
    assert!(history.from_history);
    assert!(history.rename_undo.is_none());
    assert!(history.batch_rename_undo.is_none());
    assert!(history.items.is_empty());
    assert_eq!(history.history_record(), record);
}

#[test]
fn transfer_history_prioritizes_failures_and_restores_only_read_only_evidence() {
    let items: Vec<_> = (0..42)
        .map(|index| ItemResult {
            source: PathBuf::from(format!("/tmp/source-{index}")),
            target: Some(PathBuf::from(format!("/tmp/target-{index}"))),
            state: if index == 41 {
                ItemState::Failed
            } else {
                ItemState::Completed
            },
            detail: (index == 41).then(|| "Permission denied".into()),
        })
        .collect();
    let captured = super::history_items(&items);
    assert_eq!(captured.len(), transfer_history::MAX_ITEMS_PER_RECORD);
    assert_eq!(captured[0].state, transfer_history::ItemOutcome::Failed);
    assert_eq!(captured[0].source, "/tmp/source-41");
    let record = transfer_history::Record {
        id: 42,
        label: "Copy 42 items".into(),
        summary: "41 complete, 1 failed".into(),
        outcome: transfer_history::Outcome::Failed,
        finished_unix_seconds: 1_784_000_000,
        elapsed_millis: 300,
        counts: transfer_history::Counts {
            completed: 41,
            failed: 1,
            ..Default::default()
        },
        items: captured,
    };
    let restored = super::CompletedOperation::from_history(record);
    assert!(restored.from_history);
    assert!(restored.rename_undo.is_none());
    assert!(restored.batch_rename_undo.is_none());
    assert_eq!(restored.items.len(), transfer_history::MAX_ITEMS_PER_RECORD);
    assert_eq!(restored.items[0].state, ItemState::Failed);
    assert_eq!(
        restored.items[0].detail.as_deref(),
        Some("Permission denied")
    );
}

#[test]
fn shortcuts_keep_press_time_modifiers_when_a_chord_is_released_in_one_frame() {
    let context = eframe::egui::Context::default();
    let command = eframe::egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    let input = eframe::egui::RawInput {
        events: vec![
            eframe::egui::Event::ModifiersChanged(command),
            eframe::egui::Event::Key {
                key: eframe::egui::Key::N,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: command,
            },
            eframe::egui::Event::Key {
                key: eframe::egui::Key::N,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: command,
            },
            // The modifier has been released by the end of the frame.
            eframe::egui::Event::ModifiersChanged(Default::default()),
        ],
        ..Default::default()
    };
    context
        .run_pass(input, |context| {
            assert!(!context.input(|input| input.modifiers.command));
            assert_eq!(
                super::pressed_keys(context),
                vec![(eframe::egui::Key::N, command)]
            );
        })
        .drop_without_applying_deltas();
}

#[test]
fn changing_filters_never_leaves_hidden_files_selected_for_mutation() {
    let mut tab = Tab::new(1, PathBuf::from("/example"));
    for name in ["hidden.txt", "visible.png"] {
        let path = tab.path.join(name);
        tab.selected.insert(path.clone());
        Arc::make_mut(&mut tab.entries).push(crate::filesystem::Entry {
            path,
            is_dir: false,
            is_symlink: false,
            size: 5,
            modified: None,
        });
    }
    tab.visible = vec![1];
    retain_visible_selection(&mut tab);
    assert_eq!(tab.selected.len(), 1);
    assert!(tab.selected.contains(&tab.entries[1].path));
    assert!(!tab.selected.contains(&tab.entries[0].path));
}

#[test]
fn empty_folder_view_does_not_need_name_index_or_filter_allocations() {
    let names = crate::file_view::FoldedNames::default();
    let config = Config::default();
    assert!(
        project_local_view(&[], &names, "", false, &config, &AtomicBool::new(false))
            .unwrap()
            .is_empty()
    );
    assert!(project_local_view(&[], &names, "", false, &config, &AtomicBool::new(true)).is_none());
}

#[test]
fn large_folder_projection_sorts_100k_without_disk_access() {
    let mut entries = Vec::with_capacity(100_000);
    for index in (0..100_000).rev() {
        let name = format!("file{index}.txt");
        entries.push(crate::filesystem::Entry {
            path: PathBuf::from("/synthetic").join(&name),
            is_dir: false,
            is_symlink: false,
            size: index,
            modified: None,
        });
    }
    let entries = Arc::new(entries);
    let folded = crate::file_view::FoldedNames::from_entries(&entries);
    let shared = Arc::clone(&entries);
    assert!(
        Arc::ptr_eq(&entries, &shared),
        "workers share the scan allocation"
    );
    let config = Config::default();
    let visible = project_local_view(
        &shared,
        &folded,
        "file",
        false,
        &config,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(visible.len(), 100_000);
    assert_eq!(shared[visible[0]].name(), "file0.txt");
    assert_eq!(shared[visible[99_999]].name(), "file99999.txt");
    assert!(
        project_local_view(
            &shared,
            &folded,
            "file",
            false,
            &config,
            &AtomicBool::new(true),
        )
        .is_none()
    );
}

#[test]
fn equivalent_casefolded_names_keep_directory_order_in_both_sort_directions() {
    let entries: Vec<_> = ["a.txt", "A.txt", "b.txt", "a.TXT"]
        .iter()
        .map(|name| crate::filesystem::Entry {
            path: PathBuf::from("/synthetic").join(name),
            is_dir: false,
            is_symlink: false,
            size: 0,
            modified: None,
        })
        .collect();
    let folded = crate::file_view::FoldedNames::from_entries(&entries);
    let mut config = Config::default();
    let cancelled = AtomicBool::new(false);
    assert_eq!(
        project_local_view(&entries, &folded, "", false, &config, &cancelled).unwrap(),
        vec![0, 1, 3, 2]
    );
    config.descending = true;
    assert_eq!(
        project_local_view(&entries, &folded, "", false, &config, &cancelled).unwrap(),
        vec![2, 0, 1, 3]
    );
}

#[test]
fn stale_view_results_cannot_replace_newer_filter_or_scan() {
    let mut tab = Tab::new(81, PathBuf::from("/synthetic"));
    tab.view_pending = true;
    tab.view_revision = 4;
    tab.generation = 5;
    let result = ViewResult {
        tab: 81,
        scan_generation: 5,
        revision: 4,
        visible: vec![0],
    };
    assert!(tab.accepts_view_result(&result));
    tab.view_revision += 1;
    assert!(!tab.accepts_view_result(&result));
    tab.view_revision -= 1;
    tab.generation += 1;
    assert!(!tab.accepts_view_result(&result));
    tab.generation -= 1;
    tab.view_cancel.store(true, Ordering::Relaxed);
    assert!(!tab.accepts_view_result(&result));
    tab.cancel_view();
    assert!(!tab.accepts_view_result(&result));
}

#[test]
fn deferred_selection_only_restores_visible_paths() {
    let mut tab = Tab::new(12, PathBuf::from("/synthetic"));
    tab.entries = Arc::new(vec![
        crate::filesystem::Entry {
            path: "/synthetic/visible".into(),
            is_dir: false,
            is_symlink: false,
            size: 0,
            modified: None,
        },
        crate::filesystem::Entry {
            path: "/synthetic/hidden".into(),
            is_dir: false,
            is_symlink: false,
            size: 0,
            modified: None,
        },
    ]);
    tab.view_saved_selection = Some(BTreeSet::from([
        PathBuf::from("/synthetic/visible"),
        PathBuf::from("/synthetic/hidden"),
    ]));
    tab.pending_reveal.insert("/synthetic/hidden".into());
    assert_eq!(commit_local_view(&mut tab, vec![0]), 1);
    assert_eq!(
        tab.selected,
        BTreeSet::from([PathBuf::from("/synthetic/visible")])
    );
    assert!(tab.pending_reveal.is_empty());
    assert!(tab.view_saved_selection.is_none());
}

#[test]
fn split_view_resolves_stable_ids_after_tab_reordering_and_closure() {
    let mut tabs = vec![
        Tab::new(11, "/first".into()),
        Tab::new(22, "/second".into()),
        Tab::new(33, "/third".into()),
    ];
    assert_eq!(resolve_split_tabs(&tabs, Some((11, 33))), Some((0, 2)));
    tabs.swap(0, 2);
    assert_eq!(resolve_split_tabs(&tabs, Some((11, 33))), Some((2, 0)));
    assert_eq!(resolve_split_tabs(&tabs, Some((11, 11))), None);
    tabs.retain(|tab| tab.id != 33);
    assert_eq!(resolve_split_tabs(&tabs, Some((11, 33))), None);
}

#[test]
fn duplicated_tab_retains_navigation_but_isolates_background_work() {
    let mut original = Tab::new(3, PathBuf::from("/offline"));
    original.visit(Location::parse("smb://nas/secret".into()).unwrap());
    original
        .back
        .push(Location::Local(PathBuf::from("/history")));
    original
        .forward
        .push(Location::Local(PathBuf::from("/forward")));
    original.query = "draft".into();
    original.recursive_search = true;
    original.content_search = true;
    original.generation = 5;
    original.selected.insert(PathBuf::from("/old-selection"));

    let duplicate = TabSnapshot::capture(&original).restore(19);
    assert_eq!(duplicate.id, 19);
    assert_eq!(duplicate.location(), original.location());
    assert_eq!(duplicate.back, original.back);
    assert_eq!(duplicate.forward, original.forward);
    assert_eq!(duplicate.query, "draft");
    assert!(duplicate.recursive_search);
    assert!(duplicate.content_search);
    assert!(duplicate.entries.is_empty());
    assert!(duplicate.selected.is_empty());
    assert_eq!(duplicate.generation, 0);
    assert!(!Arc::ptr_eq(&duplicate.scan_cancel, &original.scan_cancel));
    assert!(!Arc::ptr_eq(
        &duplicate.remote_preview_cancel,
        &original.remote_preview_cancel
    ));
    original.cancel_scan();
    assert!(!duplicate.scan_cancel.load(Ordering::Relaxed));
}

#[test]
fn tab_snapshot_preserves_non_utf8_local_paths_without_serializing_them() {
    use std::os::unix::ffi::OsStringExt;
    let path = PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/\xff".to_vec()));
    let original = Tab::new(1, path.clone());
    let restored = TabSnapshot::capture(&original).restore(2);
    assert_eq!(restored.path, path);
    assert_eq!(restored.location(), original.location());
}

#[test]
fn swapping_tabs_keeps_active_identity_including_inactive_moves() {
    assert_eq!(active_after_swap(0, 0, 1), 1);
    assert_eq!(active_after_swap(1, 0, 1), 0);
    assert_eq!(active_after_swap(2, 0, 1), 2);
    assert_eq!(active_after_swap(2, 1, 3), 2);
    assert_eq!(active_after_swap(3, 1, 3), 1);
}

#[test]
fn remote_tab_scan_tokens_reject_superseded_results() {
    let mut tab = Tab::new(5, PathBuf::from("/local"));
    tab.remote_uri = Some("smb://nas/share".into());
    tab.generation = 1;
    let old = tab.next_scan_token();
    tab.generation = 2;
    assert!(tab.accepts_scan_result(5, 2));
    let _new = tab.next_scan_token();
    tab.generation = 3;
    assert!(old.load(Ordering::Relaxed));
    assert!(!tab.accepts_scan_result(5, 2));
    assert!(!tab.accepts_scan_result(4, 2));
}

#[test]
fn remote_preview_results_cannot_survive_new_selection_or_navigation() {
    let mut tab = Tab::new(5, PathBuf::from("/local"));
    tab.visit(Location::parse("smb://nas/share".into()).unwrap());
    let first = tab.next_remote_preview_token("smb://nas/share/a.txt".into());
    let generation = tab.remote_preview_generation;
    assert!(tab.accepts_remote_preview(5, generation, "smb://nas/share/a.txt"));
    assert!(!tab.accepts_remote_preview(7, generation, "smb://nas/share/a.txt"));
    let second = tab.next_remote_preview_token("smb://nas/share/b.txt".into());
    assert!(first.load(Ordering::Relaxed));
    assert!(!tab.accepts_remote_preview(5, generation, "smb://nas/share/a.txt"));
    tab.visit(Location::Local("/another".into()));
    assert!(second.load(Ordering::Relaxed));
    assert!(tab.remote_preview_uri.is_none());
}

#[test]
fn a_new_network_tab_does_not_inherit_local_history_or_selection() {
    let mut tab = Tab::new(42, PathBuf::from("/local-fallback"));
    tab.set_location(Location::parse("smb://nas/share/Documents".into()).unwrap());
    assert_eq!(tab.remote_uri.as_deref(), Some("smb://nas/share/Documents"));
    assert!(tab.back.is_empty());
    assert!(tab.forward.is_empty());
    assert!(tab.selected.is_empty());
    assert!(tab.entries.is_empty());
    assert_eq!(tab.path, PathBuf::from("/local-fallback"));
}

#[test]
fn one_history_tracks_local_and_network_steps_in_order() {
    let mut tab = Tab::new(5, PathBuf::from("/local"));
    let network = Location::parse("smb://nas/share".into()).unwrap();
    tab.visit(network.clone());
    tab.visit(Location::Local("/elsewhere".into()));
    assert_eq!(tab.location(), Location::Local("/elsewhere".into()));

    assert!(tab.travel(true));
    assert_eq!(tab.location(), network);
    assert!(tab.travel(true));
    assert_eq!(tab.location(), Location::Local("/local".into()));
    assert!(!tab.travel(true));
    assert!(tab.travel(false));
    assert!(tab.remote_uri.is_some());
    tab.visit(Location::Local("/new".into()));
    assert!(!tab.travel(false));
    assert_eq!(tab.location(), Location::Local("/new".into()));
}

#[test]
fn properties_snapshot_reports_file_metadata_without_ui_state() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let snapshot = read_property_snapshot(&file).unwrap();
    assert!(!snapshot.is_symlink);
    assert!(snapshot.lines.iter().any(|(key, _)| key == "Type"));
    assert!(snapshot.lines.iter().any(|(key, _)| key == "Size"));
    #[cfg(unix)]
    assert_eq!(snapshot.mode.len(), 3);
}

#[test]
fn properties_dialog_limits_keep_close_button_visible() {
    for (width, height) in [(680.0, 440.0), (800.0, 600.0), (1920.0, 1080.0)] {
        let (max_width, max_height, body_height) =
            properties_dialog_limits(Vec2::new(width, height));
        assert!(max_width <= width - 20.0);
        assert!(max_height <= height - 24.0);
        assert!(body_height + 96.0 <= max_height);
        assert!(body_height <= 480.0);
    }
}

#[test]
fn property_dialog_ignores_superseded_and_other_path_results() {
    let path = PathBuf::from("/selected/file");
    let mut dialog = Some(Dialog::Properties {
        path: path.clone(),
        mode: String::new(),
        owner: String::new(),
        group: String::new(),
        attribute_name: "user.".into(),
        attribute_value: String::new(),
        acl_user: String::new(),
        acl_permissions: "r--".into(),
        generation: 8,
        details: None,
        analysis: None,
        verify_hash: String::new(),
    });
    let result = || PropertySnapshot {
        lines: vec![("Type".into(), "File".into())],
        metadata: std::fs::metadata(std::env::temp_dir()).unwrap(),
        mode: "644".into(),
        owner: "1000".into(),
        group: "1000".into(),
        is_symlink: false,
        is_dir: false,
    };
    accept_property_result(
        &mut dialog,
        PropertyResult {
            generation: 7,
            path: path.clone(),
            result: Ok(result()),
        },
    );
    accept_property_result(
        &mut dialog,
        PropertyResult {
            generation: 8,
            path: PathBuf::from("/another/file"),
            result: Ok(result()),
        },
    );
    assert!(matches!(
        &dialog,
        Some(Dialog::Properties { details: None, mode, .. }) if mode.is_empty()
    ));
    accept_property_result(
        &mut dialog,
        PropertyResult {
            generation: 8,
            path,
            result: Ok(result()),
        },
    );
    assert!(matches!(
        &dialog,
        Some(Dialog::Properties { details: Some(Ok(_)), mode, .. }) if mode == "644"
    ));
}

#[test]
fn terminal_launcher_preserves_directory_path_and_uses_known_flags() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStringExt;

    // Non-UTF-8 bytes, whitespace, quotes and punctuation must never be
    // shell-interpreted, lossy-converted or split into multiple arguments.
    let folder = PathBuf::from(OsString::from_vec(
        b"/tmp/RiceField folder's $dollars/\xff".to_vec(),
    ));
    for (program, prefix) in [
        ("xdg-terminal-exec", "--dir="),
        ("xfce4-terminal", "--working-directory="),
        ("foot", "--working-directory="),
        ("kitty", "--directory="),
        ("konsole", "--workdir="),
    ] {
        let command = super::terminal_command(program, &folder);
        assert_eq!(command.get_program(), OsStr::new(program));
        assert_eq!(command.get_current_dir(), Some(folder.as_path()));
        let mut expected = OsString::from(prefix);
        expected.push(folder.as_os_str());
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec![expected.as_os_str()]
        );
    }
    let generic = super::terminal_command("x-terminal-emulator", &folder);
    assert_eq!(generic.get_current_dir(), Some(folder.as_path()));
    assert_eq!(generic.get_args().count(), 0);
}

#[test]
fn name_dialog_actions_keep_the_original_paths() {
    let parent = PathBuf::from("/initial/folder");
    let source = parent.join("old.txt");

    assert!(matches!(
        NameMode::Folder(parent.clone()).action("new".into()),
        Action::NewFolder { parent: target, name }
            if target == parent && name == "new"
    ));
    assert!(matches!(
        NameMode::File(parent.clone()).action("file.txt".into()),
        Action::NewFile { parent: target, name }
            if target == parent && name == "file.txt"
    ));
    assert!(matches!(
        NameMode::Rename(source.clone()).action("renamed.txt".into()),
        Action::Rename { source: target, name }
            if target == source && name == "renamed.txt"
    ));
}

#[test]
fn pending_search_in_an_inactive_tab_wakes_the_ui_on_time() {
    let now = Instant::now();
    let active = Tab::new(1, PathBuf::from("/active"));
    let mut inactive = Tab::new(2, PathBuf::from("/inactive"));
    inactive.search_pending = Some(now - Duration::from_millis(200));
    assert_eq!(
        next_search_repaint_delay(&[active, inactive], now),
        Some(Duration::from_millis(150))
    );

    let mut overdue = Tab::new(3, PathBuf::from("/overdue"));
    overdue.search_pending = Some(now - Duration::from_millis(400));
    assert_eq!(
        next_search_repaint_delay(&[overdue], now),
        Some(Duration::ZERO)
    );
}

#[test]
fn replacing_tab_scan_token_cancels_old_worker_only() {
    let mut tab = Tab::new(9, PathBuf::from("/somewhere"));
    let old = tab.scan_cancel.clone();
    let current = tab.next_scan_token();
    assert!(old.load(Ordering::Relaxed));
    assert!(!current.load(Ordering::Relaxed));
    assert!(tab.accepts_scan_result(9, 0));
    let subsequent = tab.next_scan_token();
    assert!(current.load(Ordering::Relaxed));
    assert!(!subsequent.load(Ordering::Relaxed));
    assert!(!tab.accepts_scan_result(1, 0));
    assert!(!tab.accepts_scan_result(9, 1));
    tab.cancel_scan();
    assert!(!tab.accepts_scan_result(9, 0));
}

#[test]
fn partially_failed_cut_keeps_only_unmoved_files_on_clipboard() {
    let items = [
        ItemResult {
            source: PathBuf::from("/original/moved.txt"),
            target: Some(PathBuf::from("/target/moved.txt")),
            state: ItemState::Completed,
            detail: None,
        },
        ItemResult {
            source: PathBuf::from("/original/failed.txt"),
            target: None,
            state: ItemState::Failed,
            detail: Some("device disconnected".into()),
        },
        ItemResult {
            source: PathBuf::from("/original/unstarted.txt"),
            target: None,
            state: ItemState::NotStarted,
            detail: None,
        },
    ];
    assert_eq!(
        remaining_cut_paths(&items),
        Some(vec![
            PathBuf::from("/original/failed.txt"),
            PathBuf::from("/original/unstarted.txt")
        ])
    );
}

#[test]
fn source_retained_copy_consumes_cut_intent_without_hiding_failed_items() {
    let copied = ItemResult {
        source: PathBuf::from("/original/kept.txt"),
        target: Some(PathBuf::from("/destination/kept.txt")),
        state: ItemState::CopiedSourceRetained,
        detail: Some("Original retained".into()),
    };
    let failed = ItemResult {
        source: PathBuf::from("/original/failed.txt"),
        target: None,
        state: ItemState::Failed,
        detail: None,
    };
    assert_eq!(
        remaining_cut_paths(std::slice::from_ref(&copied)),
        Some(vec![])
    );
    assert_eq!(
        remaining_cut_paths(&[copied.clone(), failed]),
        Some(vec![PathBuf::from("/original/failed.txt")])
    );
    assert_eq!(ItemCounts::from_items(&[copied]).retained, 1);
}

#[test]
fn stale_desktop_cut_cannot_replay_completed_sources() {
    let original = vec![
        PathBuf::from("/source/moved"),
        PathBuf::from("/source/pending"),
    ];
    let internal = Clipboard {
        paths: vec![original[1].clone()],
        cut: true,
    };
    let chosen = choose_paste_clipboard(
        Some(clipboard::Files {
            paths: original.clone(),
            cut: true,
        }),
        Some(internal),
        Some(&original),
    )
    .unwrap();
    assert_eq!(chosen.paths, vec![original[1].clone()]);
    let fresh = choose_paste_clipboard(
        Some(clipboard::Files {
            paths: vec![PathBuf::from("/external/new")],
            cut: false,
        }),
        Some(chosen),
        Some(&original),
    )
    .unwrap();
    assert_eq!(fresh.paths, vec![PathBuf::from("/external/new")]);
    assert!(!fresh.cut);
}

#[test]
fn delayed_paste_cannot_target_an_old_tab_or_expired_read() {
    let now = Instant::now();
    let mut tab = Tab::new(5, PathBuf::from("/initial"));
    let pending = PendingPaste {
        id: 1,
        revision: 9,
        tab_id: tab.id,
        tab_generation: tab.generation,
        destination: tab.path.clone(),
        mode: PasteMode::Immediate,
        started: now,
    };
    assert!(pending.is_current(9, &tab, now));
    assert!(!pending.is_current(9, &tab, now + CLIPBOARD_WAIT));
    assert!(!pending.is_current(10, &tab, now));
    tab.generation += 1;
    assert!(!pending.is_current(9, &tab, now));
    tab.generation -= 1;
    tab.path = PathBuf::from("/other");
    assert!(!pending.is_current(9, &tab, now));
}

#[test]
fn failed_cut_with_no_completed_items_keeps_original_clipboard() {
    let items = [ItemResult {
        source: PathBuf::from("/original/failed.txt"),
        target: None,
        state: ItemState::Failed,
        detail: None,
    }];
    assert_eq!(remaining_cut_paths(&items), None);
}

#[test]
fn transfer_metrics_show_average_rate_and_reasonable_eta() {
    let progress = Progress {
        transferred: 4 * 1024 * 1024,
        total: 16 * 1024 * 1024,
        current: PathBuf::from("/file"),
        phase: "Copying",
    };
    let details = transfer_progress_details(&progress, Duration::from_secs(2));
    assert!(details.contains("4.0 MiB / 16.0 MiB"));
    assert!(details.contains("2.0 MiB/s avg"));
    assert!(details.contains("~6s remaining"));
}

#[test]
fn transfer_metrics_hide_unreliable_rate_before_first_second() {
    let progress = Progress {
        transferred: 0,
        total: 0,
        current: PathBuf::from("/empty"),
        phase: "Copying",
    };
    let details = transfer_progress_details(&progress, Duration::from_millis(200));
    assert!(details.contains("0 B transferred"));
    assert!(!details.contains("/s avg"));
    assert!(!details.contains("remaining"));
    assert_eq!(elapsed_label(Duration::from_secs(71)), "1m 11s");
    assert_eq!(elapsed_label(Duration::from_secs(3661)), "1h 01m");
}

#[test]
fn item_progress_uses_counts_not_bytes_or_byte_eta() {
    for phase in ["Trashing", "Deleting", "Renaming", "Linking"] {
        let progress = Progress {
            transferred: 2,
            total: 3,
            current: PathBuf::from("/file"),
            phase,
        };
        let details = transfer_progress_details(&progress, Duration::from_secs(15));
        assert!(details.contains("2 / 3 items"));
        assert!(details.contains("15s elapsed"));
        assert!(!details.contains("/s avg"));
        assert!(!details.contains("remaining"));
    }
}

#[test]
fn atomic_theme_replacement_changes_fingerprint_even_with_same_length() {
    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "ricefield-theme-fingerprint-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir(&directory).unwrap();
    let target = directory.join("profile.toml");
    let next = directory.join(".profile-next.toml");
    fs::write(&target, b"a = 1\n").unwrap();
    let old = Explorer::theme_file_fingerprint(&target).unwrap();
    fs::write(&next, b"a = 2\n").unwrap();
    fs::rename(&next, &target).unwrap();
    let updated = Explorer::theme_file_fingerprint(&target).unwrap();
    assert_eq!(old.1, updated.1);
    assert_ne!(old, updated);
    fs::remove_file(target).unwrap();
    fs::remove_dir(directory).unwrap();
}

#[test]
fn periodic_refresh_uses_relaxed_30s_interval_when_all_local_tabs_watched() {
    assert_eq!(
        super::periodic_refresh_interval(true, true),
        Duration::from_secs(30)
    );
    assert_eq!(
        super::periodic_refresh_interval(false, true),
        Duration::from_secs(30)
    );
    assert_eq!(
        super::periodic_refresh_interval(true, false),
        Duration::from_secs(3)
    );
    assert_eq!(
        super::periodic_refresh_interval(false, false),
        Duration::from_secs(15)
    );
}

#[test]
fn inline_rename_selects_stem_only_for_non_dotfile_regular_files() {
    assert_eq!(super::inline_rename_selection_chars("photo.png", false), 5);
    assert_eq!(
        super::inline_rename_selection_chars("archive.tar.gz", false),
        11
    );
    assert_eq!(super::inline_rename_selection_chars("README", false), 6);
    assert_eq!(super::inline_rename_selection_chars(".bashrc", false), 7);
    assert_eq!(
        super::inline_rename_selection_chars(".config.toml", false),
        12
    );
    assert_eq!(super::inline_rename_selection_chars("folder.v1", true), 9);
    assert_eq!(super::inline_rename_selection_chars("café.txt", false), 4);
}

#[test]
fn immediate_subfolders_sorts_filters_hidden_and_caps_at_40() {
    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ricefield-breadcrumb-dirs-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("regular.txt"), b"x").unwrap();
    fs::create_dir(root.join(".hidden_dir")).unwrap();
    for i in 0..45 {
        fs::create_dir(root.join(format!("dir_{i:02}"))).unwrap();
    }
    let visible = super::immediate_subfolders(&root, false);
    assert_eq!(visible.len(), 40);
    assert_eq!(visible[0].0, "dir_00");
    assert_eq!(visible[39].0, "dir_39");
    assert!(visible.iter().all(|(name, _)| !name.starts_with('.')));

    let with_hidden = super::immediate_subfolders(&root, true);
    assert_eq!(with_hidden.len(), 40);
    assert_eq!(with_hidden[0].0, ".hidden_dir");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn compute_volume_usage_skips_network_volumes_and_bounds_local_ratios() {
    let volumes = vec![
        crate::filesystem::MountedVolume {
            path: PathBuf::from("/"),
            network: false,
        },
        crate::filesystem::MountedVolume {
            path: PathBuf::from("/nonexistent-network-mount"),
            network: true,
        },
    ];
    let usage = super::compute_volume_usage(&volumes);
    if let Some(&root_ratio) = usage.get(Path::new("/")) {
        assert!((0.0..=1.0).contains(&root_ratio));
    }
    assert!(!usage.contains_key(Path::new("/nonexistent-network-mount")));
}
