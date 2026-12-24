use crate::{
    active_recipe,
    aqua::{self, AquaAction, AquaContext},
    archive,
    chromeos::{self, FilesAction, FilesContext, FilesNavIcon},
    classic98::{self, ClassicAction, ClassicContext, TreeIcon},
    clipboard,
    config::{self, Config},
    custom_actions::{self, CustomAction},
    desktop, dir_watch, discovery, duplicates,
    file_view::{self, natural_cmp},
    filesystem::{self, Action, ConflictPolicy, Entry, Progress},
    finder::{self, FinderAction, FinderContext, FinderNavIcon},
    folder_tree::FolderTree,
    i18n,
    journal::{self, Inspection as JournalInspection, State as JournalState},
    keyring, launch,
    location::Location,
    metadata, network_mounts, network_page, open_with,
    operation_queue::OperationQueue,
    portal, preview, remote_download, remote_upload, remote_upload_journal, remote_upload_sftp,
    remote_upload_smb,
    shell_components::{self, ToolbarAction},
    shell_renderer::{self, DiffStatus, FileCellLayout, shorten},
    tags,
    theme::{
        BUILTIN_IDS, ChromeComponent, RELEASED_IDS, ShellKind, SidebarPosition, SidebarSection,
        Theme,
    },
    theme_editor::{self, ThemeEditor},
    theme_events,
    thumbnail::ThumbnailManager,
    transfer_history, trash_view,
    volume::{self, MountCredentials, VolumeAction},
    win10::{self, RibbonAction, RibbonContext, RibbonPage},
};
use eframe::egui::{self, Align2, Color32, Key, Modifiers, Pos2, Rect, Vec2};
use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    fs,
    hash::{Hash, Hasher},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

pub(crate) mod native;
pub(crate) use native::dress;

/// What the first frame needs: settings, look and window frame belong together.
pub struct Startup {
    config: Config,
    theme: Theme,
    theme_file: Option<PathBuf>,
    status: Option<(String, bool)>,
}

impl Startup {
    /// Explicit command line choices win, then the running RiceBowl session
    /// (unless the user fixed a look), then the saved look.
    pub fn new(selected: Option<String>, theme_file: Option<PathBuf>) -> Self {
        let config = Config::load();
        let session = (selected.is_none() && theme_file.is_none() && config.follow_rice)
            .then(native::menus::session_profile)
            .flatten();
        let selected = selected.or_else(|| {
            (theme_file.is_none() && config.follow_rice)
                .then(session_theme_id)
                .flatten()
        });
        let theme_file = theme_file.or_else(|| session.clone()).or_else(|| {
            // CLI overrides saved themes; only editor-owned files inside the
            // user config directory are restored automatically.
            if selected.is_some() {
                return None;
            }
            let saved = config.custom_theme_file.as_ref()?;
            let root = config::config_file().parent()?.join("themes");
            (saved.parent() == Some(root.as_path())
                && saved.extension().is_some_and(|ext| ext == "toml"))
            .then(|| saved.clone())
        });
        // Never open a user-selected TOML path during GUI construction: a
        // disconnected mount or hung FUSE file must not block the first frame.
        // The session profile is RiceBowl's own small file on the local
        // runtime directory; reading it now avoids a flash of another look.
        let (mut theme, mut status) = starting_theme(
            startup_theme_id(&config.theme, selected.as_deref()),
            theme_file.is_some(),
        );
        if let Some(profile) = session
            .as_deref()
            .and_then(|file| Theme::from_file(file).ok())
        {
            theme = reconcile_with_live_rice(profile, active_recipe::live_theme_id());
            status = None;
        }
        Self {
            config,
            theme,
            theme_file,
            status,
        }
    }

    /// The look a portal file picker opens in: the same choice as a new
    /// window (command line aside), so it follows the running rice.
    pub fn picker_theme() -> Theme {
        Self::new(None, None).theme
    }

    /// Native shells draw their own title bar.
    pub fn draws_frame(&self) -> bool {
        native::Skin::of(&self.theme).is_some()
    }
}

/// RiceBowl names its rice to every program it starts. Order: explicit
/// `RICEBOWL_RICE`/`RICEBOWL_THEME`, the live `.active-recipe` selection, then
/// the (possibly stale) `RICEBOWL_DE_RECIPE`. The session profile file sits
/// between the last two and is handled by the caller.
fn session_theme_id() -> Option<String> {
    session_theme_id_from(|key| std::env::var(key).ok(), active_recipe::read_active)
}

fn session_theme_id_from(
    env: impl Fn(&str) -> Option<String>,
    read: impl Fn(&Path) -> Option<String>,
) -> Option<String> {
    ["RICEBOWL_RICE", "RICEBOWL_THEME"]
        .into_iter()
        .find_map(|key| crate::theme::ricebowl_id(&env(key)?))
        .or_else(|| active_recipe::live_theme_id_from(&env, read))
        .or_else(|| {
            let recipe = env("RICEBOWL_DE_RECIPE")?;
            crate::theme::ricebowl_id(&recipe).or_else(|| active_recipe::theme_for_recipe(&recipe))
        })
        .map(str::to_owned)
}

/// A session profile only decorates the look the live selection names: a
/// profile for another base look (stale, or Phantom's colour handoff) yields
/// to the bundled look of the live rice.
fn reconcile_with_live_rice(theme: Theme, live: Option<&'static str>) -> Theme {
    match live {
        Some(id) if theme.id != id => Theme::builtin(id).unwrap_or(theme),
        _ => theme,
    }
}

/// The button release that a compositor grab (window move, resize, drag) kept
/// for itself, so egui does not believe the button is still down.
pub(crate) fn push_release(raw_input: &mut egui::RawInput) {
    raw_input.events.push(egui::Event::PointerButton {
        // Off-window position: the release must never count as a click.
        pos: Pos2::new(-10_000.0, -10_000.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::default(),
    });
}

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(350);
const FOREGROUND_REFRESH_INTERVAL: Duration = Duration::from_secs(3);
const BACKGROUND_REFRESH_INTERVAL: Duration = Duration::from_secs(15);
const NETWORK_CHECK_INTERVAL: Duration = Duration::from_secs(20);
const MAX_RECENT_OPERATIONS: usize = transfer_history::MAX_RECORDS;
const CLIPBOARD_WAIT: Duration = Duration::from_secs(2);
const MAX_CLOSED_TABS: usize = 16;

/// Fingerprint a set of recovery warnings without persisting source paths,
/// credentials, or journal payloads into the preferences file. A new record,
/// state transition, scan failure or warning changes the digest and restores
/// the notification. Sorting avoids repeated popups after equivalent rescans.
fn recovery_notice_digest(items: impl IntoIterator<Item = String>) -> Option<String> {
    let mut items: Vec<_> = items.into_iter().collect();
    if items.is_empty() {
        return None;
    }
    items.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for item in items {
        item.hash(&mut hasher);
    }
    Some(format!("{:016x}", hasher.finish()))
}

fn recovery_notice_visible(current: Option<&str>, hidden: Option<&str>) -> bool {
    current.is_some() && current != hidden
}

/// RiceBowl already sends file events. Keep a periodic safety scan but
/// avoid scheduling filesystem metadata workers every three seconds when the
/// watcher is healthy; restore the fast fallback if the watch is lost.
fn profile_poll_interval(watcher_active: bool) -> Duration {
    if watcher_active {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(3)
    }
}

fn refresh_interval(focused: bool) -> Duration {
    if focused {
        FOREGROUND_REFRESH_INTERVAL
    } else {
        BACKGROUND_REFRESH_INTERVAL
    }
}

fn periodic_refresh_interval(focused: bool, all_local_watched: bool) -> Duration {
    if all_local_watched {
        Duration::from_secs(30)
    } else {
        refresh_interval(focused)
    }
}

fn compute_volume_usage(volumes: &[filesystem::MountedVolume]) -> HashMap<PathBuf, f32> {
    let mut usage = HashMap::new();
    for vol in volumes {
        if !vol.network
            && let Some((free, total)) = filesystem::volume_space_info(&vol.path)
            && total > 0
        {
            let used = total.saturating_sub(free);
            usage.insert(
                vol.path.clone(),
                (used as f32 / total as f32).clamp(0.0, 1.0),
            );
        }
    }
    usage
}

/// Free and total bytes of each mounted volume. Only call it with volumes
/// that answer: the question blocks on a silent server.
fn compute_volume_space<'a>(
    paths: impl Iterator<Item = &'a PathBuf>,
) -> HashMap<PathBuf, (u64, u64)> {
    paths
        .filter_map(|path| Some((path.clone(), filesystem::volume_space_info(path)?)))
        .filter(|(_, (_, total))| *total > 0)
        .collect()
}

fn immediate_subfolders(path: &Path, show_hidden: bool) -> Vec<(String, PathBuf)> {
    let Ok(read_dir) = fs::read_dir(path) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    for entry in read_dir.flatten().take(512) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let child_path = entry.path();
        let is_dir = entry
            .file_type()
            .map(|ft| ft.is_dir() || (ft.is_symlink() && child_path.is_dir()))
            .unwrap_or(false);
        if is_dir {
            dirs.push((name, child_path));
        }
    }
    dirs.sort_by(|a, b| natural_cmp(&a.0.to_lowercase(), &b.0.to_lowercase()));
    dirs.truncate(40);
    dirs
}

fn inline_rename_selection_chars(name: &str, is_dir: bool) -> usize {
    if !is_dir
        && !name.starts_with('.')
        && let Some(dot) = name.rfind('.')
    {
        return name[..dot].chars().count();
    }
    name.chars().count()
}

fn inline_rename_rect(rect: Rect, theme: &Theme, compact_view: bool) -> Rect {
    let shell = theme.shell_kind();
    if matches!(shell, ShellKind::Chromeos | ShellKind::Aqua) {
        let left = rect.left() + 46.0;
        let right = (rect.left() + rect.width() * 0.75 - 8.0)
            .max(rect.left() + 120.0)
            .min(rect.right() - 4.0)
            .max(left + 20.0);
        let height = 22.0_f32.min((rect.height() - 4.0).max(16.0));
        let center_y = rect.center().y - 8.0;
        Rect::from_min_max(
            Pos2::new(left, center_y - height * 0.5),
            Pos2::new(right, center_y + height * 0.5),
        )
    } else {
        let left = rect.left() + 40.0;
        let right_edge = if compact_view || rect.width() < 470.0 {
            rect.right() - 6.0
        } else {
            (rect.left() + rect.width() * 0.50 - 6.0).max(rect.left() + 120.0)
        };
        let right = right_edge.min(rect.right() - 6.0).max(left + 20.0);
        let height = 24.0_f32.min((rect.height() - 2.0).max(18.0));
        let center_y = rect.center().y;
        Rect::from_min_max(
            Pos2::new(left, center_y - height * 0.5),
            Pos2::new(right, center_y + height * 0.5),
        )
    }
}

const SHORTCUT_GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "Navigation",
        &[
            ("Ctrl+L", "Focus address bar"),
            ("Alt+Left / Alt+Right", "Back / Forward"),
            ("Alt+Up / Backspace", "Parent folder"),
            ("Alt+Home", "Home folder"),
            ("Enter", "Open selected item"),
            ("Arrows / Home / End", "Move selection"),
            ("PageUp / PageDown", "Jump 10 rows"),
            ("F5 / Ctrl+R", "Refresh folder"),
        ],
    ),
    (
        "Files & Edit",
        &[
            ("Ctrl+N", "New folder"),
            ("F2", "Rename / batch rename"),
            ("Ctrl+C / Ctrl+Shift+C", "Copy / Copy paths"),
            ("Ctrl+X / Ctrl+V", "Cut / Paste"),
            ("Ctrl+D", "Duplicate selection"),
            ("Ctrl+Shift+D", "Drag to another app"),
            ("Ctrl+Z", "Undo last reversible action"),
            (
                "Delete / Shift+Delete",
                "Move to Trash / Delete permanently",
            ),
            ("Ctrl+A / Ctrl+I / Ctrl+S", "Select all / Invert / Pattern"),
            ("Alt+Enter", "Properties"),
            ("Space", "Quick Look preview"),
        ],
    ),
    (
        "View & Zoom",
        &[
            ("Ctrl+F", "Focus search / filter"),
            ("Ctrl+H", "Toggle hidden files"),
            ("F9", "Toggle sidebar"),
            ("Ctrl++ / Ctrl+- / Ctrl+0", "Zoom in / out / reset"),
            ("Escape", "Close preview or dialog"),
        ],
    ),
    (
        "Tabs & Split",
        &[
            ("Ctrl+T / Ctrl+Shift+T", "New tab / Reopen closed tab"),
            ("Ctrl+W", "Close current tab"),
            ("Ctrl+PageUp / PageDown", "Previous / next tab"),
            ("Ctrl+Shift+PageUp / PageDown", "Move tab left / right"),
            ("F3", "Toggle split view"),
            ("Ctrl+Shift+N", "Open in new window"),
        ],
    ),
    (
        "Tools & Dialogs",
        &[("F1", "Keyboard shortcuts"), ("F4", "Open terminal here")],
    ),
];

/// Keep folder paths as individual OS arguments: no shell, escaping or UTF-8
/// conversion. Some terminal servers ignore the child's inherited cwd, so
/// pass their explicit directory flag where supported.
fn terminal_command(program: &str, folder: &Path) -> Command {
    let mut command = Command::new(program);
    command.current_dir(folder);
    let directory_option = match program {
        "xdg-terminal-exec" => Some("--dir="),
        "xfce4-terminal" | "gnome-terminal" | "foot" | "alacritty" | "tilix" => {
            Some("--working-directory=")
        }
        "kitty" => Some("--directory="),
        "konsole" => Some("--workdir="),
        _ => None,
    };
    if let Some(prefix) = directory_option {
        let mut argument = std::ffi::OsString::from(prefix);
        argument.push(folder.as_os_str());
        command.arg(argument);
    }
    command
}

fn launch_terminal_here(folder: &Path) -> std::io::Result<&'static str> {
    if !fs::metadata(folder)?.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            "selected location is not a directory",
        ));
    }
    // Prefer an XDG-configured default. On systems without xdg-terminal-exec,
    // try XFCE/Debian defaults and other common Linux terminals.
    for program in [
        "xdg-terminal-exec",
        "xfce4-terminal",
        "x-terminal-emulator",
        "foot",
        "kitty",
        "alacritty",
        "gnome-terminal",
        "konsole",
        "tilix",
        "xterm",
    ] {
        match terminal_command(program, folder).spawn() {
            Ok(_) => return Ok(program),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "no supported terminal emulator found in PATH",
    ))
}

/// Render saved network addresses as useful human labels, not full protocol URIs.
fn network_favorite_label(uri: &str) -> String {
    let rest = uri.split_once("://").map_or(uri, |(_, rest)| rest);
    let (server, path) = rest.split_once('/').unwrap_or((rest, ""));
    let share = path.split('/').find(|part| !part.is_empty());
    match share {
        Some(name) => format!("{server} / {name}"),
        None => server.to_owned(),
    }
}

// Small folders update immediately; expensive 100k-entry sorts never run in egui.
const BACKGROUND_VIEW_THRESHOLD: usize = 8_192;
type ThemeFingerprint = (SystemTime, u64, u64, u64);

type WebdavEvidence = remote_upload_journal::EvidenceInspection;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteSort {
    Name,
    Kind,
    Size,
}

impl RemoteSort {
    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Kind => "Kind",
            Self::Size => "Size",
        }
    }
}
fn sort_remote_entries(entries: &mut [volume::RemoteEntry], by: RemoteSort, descending: bool) {
    if by == RemoteSort::Name {
        // Decoding during every comparator call can allocate O(n log n) times,
        // particularly on SMB shares containing percent-encoded spaces.
        entries.sort_by_cached_key(|entry| RemoteNameSortKey {
            folder: entry.is_directory,
            display: volume::display_remote_name(&entry.name),
            encoded: entry.name.clone(),
            descending,
        });
        return;
    }
    entries.sort_by(|left, right| {
        // Folder grouping is invariant even when reversing a selected column.
        right.is_directory.cmp(&left.is_directory).then_with(|| {
            let order = match by {
                RemoteSort::Name => unreachable!("name sort uses cached display names"),
                RemoteSort::Kind => left.is_regular_file.cmp(&right.is_regular_file).reverse(),
                RemoteSort::Size => left.reported_size.cmp(&right.reported_size),
            };
            let order = if descending { order.reverse() } else { order };
            order.then_with(|| file_view::natural_cmp(&left.name, &right.name))
        })
    });
}

struct RemoteNameSortKey {
    folder: bool,
    display: String,
    encoded: String,
    descending: bool,
}

impl Ord for RemoteNameSortKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.folder.cmp(&self.folder).then_with(|| {
            let order = natural_cmp(&self.display, &other.display);
            let order = if self.descending {
                order.reverse()
            } else {
                order
            };
            order.then_with(|| natural_cmp(&self.encoded, &other.encoded))
        })
    }
}

impl PartialOrd for RemoteNameSortKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for RemoteNameSortKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for RemoteNameSortKey {}

/// Keep selection and displayed rows aligned with the current filename query,
/// even while a bounded GIO network search is still in flight. Use decoded names
/// for matching but preserve encoded URIs for navigation and transfers.
fn remote_matches_needle(entry: &volume::RemoteEntry, needle: &str) -> bool {
    needle.is_empty()
        || volume::display_remote_name(&entry.name)
            .to_lowercase()
            .contains(needle)
}

/// None means every entry is visible: avoid allocating an index vector on
/// every frame for large unfiltered network folders.
fn visible_remote_indices(entries: &[volume::RemoteEntry], query: &str) -> Option<Vec<usize>> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    Some(
        entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| remote_matches_needle(entry, &needle).then_some(index))
            .collect(),
    )
}

fn next_remote_selection(
    entries: &[volume::RemoteEntry],
    query: &str,
    current_uri: Option<&str>,
    down: bool,
) -> Option<String> {
    let visible = visible_remote_indices(entries, query);
    let count = visible.as_ref().map_or(entries.len(), Vec::len);
    if count == 0 {
        return None;
    }
    let current = current_uri.and_then(|uri| match &visible {
        Some(indices) => indices.iter().position(|&index| entries[index].uri == uri),
        None => entries.iter().position(|entry| entry.uri == uri),
    });
    let next = match (current, down) {
        (None, true) => 0,
        (None, false) => count - 1,
        (Some(index), true) => (index + 1).min(count - 1),
        (Some(index), false) => index.saturating_sub(1),
    };
    Some(
        entries[visible.as_ref().map_or(next, |indices| indices[next])]
            .uri
            .clone(),
    )
}

fn remote_sort_header(
    ui: &mut egui::Ui,
    theme: &Theme,
    selected: RemoteSort,
    descending: bool,
) -> Option<RemoteSort> {
    let available = ui.available_width();
    let compact = available < 425.0;
    let mut change = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (field, proportion) in [
            (RemoteSort::Name, 0.65),
            (RemoteSort::Kind, 0.20),
            (RemoteSort::Size, 0.15),
        ] {
            if compact && field != RemoteSort::Name {
                continue;
            }
            let width = if compact {
                available
            } else {
                available * proportion
            };
            let arrow = if selected == field {
                if descending { " v" } else { " ^" }
            } else {
                ""
            };
            if ui
                .add_sized(
                    [width.max(1.0), 25.0],
                    egui::Button::new(format!("{}{arrow}", field.label()))
                        .fill(theme.palette.chrome())
                        .stroke(egui::Stroke::new(0.6, theme.palette.border()))
                        .corner_radius(if theme.shell_kind() == ShellKind::Chromeos {
                            egui::CornerRadius::same(6)
                        } else {
                            egui::CornerRadius::ZERO
                        }),
                )
                .clicked()
            {
                change = Some(field);
            }
        }
    });
    change
}

/// Keep navigation targets as validated, encoded URIs. Decoding is for labels
/// only: percent-encoded slash characters must never become path separators.
fn remote_breadcrumbs(uri: &str) -> Vec<(String, String)> {
    if !matches!(Location::parse(uri.into()), Ok(Location::Remote(_))) {
        return Vec::new();
    }
    let Some((scheme, remainder)) = uri.split_once("://") else {
        return Vec::new();
    };
    let mut pieces = remainder.split('/').filter(|piece| !piece.is_empty());
    let Some(host) = pieces.next() else {
        return Vec::new();
    };
    let mut current = format!("{scheme}://{host}");
    let mut crumbs = vec![(host.to_owned(), current.clone())];
    for piece in pieces.take(20) {
        current.push('/');
        current.push_str(piece);
        if matches!(
            Location::parse(current.clone().into()),
            Ok(Location::Remote(_))
        ) {
            crumbs.push((volume::display_remote_name(piece), current.clone()));
        }
    }
    crumbs
}

/// Key events retain the modifiers at press time even if the whole chord is
/// pressed and released between frames. The frame's final modifiers do not.
fn pressed_keys(context: &egui::Context) -> Vec<(Key, Modifiers)> {
    context.input(|input| {
        input
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => Some((*key, *modifiers)),
                _ => None,
            })
            .collect()
    })
}

struct Tab {
    id: u64,
    path: PathBuf,
    address: String,
    remote_uri: Option<String>,
    remote_entries: Vec<volume::RemoteEntry>,
    remote_visible: Option<Arc<Vec<usize>>>,
    remote_visible_query: Option<String>,
    remote_selected_uri: Option<String>,
    remote_sort: RemoteSort,
    remote_sort_descending: bool,
    remote_preview_uri: Option<String>,
    remote_preview_result: Option<Result<String, String>>,
    remote_preview_generation: u64,
    remote_preview_cancel: Arc<AtomicBool>,
    query: String,
    back: Vec<Location>,
    forward: Vec<Location>,
    entries: Arc<Vec<Entry>>,
    folded_names: Arc<file_view::FoldedNames>,
    visible: Vec<usize>,
    view_revision: u64,
    view_pending: bool,
    view_cancel: Arc<AtomicBool>,
    view_saved_selection: Option<BTreeSet<PathBuf>>,
    selected: BTreeSet<PathBuf>,
    pending_reveal: BTreeSet<PathBuf>,
    last_selected: Option<usize>,
    generation: u64,
    loading: bool,
    error: Option<String>,
    scan_warning: Option<String>,
    dir_mtime: Option<SystemTime>,
    free_space: Option<u64>,
    scroll_to_selected: Option<usize>,
    recursive_search: bool,
    content_search: bool,
    search_pending: Option<Instant>,
    scan_cancel: Arc<AtomicBool>,
    needs_refresh: bool,
}

impl Tab {
    fn new(id: u64, path: PathBuf) -> Self {
        Self {
            id,
            address: path.display().to_string(),
            path,
            remote_uri: None,
            remote_entries: Vec::new(),
            remote_visible: None,
            remote_visible_query: None,
            remote_selected_uri: None,
            remote_sort: RemoteSort::Name,
            remote_sort_descending: false,
            remote_preview_uri: None,
            remote_preview_result: None,
            remote_preview_generation: 0,
            remote_preview_cancel: Arc::new(AtomicBool::new(false)),
            query: String::new(),
            back: Vec::new(),
            forward: Vec::new(),
            entries: Arc::new(Vec::new()),
            folded_names: Arc::new(file_view::FoldedNames::default()),
            visible: Vec::new(),
            view_revision: 0,
            view_pending: false,
            view_cancel: Arc::new(AtomicBool::new(false)),
            view_saved_selection: None,
            selected: BTreeSet::new(),
            pending_reveal: BTreeSet::new(),
            last_selected: None,
            generation: 0,
            loading: false,
            error: None,
            scan_warning: None,
            dir_mtime: None,
            free_space: None,
            scroll_to_selected: None,
            recursive_search: false,
            content_search: false,
            search_pending: None,
            scan_cancel: Arc::new(AtomicBool::new(false)),
            needs_refresh: false,
        }
    }

    fn cancel_scan(&self) {
        self.scan_cancel.store(true, Ordering::Relaxed);
    }

    fn next_scan_token(&mut self) -> Arc<AtomicBool> {
        self.cancel_scan();
        self.cancel_view();
        let token = Arc::new(AtomicBool::new(false));
        self.scan_cancel = Arc::clone(&token);
        token
    }

    fn cancel_view(&mut self) {
        self.view_cancel.store(true, Ordering::Relaxed);
        self.view_revision = self.view_revision.wrapping_add(1);
        self.view_pending = false;
        if let Some(saved) = self.view_saved_selection.take() {
            self.selected.extend(saved);
        }
    }

    fn accepts_view_result(&self, result: &ViewResult) -> bool {
        self.id == result.tab
            && self.generation == result.scan_generation
            && self.view_revision == result.revision
            && self.view_pending
            && !self.view_cancel.load(Ordering::Relaxed)
    }

    fn accepts_scan_result(&self, tab_id: u64, generation: u64) -> bool {
        self.id == tab_id
            && self.generation == generation
            && !self.scan_cancel.load(Ordering::Relaxed)
    }

    fn clear_remote_preview(&mut self) {
        self.remote_preview_cancel.store(true, Ordering::Relaxed);
        self.remote_preview_uri = None;
        self.remote_preview_result = None;
    }

    fn next_remote_preview_token(&mut self, uri: String) -> Arc<AtomicBool> {
        self.clear_remote_preview();
        self.remote_preview_generation = self.remote_preview_generation.wrapping_add(1);
        self.remote_preview_uri = Some(uri);
        let token = Arc::new(AtomicBool::new(false));
        self.remote_preview_cancel = Arc::clone(&token);
        token
    }

    fn accepts_remote_preview(&self, tab_id: u64, generation: u64, uri: &str) -> bool {
        self.id == tab_id
            && self.remote_preview_generation == generation
            && self.remote_preview_uri.as_deref() == Some(uri)
            && !self.remote_preview_cancel.load(Ordering::Relaxed)
    }

    fn location(&self) -> Location {
        self.remote_uri
            .as_ref()
            .and_then(|uri| Location::parse(uri.clone().into()).ok())
            .unwrap_or_else(|| Location::Local(self.path.clone()))
    }

    fn set_location(&mut self, location: Location) {
        self.clear_remote_preview();
        match location {
            Location::Local(path) => {
                self.path = path;
                self.remote_uri = None;
                self.address = self.path.display().to_string();
            }
            Location::Remote(remote) => {
                self.address = remote.uri.clone();
                self.remote_uri = Some(remote.uri);
            }
        }
        self.remote_entries.clear();
        self.invalidate_remote_visible();
        self.remote_selected_uri = None;
        self.cancel_view();
        self.entries = Arc::new(Vec::new());
        self.folded_names = Arc::new(file_view::FoldedNames::default());
        self.visible.clear();
        self.selected.clear();
        self.pending_reveal.clear();
        self.last_selected = None;
        self.query.clear();
        self.search_pending = None;
        self.dir_mtime = None;
        self.scan_warning = None;
    }

    fn invalidate_remote_visible(&mut self) {
        self.remote_visible = None;
        self.remote_visible_query = None;
    }

    fn ensure_remote_visible(&mut self) {
        if self.remote_visible_query.as_deref() == Some(self.query.as_str()) {
            return;
        }
        self.remote_visible =
            visible_remote_indices(&self.remote_entries, &self.query).map(Arc::new);
        self.remote_visible_query = Some(self.query.clone());
    }

    fn visit(&mut self, location: Location) {
        self.back.push(self.location());
        if self.back.len() > 100 {
            self.back.remove(0);
        }
        self.forward.clear();
        self.set_location(location);
    }

    fn travel(&mut self, backwards: bool) -> bool {
        let target = if backwards {
            self.back.pop()
        } else {
            self.forward.pop()
        };
        let Some(target) = target else {
            return false;
        };
        let previous = self.location();
        let opposite = if backwards {
            &mut self.forward
        } else {
            &mut self.back
        };
        opposite.push(previous);
        if opposite.len() > 100 {
            opposite.remove(0);
        }
        self.set_location(target);
        true
    }
}

/// Session-local navigation state. Do not copy a tab's scan/preview tokens:
/// background workers must never be able to write into a duplicated tab.
#[derive(Clone)]
struct TabSnapshot {
    location: Location,
    fallback_path: PathBuf,
    query: String,
    back: Vec<Location>,
    forward: Vec<Location>,
    recursive_search: bool,
    content_search: bool,
}

impl TabSnapshot {
    fn capture(tab: &Tab) -> Self {
        Self {
            location: tab.location(),
            fallback_path: tab.path.clone(),
            query: tab.query.clone(),
            back: tab.back.clone(),
            forward: tab.forward.clone(),
            recursive_search: tab.recursive_search,
            content_search: tab.content_search,
        }
    }

    fn restore(self, id: u64) -> Tab {
        let mut tab = Tab::new(id, self.fallback_path);
        tab.set_location(self.location);
        tab.query = self.query;
        tab.back = self.back;
        tab.forward = self.forward;
        tab.recursive_search = self.recursive_search;
        tab.content_search = self.content_search;
        tab
    }
}

/// An invisible selection must never be acted on by Copy, Move or Delete.
fn retain_visible_selection(tab: &mut Tab) {
    if tab.selected.is_empty() {
        return;
    }
    let visible_paths: HashSet<&Path> = tab
        .visible
        .iter()
        .map(|&index| tab.entries[index].path.as_path())
        .collect();
    tab.selected
        .retain(|path| visible_paths.contains(path.as_path()));
}

/// Commit a projected view only after its owner tab/revision was checked.
/// Return the number of explicitly requested items that were not revealed.
fn commit_local_view(tab: &mut Tab, visible: Vec<usize>) -> usize {
    tab.visible = visible;
    tab.view_pending = false;
    if let Some(saved) = tab.view_saved_selection.take() {
        tab.selected.extend(saved);
    }
    let requested = std::mem::take(&mut tab.pending_reveal);
    let expected = requested.len();
    tab.selected.extend(requested.iter().cloned());
    retain_visible_selection(tab);
    tab.last_selected = None;
    requested
        .iter()
        .filter(|path| !tab.selected.contains(*path))
        .count()
        .min(expected)
}

/// Pure, cancellable file view projection. The scan owns filesystem I/O;
/// filtering and natural sorting must never touch disk or mutate a tab.
pub(crate) fn project_local_view(
    entries: &[Entry],
    folded_names: &file_view::FoldedNames,
    query: &str,
    content_search: bool,
    config: &Config,
    cancelled: &AtomicBool,
) -> Option<Vec<usize>> {
    // Empty folders need neither filter compilation nor a sort allocation.
    if entries.is_empty() && folded_names.is_empty() {
        return (!cancelled.load(Ordering::Relaxed)).then_some(Vec::new());
    }
    if entries.len() != folded_names.len() {
        return None;
    }
    let search = query.to_lowercase();
    let name_glob = file_view::CompiledGlob::new(&config.filter_name_glob);
    let has_name_glob = !config.filter_name_glob.is_empty();
    let name_regex = file_view::filename_regex(&config.filter_name_regex);
    let now = SystemTime::now();
    let mut visible = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if index % 256 == 0 && cancelled.load(Ordering::Relaxed) {
            return None;
        }
        if (config.show_hidden || !entry.is_hidden())
            && ((content_search && !query.is_empty()) || folded_names[index].contains(&search))
            && file_view::matches_filter(entry, &config.filter_kind)
            && file_view::matches_size(entry, &config.filter_size)
            && file_view::matches_modified(entry, &config.filter_modified, now)
            && (!has_name_glob || name_glob.matches_folded(&folded_names[index]))
            && name_regex.as_ref().is_ok_and(|regex| {
                regex
                    .as_ref()
                    .is_none_or(|regex| regex.is_match(&entry.name()))
            })
            && file_view::matches_custom_ranges(
                entry,
                config.filter_min_size_mib,
                config.filter_max_size_mib,
                config.filter_newer_days,
                config.filter_older_days,
                now,
            )
        {
            visible.push(index);
        }
    }
    if cancelled.load(Ordering::Relaxed) {
        return None;
    }
    let sort = config.sort_by.as_str();
    // The source index is the stable tie-breaker for case-folded duplicates.
    // Unstable sort avoids an O(visible.len()) scratch allocation while
    // preserving the order users saw for equivalent filenames.
    visible.sort_unstable_by(|left, right| {
        let a = &entries[*left];
        let b = &entries[*right];
        let folder_order = b.is_dir.cmp(&a.is_dir);
        if !folder_order.is_eq() {
            return folder_order;
        }
        let comparison = match sort {
            "size" => a.size.cmp(&b.size),
            "type" => a.kind().cmp(b.kind()),
            "modified" => a.modified.cmp(&b.modified),
            "lexical" => folded_names[*left].cmp(&folded_names[*right]),
            _ => natural_cmp(&folded_names[*left], &folded_names[*right]),
        };
        let ordered = if config.descending {
            comparison.reverse()
        } else {
            comparison
        };
        ordered
            .then_with(|| natural_cmp(&folded_names[*left], &folded_names[*right]))
            .then_with(|| left.cmp(right))
    });
    // Filtered views often leave a sizable geometric Vec capacity behind;
    // keep only the actual visible indices while this snapshot is retained.
    visible.shrink_to_fit();
    (!cancelled.load(Ordering::Relaxed)).then_some(visible)
}

#[derive(Clone, Copy)]
enum TabCommand {
    New,
    Activate(usize),
    Close(usize),
    Duplicate(usize),
    ReopenClosed,
    Move { index: usize, direction: i8 },
    Cycle(i8),
}

#[derive(Clone, Copy)]
enum NavigationCommand {
    Back,
    Forward,
    Parent,
    Refresh,
    Hidden,
    Split,
    NewWindow,
}

#[derive(Clone, Copy)]
enum FileCommand {
    NewFolder,
    Copy,
    Cut,
    Paste,
    Rename,
    Trash,
    Delete,
    Properties,
}

struct DragFiles {
    source_tab: u64,
    paths: Vec<PathBuf>,
}

/// Mouse selection begins on the file view's background. Track only the
/// handful of files touched by the rectangle; copying an entire large-folder
/// selection on every pointer move would be needlessly expensive.
struct MarqueeSelection {
    tab_id: u64,
    scan_generation: u64,
    origin: Pos2,
    pointer: Pos2,
    hits: BTreeSet<PathBuf>,
    added: BTreeSet<PathBuf>,
}

impl MarqueeSelection {
    fn begin(tab: &mut Tab, origin: Pos2, additive: bool) -> Self {
        if !additive {
            tab.selected.clear();
        }
        tab.last_selected = None;
        Self {
            tab_id: tab.id,
            scan_generation: tab.generation,
            origin,
            pointer: origin,
            hits: BTreeSet::new(),
            added: BTreeSet::new(),
        }
    }

    fn rect(&self) -> Rect {
        Rect::from_two_pos(self.origin, self.pointer)
    }

    fn apply(&mut self, tab: &mut Tab, hits: BTreeSet<PathBuf>) {
        for path in self.hits.difference(&hits) {
            if self.added.remove(path) {
                tab.selected.remove(path);
            }
        }
        for path in hits.difference(&self.hits) {
            if tab.selected.insert(path.clone()) {
                self.added.insert(path.clone());
            }
        }
        self.hits = hits;
    }
}

/// List rows are clickable across their width. Reserve the trailing whitespace
/// for starting a rubber-band drag, so even a completely full directory can
/// be multi-selected without needing empty space below the last file.
fn marquee_from_list_whitespace(layout: FileCellLayout, rect: Rect, origin: Pos2) -> bool {
    !layout.grid
        && rect.contains(origin)
        && origin.x >= rect.left() + (rect.width() * 0.42).clamp(180.0, 380.0)
}

struct DropArea {
    tab_id: u64,
    destination: PathBuf,
    rect: Rect,
    folder: bool,
}

fn needs_drop_targets(internal_drag: bool, external_hover: bool, external_drop: bool) -> bool {
    internal_drag || external_hover || external_drop
}

// Like Explorer and Finder: a drop moves within one file system and copies
// onto another one. Shift forces a move, Ctrl forces a copy.
fn drop_moves(paths: &[PathBuf], destination: &Path, shift: bool, ctrl: bool) -> bool {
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
fn drop_action(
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

fn prune_vanished_transfer_sources(action: Action) -> (Option<Action>, usize) {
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

fn active_after_swap(active: usize, first: usize, second: usize) -> usize {
    if active == first {
        second
    } else if active == second {
        first
    } else {
        active
    }
}

fn resolve_split_tabs(tabs: &[Tab], pair: Option<(u64, u64)>) -> Option<(usize, usize)> {
    let (left, right) = pair?;
    let a = tabs
        .iter()
        .position(|tab| tab.id == left && tab.remote_uri.is_none())?;
    let b = tabs
        .iter()
        .position(|tab| tab.id == right && tab.remote_uri.is_none())?;
    (a != b).then_some((a, b))
}

fn next_search_repaint_delay(tabs: &[Tab], now: Instant) -> Option<Duration> {
    tabs.iter()
        .filter_map(|tab| tab.search_pending)
        .map(|started| SEARCH_DEBOUNCE.saturating_sub(now.saturating_duration_since(started)))
        .min()
}

struct ScanResult {
    tab: u64,
    generation: u64,
    path: PathBuf,
    reveal: Option<PathBuf>,
    result: std::io::Result<filesystem::FolderScan>,
    folded_names: file_view::FoldedNames,
    dir_mtime: Option<SystemTime>,
    free_space: Option<u64>,
}

struct ViewResult {
    tab: u64,
    scan_generation: u64,
    revision: u64,
    visible: Vec<usize>,
}

struct RemoteScanResult {
    tab: u64,
    generation: u64,
    uri: String,
    result: Result<volume::RemoteSearch, String>,
}

struct RemotePreviewResult {
    tab: u64,
    generation: u64,
    uri: String,
    result: Result<String, String>,
}

/// Parts of the periodic inventory, sent as soon as each one is known: a slow
/// disk, D-Bus service or network server never holds back the other parts.
enum RefreshResult {
    Places(Vec<(&'static str, PathBuf)>),
    Volumes(Vec<filesystem::MountedVolume>),
    VolumeUsage(HashMap<PathBuf, f32>),
    /// Free and total bytes, sent apart for local and for network volumes.
    VolumeSpace(HashMap<PathBuf, (u64, u64)>),
    Folders(Vec<(u64, PathBuf, Option<SystemTime>)>),
    Templates(Vec<(String, PathBuf)>),
    Devices(Vec<crate::udisks2::DeviceVolume>),
    LocalDone,
    Unreachable(HashSet<PathBuf>),
    NetworkDone,
}

type OpenWithResult = Result<(String, Vec<open_with::Handler>), String>;

enum TrashEvent {
    Listed(Result<Vec<trash_view::TrashEntry>, String>),
    ActionDone(Result<String, String>),
}

enum KeyringEvent {
    Loaded {
        uri: String,
        result: Result<Option<MountCredentials>, String>,
    },
    Forgotten {
        uri: String,
        result: Result<(), String>,
    },
}

struct PreviewResult {
    generation: u64,
    path: PathBuf,
    result: std::io::Result<preview::Preview>,
}

struct PropertySnapshot {
    lines: Vec<(String, String)>,
    metadata: std::fs::Metadata,
    mode: String,
    owner: String,
    group: String,
    is_symlink: bool,
    is_dir: bool,
}

struct PropertyResult {
    generation: u64,
    path: PathBuf,
    result: Result<PropertySnapshot, String>,
}

struct PropertyAnalysis {
    generation: u64,
    path: PathBuf,
    result: Result<String, String>,
}

fn read_property_snapshot(path: &Path) -> std::io::Result<PropertySnapshot> {
    // Both stat and property enumeration may touch an unavailable mount; they
    // must be called from a worker, never from egui's render callback.
    let metadata = std::fs::symlink_metadata(path)?;
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        format!("{:03o}", metadata.permissions().mode() & 0o777)
    };
    #[cfg(not(unix))]
    let mode = String::new();
    #[cfg(unix)]
    let (owner, group) = {
        use std::os::unix::fs::MetadataExt;
        (metadata.uid().to_string(), metadata.gid().to_string())
    };
    #[cfg(not(unix))]
    let (owner, group) = (String::new(), String::new());
    Ok(PropertySnapshot {
        lines: {
            let mut rows = filesystem::property_lines(path)?;
            rows.extend(metadata::xattr_rows(path));
            rows
        },
        mode,
        owner,
        group,
        is_symlink: metadata.file_type().is_symlink(),
        is_dir: metadata.is_dir(),
        metadata,
    })
}

#[derive(Clone, Copy)]
enum PasteMode {
    Immediate,
    Options,
}

struct PendingPaste {
    id: u64,
    revision: u64,
    tab_id: u64,
    tab_generation: u64,
    destination: PathBuf,
    mode: PasteMode,
    started: Instant,
}

impl PendingPaste {
    fn is_current(&self, revision: u64, tab: &Tab, now: Instant) -> bool {
        self.revision == revision
            && self.tab_id == tab.id
            && self.tab_generation == tab.generation
            && self.destination == tab.path
            && now.saturating_duration_since(self.started) < CLIPBOARD_WAIT
    }
}

enum ClipboardEvent {
    Written {
        revision: u64,
        success: bool,
    },
    Read {
        id: u64,
        files: Option<clipboard::Files>,
    },
}

enum PreviewContent {
    Image(egui::TextureHandle),
    Text(String),
    Info(String),
}

struct OperationResult {
    id: u64,
    report: filesystem::OperationReport,
    moved_paths: Option<Vec<PathBuf>>,
    retry_unstarted: Option<RetryProposal>,
}

struct CompletedOperation {
    id: u64,
    label: String,
    summary: String,
    outcome: OperationOutcome,
    finished_at: SystemTime,
    elapsed: Duration,
    items: Vec<filesystem::ItemResult>,
    counts: ItemCounts,
    rename_undo: Option<Box<filesystem::RenameUndo>>,
    batch_rename_undo: Option<Box<filesystem::BatchRenameUndo>>,
    creation_undo: Option<Box<filesystem::CreationUndo>>,
    transfer_undo: Option<Box<filesystem::TransferUndo>>,
    retry_unstarted: Option<RetryProposal>,
    from_history: bool,
}

impl CompletedOperation {
    fn history_record(&self) -> transfer_history::Record {
        transfer_history::Record {
            id: self.id,
            label: self.label.clone(),
            summary: self.summary.clone(),
            outcome: match self.outcome {
                OperationOutcome::Succeeded => transfer_history::Outcome::Succeeded,
                OperationOutcome::Cancelled => transfer_history::Outcome::Cancelled,
                OperationOutcome::Failed => transfer_history::Outcome::Failed,
            },
            finished_unix_seconds: self
                .finished_at
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            elapsed_millis: self.elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
            counts: transfer_history::Counts {
                completed: self.counts.completed,
                retained: self.counts.retained,
                skipped: self.counts.skipped,
                failed: self.counts.failed,
                not_started: self.counts.not_started,
            },
            items: history_items(&self.items),
        }
        .bounded()
    }

    fn from_history(record: transfer_history::Record) -> Self {
        Self {
            id: record.id,
            label: record.label,
            summary: record.summary,
            outcome: match record.outcome {
                transfer_history::Outcome::Succeeded => OperationOutcome::Succeeded,
                transfer_history::Outcome::Cancelled => OperationOutcome::Cancelled,
                transfer_history::Outcome::Failed => OperationOutcome::Failed,
            },
            finished_at: std::time::UNIX_EPOCH + Duration::from_secs(record.finished_unix_seconds),
            elapsed: Duration::from_millis(record.elapsed_millis),
            counts: ItemCounts {
                completed: record.counts.completed,
                retained: record.counts.retained,
                skipped: record.counts.skipped,
                failed: record.counts.failed,
                not_started: record.counts.not_started,
            },
            items: record
                .items
                .into_iter()
                .map(|item| filesystem::ItemResult {
                    source: PathBuf::from(item.source),
                    target: item.target.map(PathBuf::from),
                    state: match item.state {
                        transfer_history::ItemOutcome::NotStarted => {
                            filesystem::ItemState::NotStarted
                        }
                        transfer_history::ItemOutcome::Completed => {
                            filesystem::ItemState::Completed
                        }
                        transfer_history::ItemOutcome::CopiedSourceRetained => {
                            filesystem::ItemState::CopiedSourceRetained
                        }
                        transfer_history::ItemOutcome::Skipped => filesystem::ItemState::Skipped,
                        transfer_history::ItemOutcome::Failed => filesystem::ItemState::Failed,
                        transfer_history::ItemOutcome::Cancelled => {
                            filesystem::ItemState::Cancelled
                        }
                    },
                    detail: item.detail,
                })
                .collect(),
            rename_undo: None,
            batch_rename_undo: None,
            creation_undo: None,
            transfer_undo: None,
            retry_unstarted: None,
            from_history: true,
        }
    }
}

/// Retain bounded diagnostics, never capabilities to replay historical actions.
/// Prioritize failed/incomplete files when a large batch exceeds the detail cap.
fn history_items(items: &[filesystem::ItemResult]) -> Vec<transfer_history::ItemSummary> {
    let mut saved = Vec::with_capacity(items.len().min(transfer_history::MAX_ITEMS_PER_RECORD));
    for priority in [
        filesystem::ItemState::Failed,
        filesystem::ItemState::Cancelled,
        filesystem::ItemState::NotStarted,
        filesystem::ItemState::Skipped,
        filesystem::ItemState::CopiedSourceRetained,
        filesystem::ItemState::Completed,
    ] {
        for item in items {
            if item.state != priority {
                continue;
            }
            let state = match item.state {
                filesystem::ItemState::NotStarted => transfer_history::ItemOutcome::NotStarted,
                filesystem::ItemState::Completed => transfer_history::ItemOutcome::Completed,
                filesystem::ItemState::CopiedSourceRetained => {
                    transfer_history::ItemOutcome::CopiedSourceRetained
                }
                filesystem::ItemState::Skipped => transfer_history::ItemOutcome::Skipped,
                filesystem::ItemState::Failed => transfer_history::ItemOutcome::Failed,
                filesystem::ItemState::Cancelled => transfer_history::ItemOutcome::Cancelled,
            };
            saved.push(transfer_history::ItemSummary {
                source: item.source.to_string_lossy().into_owned(),
                target: item
                    .target
                    .as_ref()
                    .map(|target| target.to_string_lossy().into_owned()),
                state,
                detail: item.detail.clone(),
            });
            if saved.len() == transfer_history::MAX_ITEMS_PER_RECORD {
                return saved;
            }
        }
    }
    saved
}

#[derive(Clone, Copy, Default)]
struct ItemCounts {
    completed: usize,
    retained: usize,
    skipped: usize,
    failed: usize,
    not_started: usize,
}

/// Average-rate estimate based on transferred byte progress, not wall-clock
/// samples. It is deliberately hidden until enough time and data exist.
fn transfer_progress_details(progress: &Progress, elapsed: Duration) -> String {
    let measures_items = matches!(
        progress.phase,
        "Trashing" | "Deleting" | "Renaming" | "Linking"
    );
    let mut detail = if measures_items && progress.total > 0 {
        format!("{} / {} items", progress.transferred, progress.total)
    } else if progress.total > 0 {
        format!(
            "{} / {}",
            filesystem::human_size(progress.transferred),
            filesystem::human_size(progress.total)
        )
    } else {
        format!(
            "{} transferred",
            filesystem::human_size(progress.transferred)
        )
    };
    detail.push_str(&format!(" · {} elapsed", elapsed_label(elapsed)));
    if !measures_items && elapsed >= Duration::from_secs(1) && progress.transferred > 0 {
        let rate = progress.transferred as f64 / elapsed.as_secs_f64();
        if rate.is_finite() && rate > 0.0 {
            detail.push_str(&format!(" · {}/s avg", filesystem::human_size(rate as u64)));
            if progress.total > progress.transferred {
                let remaining = (progress.total - progress.transferred) as f64 / rate;
                if remaining.is_finite() && remaining <= 24.0 * 3600.0 * 365.0 {
                    detail.push_str(&format!(
                        " · ~{} remaining",
                        elapsed_label(Duration::from_secs_f64(remaining.ceil()))
                    ));
                }
            }
        }
    }
    detail
}

fn elapsed_label(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds >= 3600 {
        format!("{}h {:02}m", seconds / 3600, seconds % 3600 / 60)
    } else if seconds >= 60 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

/// Shared confirmation content for both recoverable Trash and irreversible
/// Delete, independent of the active rice. Virtualize large selections.
fn removal_confirmation_paths(ui: &mut egui::Ui, paths: &[PathBuf]) {
    ui.label("Selected paths:");
    egui::ScrollArea::vertical()
        .max_height(156.0)
        .show_rows(ui, 23.0, paths.len(), |ui, range| {
            for path in &paths[range] {
                let full = path.display().to_string();
                ui.monospace(shorten(&full, 76)).on_hover_text(full);
            }
        });
}

impl ItemCounts {
    fn from_items(items: &[filesystem::ItemResult]) -> Self {
        let mut counts = Self::default();
        for item in items {
            match item.state {
                filesystem::ItemState::Completed => counts.completed += 1,
                filesystem::ItemState::CopiedSourceRetained => counts.retained += 1,
                filesystem::ItemState::Skipped => counts.skipped += 1,
                filesystem::ItemState::Failed | filesystem::ItemState::Cancelled => {
                    counts.failed += 1;
                }
                filesystem::ItemState::NotStarted => counts.not_started += 1,
            }
        }
        counts
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OperationOutcome {
    Succeeded,
    Cancelled,
    Failed,
}

enum OperationEvent {
    Progress(Progress),
    Finished(OperationResult),
}

struct PastePreviewResult {
    generation: u64,
    result: Result<filesystem::TransferPlan, String>,
}

#[derive(Clone)]
struct Clipboard {
    paths: Vec<PathBuf>,
    cut: bool,
}

/// A review-only proposal. Never repeat the failed item: its destination may
/// have been published before an I/O error or crash was observed.
#[derive(Clone)]
struct RetryProposal {
    clipboard: Clipboard,
    destination: PathBuf,
    conflict: ConflictPolicy,
    rules: Vec<filesystem::TransferRule>,
}

fn retry_unstarted_items(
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

fn choose_paste_clipboard(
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
fn remaining_cut_paths(items: &[filesystem::ItemResult]) -> Option<Vec<PathBuf>> {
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

enum NameMode {
    Folder(PathBuf),
    File(PathBuf),
    Rename(PathBuf),
    FromTemplate { parent: PathBuf, template: PathBuf },
}

impl NameMode {
    fn action(&self, name: String) -> Action {
        match self {
            Self::Folder(parent) => Action::NewFolder {
                parent: parent.clone(),
                name,
            },
            Self::File(parent) => Action::NewFile {
                parent: parent.clone(),
                name,
            },
            Self::Rename(source) => Action::Rename {
                source: source.clone(),
                name,
            },
            Self::FromTemplate { parent, template } => Action::CopyAs {
                source: template.clone(),
                destination: parent.clone(),
                name: std::ffi::OsString::from(name),
            },
        }
    }
}

enum Dialog {
    Name {
        mode: NameMode,
        value: String,
    },
    BatchRename {
        paths: Vec<PathBuf>,
        prefix: String,
        suffix: String,
        find: String,
        replace: String,
        regex: bool,
        numbering: bool,
        number_start: u32,
        number_width: usize,
        case: filesystem::RenameCase,
        preserve_extension: bool,
    },
    PasteOptions {
        clipboard: Clipboard,
        destination: PathBuf,
        conflict: ConflictPolicy,
        rules: Vec<filesystem::TransferRule>,
        preview_generation: u64,
        preview: Option<Result<filesystem::TransferPlan, String>>,
    },
    Trash(Vec<PathBuf>),
    Delete(Vec<PathBuf>),
    Properties {
        path: PathBuf,
        mode: String,
        owner: String,
        group: String,
        attribute_name: String,
        attribute_value: String,
        acl_user: String,
        acl_permissions: String,
        generation: u64,
        details: Option<Result<Box<PropertySnapshot>, String>>,
        analysis: Option<Result<String, String>>,
        verify_hash: String,
    },
    Tags {
        path: PathBuf,
        tags: Vec<String>,
        custom: String,
        error: Option<String>,
    },
    CompareFiles {
        left: PathBuf,
        right: PathBuf,
        summary: String,
        identical: bool,
    },
    RemoteName {
        target_uri: String,
        rename: bool,
        value: String,
    },
    RemoteTrash {
        uri: String,
        label: String,
    },
    Duplicates {
        generation: u64,
        result: Option<Result<duplicates::Report, String>>,
    },
    OpenWith {
        path: PathBuf,
        generation: u64,
        apps: Option<Result<(String, Vec<open_with::Handler>), String>>,
    },
    SelectPattern {
        pattern: String,
    },
    TrashBrowser {
        loading: bool,
        entries: Result<Vec<trash_view::TrashEntry>, String>,
        selected: BTreeSet<std::ffi::OsString>,
        confirm_empty: bool,
    },
    CustomActions {
        draft: CustomAction,
        editing: Option<usize>,
        error: Option<String>,
    },
    ThemeEditor(Box<ThemeEditor>),
    Shortcuts {
        filter: String,
    },
}

enum ArchiveMode {
    Browse {
        path: PathBuf,
        destination: PathBuf,
        entries: Option<Vec<archive::ArchiveEntry>>,
        selected: BTreeSet<usize>,
        folder_name: String,
        password: String,
    },
    Create {
        sources: Vec<PathBuf>,
        destination: PathBuf,
        stem: String,
        format: archive::Format,
        encrypt: bool,
        password: String,
    },
}

struct ArchiveDialog {
    mode: ArchiveMode,
    running: bool,
    message: Option<(String, bool)>,
    transferred: u64,
    current_file: String,
}

enum ArchiveOperation {
    List {
        path: PathBuf,
        password: Option<String>,
    },
    Verify {
        path: PathBuf,
        password: Option<String>,
    },
    Extract {
        path: PathBuf,
        destination: PathBuf,
        folder: String,
        selected: Vec<PathBuf>,
        password: Option<String>,
    },
    Create {
        sources: Vec<PathBuf>,
        destination: PathBuf,
        stem: String,
        format: archive::Format,
        password: Option<String>,
    },
}

enum ArchiveEvent {
    Listed {
        generation: u64,
        result: Result<Vec<archive::ArchiveEntry>, String>,
    },
    Progress {
        generation: u64,
        bytes: u64,
        path: String,
    },
    Finished {
        generation: u64,
        changed: bool,
        result: Result<String, String>,
    },
}

fn archive_stem(path: &Path) -> String {
    let filename = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let lower = filename.to_ascii_lowercase();
    for suffix in [
        ".tar.gz", ".tar.xz", ".tar.zst", ".tgz", ".txz", ".tzst", ".zip", ".tar", ".7z", ".rar",
    ] {
        if lower.ends_with(suffix) {
            let stem = &filename[..filename.len() - suffix.len()];
            return if stem.is_empty() {
                "Archive".into()
            } else {
                stem.into()
            };
        }
    }
    "Archive".into()
}

/// Keep the full Properties dialog inside the usable viewport. Reserve space
/// for the title bar and a permanent Close button outside the scrolling body.
/// Window title of the Properties dialog in the look of each rice.
fn properties_title(skin: Option<native::Skin>, path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    match skin {
        Some(native::Skin::Ten | native::Skin::Luna | native::Skin::Phantom) => {
            format!("{name} {}", i18n::tr("Properties"))
        }
        Some(native::Skin::Mac) => format!("{name} {}", i18n::tr("Info")),
        None => i18n::tr("Properties").to_owned(),
    }
}

/// Which Win10/XP Properties tab a fact belongs on: 0 General, 1 Security, 2 Details.
fn properties_line_tab(name: &str) -> u8 {
    match name {
        "Permissions" | "Owner UID" | "Group GID" | "POSIX ACL" | "Owner" | "Group" => 1,
        "Extended attributes" | "Symlink target" | "Inode" | "Links" | "Device" => 2,
        _ => 0,
    }
}

/// A Get Info section row: ▼ open, ▶ collapsed; returns true when toggled.
fn properties_disclosure(ui: &mut egui::Ui, label: &str, open: bool) -> bool {
    let arrow = if open { "▼" } else { "▶" };
    ui.add(egui::Button::new(egui::RichText::new(format!("{arrow} {label}")).strong()).frame(false))
        .clicked()
}

fn properties_dialog_limits(viewport: Vec2) -> (f32, f32, f32) {
    let max_width = (viewport.x - 20.0).max(180.0);
    let max_height = (viewport.y - 24.0).max(160.0);
    let body_height = (max_height - 96.0).clamp(64.0, 480.0);
    (max_width, max_height, body_height)
}

fn accept_property_result(dialog: &mut Option<Dialog>, message: PropertyResult) {
    if let Some(Dialog::Properties {
        path,
        mode,
        owner,
        group,
        generation,
        details,
        ..
    }) = dialog
        && *generation == message.generation
        && *path == message.path
    {
        if let Ok(snapshot) = &message.result {
            *mode = snapshot.mode.clone();
            *owner = snapshot.owner.clone();
            *group = snapshot.group.clone();
        }
        *details = Some(message.result.map(Box::new));
    }
}

struct ThemeReloadResult {
    generation: u64,
    path: PathBuf,
    fingerprint: Option<ThemeFingerprint>,
    theme: Result<Option<Theme>, String>,
}

fn current_theme_reload(
    active_path: Option<&Path>,
    pending_generation: Option<u64>,
    result: &ThemeReloadResult,
) -> bool {
    pending_generation == Some(result.generation) && active_path == Some(result.path.as_path())
}

const LOADING_THEME: &str = "Loading external TOML theme in the background…";

/// First frame must depend only on bundled theme data, never an external path.
fn startup_theme_id<'a>(saved: &'a str, requested: Option<&'a str>) -> &'a str {
    requested.unwrap_or(saved)
}

fn starting_theme(configured: &str, external: bool) -> (Theme, Option<(String, bool)>) {
    match Theme::builtin(configured) {
        Some(theme) => (theme, external.then(|| (LOADING_THEME.into(), false))),
        None => (
            Theme::builtin("win7").expect("bundled theme"),
            Some(if external {
                (LOADING_THEME.into(), false)
            } else {
                (format!("Unknown theme: {configured}"), true)
            }),
        ),
    }
}

pub struct Explorer {
    desktop_service: Option<desktop::Service>,
    desktop_properties: VecDeque<PathBuf>,
    config: Config,
    config_writer: config::SaveWorker,
    theme: Theme,
    theme_file: Option<PathBuf>,
    theme_file_state: Option<ThemeFingerprint>,
    theme_last_check: Instant,
    theme_watch_path: Option<PathBuf>,
    theme_watcher: Option<theme_events::Watcher>,
    scheme_watcher: Option<crate::system_scheme::Watcher>,
    window_focused: bool,
    theme_reload_sender: Sender<ThemeReloadResult>,
    theme_reload_receiver: Receiver<ThemeReloadResult>,
    theme_reload_generation: u64,
    theme_reload_pending: Option<u64>,
    session_owner: bool,
    tabs: Vec<Tab>,
    closed_tabs: VecDeque<TabSnapshot>,
    split_pair: Option<(u64, u64)>,
    active: usize,
    next_tab: u64,
    folder_tree: FolderTree,
    tree_expanded: BTreeSet<PathBuf>,
    drag_files: Option<DragFiles>,
    external_drag: Option<crate::external_drag::DragSession>,
    native_drag: Option<(DragFiles, Receiver<crate::xdnd::NativeDragOutcome>)>,
    /// Outgoing Wayland drag source on winit's display (None on X11/unsupported).
    wayland_drag: Option<crate::wayland_drag::WaylandDragSource>,
    wayland_drag_probed: bool,
    /// The compositor's drag grab swallows the button release; egui gets a
    /// synthetic release so it does not keep dragging the file row.
    release_primary: bool,
    marquee: Option<MarqueeSelection>,
    drop_areas: Vec<DropArea>,
    drop_targets_active: bool,
    scan_sender: Sender<ScanResult>,
    scan_receiver: Receiver<ScanResult>,
    view_sender: Sender<ViewResult>,
    view_receiver: Receiver<ViewResult>,
    remote_scan_sender: Sender<RemoteScanResult>,
    remote_scan_receiver: Receiver<RemoteScanResult>,
    remote_preview_sender: Sender<RemotePreviewResult>,
    remote_preview_receiver: Receiver<RemotePreviewResult>,
    remote_download_sender: Sender<Result<PathBuf, String>>,
    remote_download_receiver: Receiver<Result<PathBuf, String>>,
    remote_download_busy: bool,
    remote_download_active: Option<(String, PathBuf)>,
    remote_download_queue: remote_download::DownloadQueue,
    remote_download_queue_paused: bool,
    remote_download_cancel: Arc<AtomicBool>,
    remote_download_bytes: Arc<AtomicU64>,
    remote_download_directory: String,
    remote_upload_sender: Sender<Result<remote_upload::UploadResult, String>>,
    remote_upload_receiver: Receiver<Result<remote_upload::UploadResult, String>>,
    remote_upload_busy: bool,
    remote_upload_cancel: Arc<AtomicBool>,
    remote_upload_open: bool,
    remote_upload_target: String,
    remote_upload_source: String,
    remote_upload_username: String,
    remote_upload_domain: String,
    remote_upload_password: String,
    remote_upload_password_visible: bool,
    remote_upload_allow_http: bool,
    remote_staging_sender: Sender<(PathBuf, Result<remote_download::StagingInspection, String>)>,
    remote_staging_receiver:
        Receiver<(PathBuf, Result<remote_download::StagingInspection, String>)>,
    remote_staging_result: Option<(PathBuf, Result<remote_download::StagingInspection, String>)>,
    remote_staging_busy: bool,
    refresh_sender: Sender<RefreshResult>,
    refresh_receiver: Receiver<RefreshResult>,
    volume_sender: Sender<Result<(String, Option<String>), String>>,
    volume_receiver: Receiver<Result<(String, Option<String>), String>>,
    volume_connect_open: bool,
    volume_connect_uri: String,
    volume_connect_last_target: String,
    volume_connect_smb: bool,
    volume_connect_server: String,
    volume_connect_share: String,
    volume_connect_show_discovery: bool,
    volume_connect_user: String,
    volume_connect_domain: String,
    volume_connect_password: String,
    volume_connect_remember: bool,
    volume_unlock_target: Option<(String, String)>,
    volume_unlock_password: String,
    keyring_loaded_uri: Option<String>,
    keyring_sender: Sender<KeyringEvent>,
    keyring_receiver: Receiver<KeyringEvent>,
    keyring_busy: bool,
    discovery_sender: Sender<Result<Vec<discovery::NetworkHost>, String>>,
    discovery_receiver: Receiver<Result<Vec<discovery::NetworkHost>, String>>,
    discovery_open: bool,
    discovery_busy: bool,
    discovery_hosts: Vec<discovery::NetworkHost>,
    discovery_error: Option<String>,
    discovery_cancel: Arc<AtomicBool>,
    volume_confirm: Option<VolumeAction>,
    volume_busy: bool,
    preview_sender: Sender<PreviewResult>,
    preview_receiver: Receiver<PreviewResult>,
    preview_generation: u64,
    preview_worker_running: bool,
    preview_pending: Option<(u64, PathBuf)>,
    property_sender: Sender<PropertyResult>,
    property_receiver: Receiver<PropertyResult>,
    analysis_sender: Sender<PropertyAnalysis>,
    analysis_receiver: Receiver<PropertyAnalysis>,
    duplicate_sender: Sender<(u64, Result<duplicates::Report, String>)>,
    duplicate_receiver: Receiver<(u64, Result<duplicates::Report, String>)>,
    duplicate_generation: u64,
    duplicate_cancel: Arc<AtomicBool>,
    launch_sender: Sender<launch::LaunchReport>,
    launch_receiver: Receiver<launch::LaunchReport>,
    open_with_sender: Sender<(u64, OpenWithResult)>,
    open_with_receiver: Receiver<(u64, OpenWithResult)>,
    trash_sender: Sender<TrashEvent>,
    trash_receiver: Receiver<TrashEvent>,
    portal_sender: Sender<Result<(), String>>,
    portal_receiver: Receiver<Result<(), String>>,
    open_with_generation: u64,
    open_with_cancel: Arc<AtomicBool>,
    analysis_worker_running: bool,
    analysis_cancel: Arc<AtomicBool>,
    property_generation: u64,
    /// Properties: Win10/XP tab index, or the collapsed Meridian sections.
    properties_tab: u8,
    property_worker_running: bool,
    property_pending: Option<(u64, PathBuf)>,
    op_sender: Sender<OperationEvent>,
    op_receiver: Receiver<OperationEvent>,
    paste_preview_sender: Sender<PastePreviewResult>,
    paste_preview_receiver: Receiver<PastePreviewResult>,
    paste_preview_generation: u64,
    paste_preview_cancel: Arc<AtomicBool>,
    operation_queue: OperationQueue,
    active_operation: Option<(u64, String)>,
    active_started: Option<Instant>,
    queue_paused: bool,
    show_operations: bool,
    recent_operations: VecDeque<CompletedOperation>,
    history_sender: Option<SyncSender<transfer_history::Record>>,
    history_receiver: Option<Receiver<transfer_history::Event>>,
    history_done_receiver: Option<Receiver<()>>,
    pending_undo_origin: Option<u64>,
    recovery_sender: Sender<(u64, std::io::Result<Vec<JournalInspection>>)>,
    recovery_receiver: Receiver<(u64, std::io::Result<Vec<JournalInspection>>)>,
    recovery_generation: u64,
    recovery_records: Vec<JournalInspection>,
    recovery_error: Option<String>,
    recovery_loading: bool,
    recovery_rescan_requested: bool,
    recovery_open: bool,
    recovery_notice_fingerprint: Option<String>,
    recovery_comparison_sender: Sender<(u64, String, bool, journal::Comparison)>,
    recovery_comparison_receiver: Receiver<(u64, String, bool, journal::Comparison)>,
    recovery_comparison_active: Option<String>,
    recovery_comparison_cancel: Arc<AtomicBool>,
    recovery_comparisons: HashMap<String, (bool, journal::Comparison)>,
    recovery_resolution_confirm: Option<String>,
    recovery_resolution_active: bool,
    remote_journal_sender: Sender<(u64, Result<WebdavEvidence, String>)>,
    remote_journal_receiver: Receiver<(u64, Result<WebdavEvidence, String>)>,
    remote_journal_generation: u64,
    remote_journal_records: Vec<remote_upload_journal::Record>,
    remote_probe_records: Vec<remote_upload_journal::ProbeRecord>,
    remote_journal_warnings: Vec<String>,
    remote_journal_error: Option<String>,
    remote_journal_loading: bool,
    remote_journal_rescan_requested: bool,
    remote_journal_confirm: Option<String>,
    clipboard: Option<Clipboard>,
    consumed_cut_paths: Option<Vec<PathBuf>>,
    clipboard_sender: Sender<ClipboardEvent>,
    clipboard_receiver: Receiver<ClipboardEvent>,
    clipboard_revision: u64,
    desktop_copy_running: bool,
    pending_desktop_copy: Option<(Vec<PathBuf>, bool, u64)>,
    desktop_read_running: bool,
    desktop_read_revision: u64,
    next_paste_id: u64,
    pending_paste: Option<PendingPaste>,
    dialog: Option<Dialog>,
    archive_dialog: Option<ArchiveDialog>,
    archive_sender: Sender<ArchiveEvent>,
    archive_receiver: Receiver<ArchiveEvent>,
    archive_generation: u64,
    archive_cancel: Arc<AtomicBool>,
    status: Option<(String, bool)>,
    busy: bool,
    progress: Option<Progress>,
    cancel: Arc<AtomicBool>,
    volumes: Vec<filesystem::MountedVolume>,
    volume_usage: HashMap<PathBuf, f32>,
    volume_space: HashMap<PathBuf, (u64, u64)>,
    device_volumes: Vec<crate::udisks2::DeviceVolume>,
    last_refresh_check: Instant,
    places: Vec<(&'static str, PathBuf)>,
    templates: Vec<(String, PathBuf)>,
    dir_watcher: Option<dir_watch::DirWatcher>,
    inline_rename: Option<(PathBuf, String, bool)>,
    type_ahead: String,
    type_ahead_at: Option<Instant>,
    last_grid_columns: usize,
    split_compare: bool,
    refresh_in_flight: bool,
    network_refresh_in_flight: bool,
    network_checked: Option<Instant>,
    /// Network mounts whose server did not answer the last check.
    unreachable_mounts: HashSet<PathBuf>,
    preview_path: Option<PathBuf>,
    preview_loading: bool,
    preview_content: Option<PreviewContent>,
    preview_quick_look: bool,
    thumbnails: ThumbnailManager,
    dirty_config: bool,
    focus_address: bool,
    focus_search: bool,
    breadcrumb_edit_address: bool,
    aero_advanced_open: bool,
    aqua_advanced_open: bool,
    finder_advanced_open: bool,
    chromeos_advanced_open: bool,
    classic98_advanced_open: bool,
    win10_ribbon_page: RibbonPage,
    win10_ribbon_expanded: bool,
    win10_advanced_open: bool,
    native: native::State,
}

impl Explorer {
    pub fn new(
        context: &egui::Context,
        startup: Startup,
        locations: Vec<Location>,
        separate_window: bool,
        file_manager_service: bool,
    ) -> Self {
        let Startup {
            config,
            theme,
            theme_file,
            status,
        } = startup;
        theme.apply(context);
        let theme_file_state = None;

        let (scan_sender, scan_receiver) = mpsc::channel();
        let (view_sender, view_receiver) = mpsc::channel();
        let (theme_reload_sender, theme_reload_receiver) = mpsc::channel();
        let (remote_scan_sender, remote_scan_receiver) = mpsc::channel();
        let (remote_preview_sender, remote_preview_receiver) = mpsc::channel();
        let (remote_download_sender, remote_download_receiver) = mpsc::channel();
        let (remote_upload_sender, remote_upload_receiver) = mpsc::channel();
        let (remote_staging_sender, remote_staging_receiver) = mpsc::channel();
        let remote_download_directory = config
            .remote_download_directory
            .as_ref()
            .and_then(|folder| folder.to_str())
            .and_then(|folder| remote_download::download_directory(folder).ok())
            .unwrap_or_else(|| config::home().join("Downloads"))
            .display()
            .to_string();
        let (refresh_sender, refresh_receiver) = mpsc::channel();
        let (volume_sender, volume_receiver) = mpsc::channel();
        let (keyring_sender, keyring_receiver) = mpsc::channel();
        let (discovery_sender, discovery_receiver) = mpsc::channel();
        let (preview_sender, preview_receiver) = mpsc::channel();
        let (property_sender, property_receiver) = mpsc::channel();
        let (analysis_sender, analysis_receiver) = mpsc::channel();
        let (duplicate_sender, duplicate_receiver) = mpsc::channel();
        let (launch_sender, launch_receiver) = mpsc::channel();
        let (open_with_sender, open_with_receiver) = mpsc::channel();
        let (trash_sender, trash_receiver) = mpsc::channel();
        let (portal_sender, portal_receiver) = mpsc::channel();
        let (op_sender, op_receiver) = mpsc::channel();
        let (paste_preview_sender, paste_preview_receiver) = mpsc::channel();
        let (recovery_sender, recovery_receiver) = mpsc::channel();
        let (recovery_comparison_sender, recovery_comparison_receiver) = mpsc::channel();
        let (remote_journal_sender, remote_journal_receiver) = mpsc::channel();
        let (clipboard_sender, clipboard_receiver) = mpsc::channel();
        let (archive_sender, archive_receiver) = mpsc::channel();
        let (history_sender, history_receiver, history_done_receiver) = if separate_window {
            (None, None, None)
        } else {
            let (sender, receiver, done) = transfer_history::spawn_worker();
            (Some(sender), Some(receiver), Some(done))
        };
        // Explicit CLI paths take precedence over the saved session. Restored
        // local and network locations are scanned asynchronously, never stat'ed
        // or contacted while reading preferences.
        let from_session = locations.is_empty() && !separate_window;
        let (saved_histories, saved_closed) = if from_session {
            config.restored_navigation()
        } else {
            (Vec::new(), Vec::new())
        };
        let (startup_locations, startup_active) = if from_session {
            config.restored_session()
        } else {
            (locations, 0)
        };
        let mut explorer = Self {
            desktop_service: file_manager_service.then(|| desktop::Service::start(context)),
            desktop_properties: VecDeque::new(),
            config,
            config_writer: config::SaveWorker::spawn(),
            theme,
            theme_file,
            theme_file_state,
            theme_last_check: Instant::now(),
            theme_watch_path: None,
            theme_watcher: None,
            scheme_watcher: None,
            window_focused: true,
            theme_reload_sender,
            theme_reload_receiver,
            theme_reload_generation: 0,
            theme_reload_pending: None,
            session_owner: !separate_window,
            tabs: Vec::new(),
            closed_tabs: VecDeque::new(),
            split_pair: None,
            active: 0,
            next_tab: 1,
            folder_tree: FolderTree::new(),
            tree_expanded: BTreeSet::new(),
            drag_files: None,
            external_drag: None,
            native_drag: None,
            wayland_drag: None,
            wayland_drag_probed: false,
            release_primary: false,
            marquee: None,
            drop_areas: Vec::new(),
            drop_targets_active: false,
            scan_sender,
            scan_receiver,
            view_sender,
            view_receiver,
            remote_scan_sender,
            remote_scan_receiver,
            remote_preview_sender,
            remote_preview_receiver,
            remote_download_sender,
            remote_download_receiver,
            remote_download_busy: false,
            remote_download_active: None,
            remote_download_queue: remote_download::DownloadQueue::default(),
            remote_download_queue_paused: false,
            remote_download_cancel: Arc::new(AtomicBool::new(false)),
            remote_download_bytes: Arc::new(AtomicU64::new(0)),
            remote_download_directory,
            remote_upload_sender,
            remote_upload_receiver,
            remote_upload_busy: false,
            remote_upload_cancel: Arc::new(AtomicBool::new(false)),
            remote_upload_open: false,
            remote_upload_target: String::new(),
            remote_upload_source: String::new(),
            remote_upload_username: String::new(),
            remote_upload_domain: String::new(),
            remote_upload_password: String::new(),
            remote_upload_password_visible: false,
            remote_upload_allow_http: false,
            remote_staging_sender,
            remote_staging_receiver,
            remote_staging_result: None,
            remote_staging_busy: false,
            refresh_sender,
            refresh_receiver,
            volume_sender,
            volume_receiver,
            volume_connect_open: false,
            volume_connect_uri: String::new(),
            volume_connect_last_target: String::new(),
            volume_connect_smb: true,
            volume_connect_server: String::new(),
            volume_connect_share: String::new(),
            volume_connect_show_discovery: false,
            volume_connect_user: String::new(),
            volume_connect_domain: String::new(),
            volume_connect_password: String::new(),
            volume_connect_remember: false,
            volume_unlock_target: None,
            volume_unlock_password: String::new(),
            keyring_loaded_uri: None,
            keyring_sender,
            keyring_receiver,
            keyring_busy: false,
            discovery_sender,
            discovery_receiver,
            discovery_open: false,
            discovery_busy: false,
            discovery_hosts: Vec::new(),
            discovery_error: None,
            discovery_cancel: Arc::new(AtomicBool::new(false)),
            volume_confirm: None,
            volume_busy: false,
            preview_sender,
            preview_receiver,
            preview_generation: 0,
            preview_worker_running: false,
            preview_pending: None,
            property_sender,
            property_receiver,
            analysis_sender,
            analysis_receiver,
            duplicate_sender,
            duplicate_receiver,
            duplicate_generation: 0,
            duplicate_cancel: Arc::new(AtomicBool::new(false)),
            launch_sender,
            launch_receiver,
            open_with_sender,
            open_with_receiver,
            trash_sender,
            trash_receiver,
            portal_sender,
            portal_receiver,
            open_with_generation: 0,
            open_with_cancel: Arc::new(AtomicBool::new(false)),
            analysis_worker_running: false,
            analysis_cancel: Arc::new(AtomicBool::new(false)),
            property_generation: 0,
            properties_tab: 0,
            property_worker_running: false,
            property_pending: None,
            op_sender,
            op_receiver,
            paste_preview_sender,
            paste_preview_receiver,
            paste_preview_generation: 0,
            paste_preview_cancel: Arc::new(AtomicBool::new(false)),
            operation_queue: OperationQueue::default(),
            active_operation: None,
            active_started: None,
            queue_paused: false,
            show_operations: false,
            recent_operations: VecDeque::new(),
            history_sender,
            history_receiver,
            history_done_receiver,
            pending_undo_origin: None,
            recovery_sender,
            recovery_receiver,
            recovery_generation: 0,
            recovery_records: Vec::new(),
            recovery_error: None,
            recovery_loading: false,
            recovery_rescan_requested: false,
            recovery_open: false,
            recovery_notice_fingerprint: None,
            recovery_comparison_sender,
            recovery_comparison_receiver,
            recovery_comparison_active: None,
            recovery_comparison_cancel: Arc::new(AtomicBool::new(false)),
            recovery_comparisons: HashMap::new(),
            recovery_resolution_confirm: None,
            recovery_resolution_active: false,
            remote_journal_sender,
            remote_journal_receiver,
            remote_journal_generation: 0,
            remote_journal_records: Vec::new(),
            remote_probe_records: Vec::new(),
            remote_journal_warnings: Vec::new(),
            remote_journal_error: None,
            remote_journal_loading: false,
            remote_journal_rescan_requested: false,
            remote_journal_confirm: None,
            clipboard: None,
            consumed_cut_paths: None,
            clipboard_sender,
            clipboard_receiver,
            clipboard_revision: 0,
            desktop_copy_running: false,
            pending_desktop_copy: None,
            desktop_read_running: false,
            desktop_read_revision: 0,
            next_paste_id: 0,
            pending_paste: None,
            dialog: None,
            archive_dialog: None,
            archive_sender,
            archive_receiver,
            archive_generation: 0,
            archive_cancel: Arc::new(AtomicBool::new(false)),
            status,
            busy: false,
            progress: None,
            cancel: Arc::new(AtomicBool::new(false)),
            volumes: vec![filesystem::MountedVolume {
                path: PathBuf::from("/"),
                network: false,
            }],
            volume_usage: HashMap::new(),
            volume_space: HashMap::new(),
            device_volumes: Vec::new(),
            last_refresh_check: Instant::now() - Duration::from_secs(30),
            places: vec![("Home", config::home()), ("Filesystem", PathBuf::from("/"))],
            templates: Vec::new(),
            dir_watcher: None,
            inline_rename: None,
            type_ahead: String::new(),
            type_ahead_at: None,
            last_grid_columns: 1,
            split_compare: false,
            refresh_in_flight: false,
            network_refresh_in_flight: false,
            network_checked: None,
            unreachable_mounts: HashSet::new(),
            preview_path: None,
            preview_loading: false,
            preview_content: None,
            preview_quick_look: false,
            thumbnails: ThumbnailManager::default(),
            dirty_config: false,
            focus_address: false,
            focus_search: false,
            breadcrumb_edit_address: false,
            aero_advanced_open: false,
            aqua_advanced_open: false,
            finder_advanced_open: false,
            chromeos_advanced_open: false,
            classic98_advanced_open: false,
            win10_ribbon_page: RibbonPage::Home,
            win10_ribbon_expanded: true,
            win10_advanced_open: false,
            native: native::State::default(),
        };
        if startup_locations.is_empty() {
            explorer.new_tab(config::home());
        } else {
            for location in startup_locations {
                match location {
                    Location::Local(path) => explorer.new_tab(path),
                    Location::Remote(remote) => {
                        explorer.new_tab(config::home());
                        explorer.navigate_remote(remote.uri);
                        // The local Home placeholder used to initialize the tab
                        // is not a real step in the restored history.
                        explorer.current_mut().back.clear();
                    }
                }
            }
            explorer.active = startup_active.min(explorer.tabs.len() - 1);
            explorer.remember_session();
        }
        if from_session {
            for (tab, (back, forward)) in explorer.tabs.iter_mut().zip(saved_histories) {
                tab.back = back;
                tab.forward = forward;
            }
            for (location, back, forward) in saved_closed {
                explorer.closed_tabs.push_back(TabSnapshot {
                    fallback_path: config::home(),
                    location,
                    query: String::new(),
                    back,
                    forward,
                    recursive_search: false,
                    content_search: false,
                });
            }
            explorer.remember_session();
        }
        explorer.check_unfinished_moves();
        explorer.check_unfinished_webdav_uploads();
        if explorer.theme_file.is_some() {
            // The worker owns all initial filesystem reads and requests a
            // repaint when the theme has been validated and applied.
            explorer.reload_theme_file(context, true);
        }
        explorer
    }

    fn poll_desktop(&mut self, context: &egui::Context) {
        if let Some(service) = self.desktop_service.as_mut()
            && let Ok(result) = service.ready.try_recv()
        {
            match result {
                Ok(connection) => service.connection = Some(connection),
                Err(error) => {
                    self.status = Some((format!("FileManager1 unavailable: {error}"), true))
                }
            }
        }
        // Desktop requests must not change the target behind a confirmation.
        if self.dialog.is_some()
            || self.archive_dialog.is_some()
            || self.volume_connect_open
            || self.volume_unlock_target.is_some()
            || self.volume_confirm.is_some()
            || self.discovery_open
            || self.recovery_open
        {
            return;
        }
        if let Some(path) = self.desktop_properties.pop_front() {
            self.open_properties(path);
            return;
        }
        let request = self
            .desktop_service
            .as_ref()
            .and_then(|service| service.requests.try_recv().ok());
        let Some(request) = request else { return };
        if self.tabs.len() > 96 {
            self.status = Some((
                "Close some tabs before opening more desktop requests".into(),
                true,
            ));
            return;
        }
        match request {
            desktop::Request::Folders(locations) => {
                for location in locations {
                    match location {
                        Location::Local(path) => self.new_tab(path),
                        Location::Remote(remote) => {
                            self.new_tab(config::home());
                            self.navigate_remote(remote.uri);
                        }
                    }
                }
            }
            desktop::Request::Items(paths) => {
                let mut folders = std::collections::BTreeMap::<PathBuf, BTreeSet<PathBuf>>::new();
                for path in paths {
                    let parent = path.parent().unwrap_or(Path::new("/")).to_path_buf();
                    folders.entry(parent).or_default().insert(path);
                }
                for (parent, paths) in folders {
                    self.new_tab(parent);
                    self.current_mut().pending_reveal = paths;
                }
            }
            desktop::Request::Properties(paths) => {
                self.desktop_properties.extend(paths);
                if let Some(path) = self.desktop_properties.pop_front() {
                    self.open_properties(path);
                }
            }
        }
        context.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Journal inspection never blocks the UI thread.
    fn check_unfinished_moves(&mut self) {
        if self.recovery_loading {
            // A disconnected mount can stall metadata probes. Never spawn an
            // unbounded number of overlapping recovery scan threads.
            self.recovery_rescan_requested = true;
            return;
        }
        self.recovery_generation = self.recovery_generation.wrapping_add(1);
        let generation = self.recovery_generation;
        self.recovery_loading = true;
        self.recovery_resolution_active = false;
        self.recovery_comparisons.clear();
        self.recovery_resolution_confirm = None;
        self.recovery_comparison_cancel
            .store(true, Ordering::Relaxed);
        let sender = self.recovery_sender.clone();
        thread::spawn(move || {
            let result = journal::inspect_incomplete();
            let _ = sender.send((generation, result));
        });
    }

    /// WebDAV evidence lives in local private state. Never query, change,
    /// delete or replay a remote server during startup/recovery inspection.
    fn check_unfinished_webdav_uploads(&mut self) {
        if self.remote_journal_loading {
            self.remote_journal_rescan_requested = true;
            return;
        }
        self.remote_journal_generation = self.remote_journal_generation.wrapping_add(1);
        let generation = self.remote_journal_generation;
        self.remote_journal_loading = true;
        let sender = self.remote_journal_sender.clone();
        thread::spawn(move || {
            let result = remote_upload_journal::inspect_evidence_for_review()
                .map_err(|error| error.to_string());
            let _ = sender.send((generation, result));
        });
    }

    fn acknowledge_webdav_upload(&mut self, record: remote_upload_journal::Record) {
        if self.remote_journal_loading {
            return;
        }
        self.remote_journal_generation = self.remote_journal_generation.wrapping_add(1);
        let generation = self.remote_journal_generation;
        self.remote_journal_loading = true;
        let sender = self.remote_journal_sender.clone();
        thread::spawn(move || {
            let result = remote_upload_journal::acknowledge(&record)
                .and_then(|()| remote_upload_journal::inspect_evidence_for_review())
                .map_err(|error| error.to_string());
            let _ = sender.send((generation, result));
        });
    }

    fn acknowledge_webdav_probe(&mut self, record: remote_upload_journal::ProbeRecord) {
        if self.remote_journal_loading {
            return;
        }
        self.remote_journal_generation = self.remote_journal_generation.wrapping_add(1);
        let generation = self.remote_journal_generation;
        self.remote_journal_loading = true;
        let sender = self.remote_journal_sender.clone();
        thread::spawn(move || {
            let result = remote_upload_journal::acknowledge_probe(&record)
                .and_then(|()| remote_upload_journal::inspect_evidence_for_review())
                .map_err(|error| error.to_string());
            let _ = sender.send((generation, result));
        });
    }

    fn compare_recovery_record(&mut self, record: &journal::Record, staged: bool) {
        if self.recovery_comparison_active.is_some() || self.recovery_loading {
            return;
        }
        let id = record.id.clone();
        let source = record.source.clone();
        let destination = match (staged, record.staging.as_ref()) {
            (true, Some(path)) => path.join("payload"),
            (true, None) => return,
            _ => record.destination.clone(),
        };
        let generation = self.recovery_generation;
        let sender = self.recovery_comparison_sender.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.recovery_comparison_cancel = Arc::clone(&cancelled);
        self.recovery_comparisons.remove(&id);
        self.recovery_comparison_active = Some(id.clone());
        thread::spawn(move || {
            #[cfg(target_os = "linux")]
            let result = journal::compare_staged_copy(&source, &destination, &cancelled);
            #[cfg(not(target_os = "linux"))]
            let result = journal::compare_for_recovery(&source, &destination, &cancelled);
            let _ = sender.send((generation, id, staged, result));
        });
    }

    #[cfg(unix)]
    fn resolve_recovery_record(&mut self, id: String) {
        self.run_recovery_action(id, journal::resolve_verified_copy);
    }

    #[cfg(target_os = "linux")]
    fn publish_recovery_stage(&mut self, id: String) {
        self.run_recovery_action(id, journal::publish_verified_stage);
    }

    #[cfg(target_os = "linux")]
    fn adopt_recovery_stage(&mut self, id: String) {
        self.run_recovery_action(id, journal::adopt_legacy_verified_stage);
    }

    #[cfg(target_os = "linux")]
    fn discard_recovery_stage(&mut self, id: String) {
        self.run_recovery_action(id, journal::discard_verified_stage);
    }

    #[cfg(unix)]
    fn run_recovery_action(
        &mut self,
        id: String,
        action: fn(&str, &AtomicBool) -> std::io::Result<()>,
    ) {
        if self.recovery_loading || self.recovery_comparison_active.is_some() {
            return;
        }
        self.recovery_generation = self.recovery_generation.wrapping_add(1);
        let generation = self.recovery_generation;
        self.recovery_loading = true;
        self.recovery_resolution_active = true;
        self.recovery_resolution_confirm = None;
        self.recovery_comparisons.clear();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.recovery_comparison_cancel = Arc::clone(&cancelled);
        let sender = self.recovery_sender.clone();
        thread::spawn(move || {
            let result = match action(&id, &cancelled) {
                Ok(()) => journal::inspect_incomplete(),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                    journal::inspect_incomplete()
                }
                Err(error) => Err(error),
            };
            let _ = sender.send((generation, result));
        });
    }

    fn current(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn current_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn remember_session(&mut self) {
        if !self.session_owner {
            return;
        }
        let locations: Vec<_> = self.tabs.iter().map(Tab::location).collect();
        if self.config.remember_session(&locations, self.active) {
            self.dirty_config = true;
        }
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .map(|tab| (tab.location(), tab.back.clone(), tab.forward.clone()))
            .collect();
        let closed: Vec<_> = self
            .closed_tabs
            .iter()
            .map(|tab| (tab.location.clone(), tab.back.clone(), tab.forward.clone()))
            .collect();
        if self.config.remember_navigation(&tabs, &closed) {
            self.dirty_config = true;
        }
    }

    fn new_tab_at(&mut self, location: Location) {
        self.inline_rename = None;
        let previous = self.tabs.get(self.active).map(|tab| tab.id);
        let id = self.next_tab;
        self.next_tab += 1;
        let fallback = match &location {
            Location::Local(path) => path.clone(),
            Location::Remote(_) => self.current().path.clone(),
        };
        let mut tab = Tab::new(id, fallback);
        tab.set_location(location);
        self.tabs.push(tab);
        if let Some(previous) = previous {
            self.assign_split_tab(previous, id);
        }
        self.active = self.tabs.len() - 1;
        self.scan(self.active);
        self.remember_session();
    }

    fn new_tab(&mut self, path: PathBuf) {
        self.new_tab_at(Location::Local(path));
    }

    fn new_remote_tab(&mut self, uri: String) {
        match Location::parse(uri.into()) {
            Ok(remote @ Location::Remote(_)) => self.new_tab_at(remote),
            _ => self.status = Some(("Invalid network folder address".into(), true)),
        }
    }

    fn new_tab_like_current(&mut self) {
        self.new_tab_at(self.current().location());
    }

    fn assign_split_tab(&mut self, previous: u64, replacement: u64) {
        if let Some((left, right)) = self.split_pair {
            if previous == left {
                self.split_pair = Some((replacement, right));
            } else if previous == right {
                self.split_pair = Some((left, replacement));
            }
        }
    }

    /// Common tab dispatcher for keyboard, context menus and every rice shell.
    fn tab_command(&mut self, command: TabCommand) {
        self.inline_rename = None;
        match command {
            TabCommand::New => self.new_tab_like_current(),
            TabCommand::Activate(index) if index < self.tabs.len() => {
                if let Some((left, right)) = self.split_pair {
                    let target = self.tabs[index].id;
                    if target != left && target != right && self.tabs[index].remote_uri.is_none() {
                        self.split_pair = Some(if self.current().id == right {
                            (left, target)
                        } else {
                            (target, right)
                        });
                    }
                }
                self.active = index;
                if self.tabs[index].needs_refresh {
                    self.tabs[index].needs_refresh = false;
                    self.scan(index);
                }
                self.remember_session();
            }
            TabCommand::Close(index) if index < self.tabs.len() => self.close_tab(index),
            TabCommand::Duplicate(index) if index < self.tabs.len() => {
                let snapshot = TabSnapshot::capture(&self.tabs[index]);
                let previous = self.tabs[index].id;
                let id = self.next_tab;
                self.next_tab += 1;
                self.tabs.insert(index + 1, snapshot.restore(id));
                self.assign_split_tab(previous, id);
                self.active = index + 1;
                self.scan(self.active);
                self.remember_session();
            }
            TabCommand::ReopenClosed => {
                if let Some(snapshot) = self.closed_tabs.pop_back() {
                    let previous = self.current().id;
                    let id = self.next_tab;
                    self.next_tab += 1;
                    let index = self.active + 1;
                    self.tabs.insert(index, snapshot.restore(id));
                    self.assign_split_tab(previous, id);
                    self.active = index;
                    self.scan(index);
                    self.remember_session();
                }
            }
            TabCommand::Move { index, direction } if index < self.tabs.len() => {
                let target = index.checked_add_signed(isize::from(direction));
                if let Some(target) = target.filter(|&target| target < self.tabs.len()) {
                    self.tabs.swap(index, target);
                    self.active = active_after_swap(self.active, index, target);
                    self.remember_session();
                }
            }
            TabCommand::Cycle(direction) if self.tabs.len() > 1 => {
                let count = self.tabs.len();
                let index = if direction < 0 {
                    (self.active + count - 1) % count
                } else {
                    (self.active + 1) % count
                };
                self.tab_command(TabCommand::Activate(index));
            }
            _ => {}
        }
    }

    /// Unified commands keep file behavior independent of the active rice skin.
    fn navigation_command(&mut self, command: NavigationCommand) {
        match command {
            NavigationCommand::Back => self.history(true),
            NavigationCommand::Forward => self.history(false),
            NavigationCommand::Parent => self.parent(),
            NavigationCommand::Refresh => self.scan(self.active),
            NavigationCommand::Hidden => self.toggle_hidden(),
            NavigationCommand::Split => self.toggle_split_view(),
            NavigationCommand::NewWindow => self.spawn_window(),
        }
    }

    fn file_command(&mut self, command: FileCommand) {
        match command {
            FileCommand::NewFolder if self.native_skin().is_some() => {
                self.native_new_folder();
            }
            FileCommand::NewFolder => {
                self.dialog = Some(Dialog::Name {
                    mode: NameMode::Folder(self.current().path.clone()),
                    value: String::new(),
                });
            }
            FileCommand::Copy => self.copy_selection(false),
            FileCommand::Cut => self.copy_selection(true),
            FileCommand::Paste => self.paste(),
            FileCommand::Rename => self.rename_selected(),
            FileCommand::Trash => self.ask_trash(),
            FileCommand::Delete => self.ask_delete(),
            FileCommand::Properties => {
                if let Some(path) = self.selected_paths().first().cloned() {
                    self.open_properties(path);
                }
            }
        }
    }

    fn toggle_split_view(&mut self) {
        if self.split_pair.is_some() {
            self.split_pair = None;
            return;
        }
        if self.current().remote_uri.is_some() {
            self.status = Some((
                "Split view currently supports local folders only".into(),
                true,
            ));
            return;
        }
        let left = self.current().id;
        let other = self
            .tabs
            .iter()
            .find(|tab| tab.id != left && tab.remote_uri.is_none())
            .map(|tab| tab.id);
        let right = match other {
            Some(id) => id,
            None => {
                self.new_tab_like_current();
                self.current().id
            }
        };
        self.split_pair = Some((left, right));
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == left) {
            self.active = index;
        }
        self.remember_session();
    }

    fn split_indices(&self) -> Option<(usize, usize)> {
        resolve_split_tabs(&self.tabs, self.split_pair)
    }

    fn finish_drag(&mut self, context: &egui::Context, frame: &eframe::Frame) {
        if context.input(|input| input.key_pressed(Key::Escape)) {
            self.drag_files = None;
            return;
        }
        if self.drag_files.is_none() {
            return;
        }
        let viewport = context.content_rect();
        let (focused, released, pos) = context.input(|input| {
            (
                input.focused,
                input.pointer.any_released(),
                input.pointer.latest_pos(),
            )
        });
        let left_window = !focused || pos.is_some_and(|p| !viewport.shrink(12.0).contains(p));
        if left_window && self.external_drag.is_none() && self.native_drag.is_none() {
            if let Some(source) = self.drag_files.take() {
                if crate::xdnd::is_x11_session_available() && !source.paths.is_empty() {
                    crate::xdnd::release_winit_pointer_grab(frame);
                    let rx = crate::xdnd::start_native_drag(source.paths.clone());
                    self.native_drag = Some((source, rx));
                } else if let Some(wayland) = self.wayland_drag.as_ref()
                    && !source.paths.is_empty()
                {
                    let scale = context.input(|input| input.viewport().native_pixels_per_point);
                    let scale = scale.unwrap_or(1.0).ceil() as i32;
                    match wayland.start_drag(source.paths.clone(), scale) {
                        Ok(rx) => {
                            self.release_primary = true;
                            self.native_drag = Some((source, rx));
                        }
                        Err(_) => self.start_external_drag_paths(&source.paths),
                    }
                } else {
                    self.start_external_drag_paths(&source.paths);
                }
            }
            return;
        }
        if !focused {
            self.drag_files = None;
            return;
        }
        if !released {
            return;
        }
        let Some(source) = self.drag_files.take() else {
            return;
        };
        let Some(position) = pos else {
            return;
        };
        let modifiers = context.input(|input| input.modifiers);
        self.drop_files_at(source, position, modifiers);
    }

    fn drop_files_at(&mut self, source: DragFiles, position: Pos2, modifiers: Modifiers) {
        let target = self.drop_destination(position);
        let Some((tab_id, destination, folder)) = target else {
            return;
        };
        if source.source_tab == tab_id && !folder {
            return;
        }
        let moves = drop_moves(&source.paths, &destination, modifiers.shift, modifiers.ctrl);
        let action = match drop_action(&source.paths, &destination, moves) {
            Ok(Some(action)) => action,
            Ok(None) => return,
            Err(error) => {
                self.status = Some((error.into(), true));
                return;
            }
        };
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == tab_id) {
            self.tab_command(TabCommand::Activate(index));
        }
        self.run_action(action);
    }

    fn drop_area_at(&self, position: Pos2) -> Option<&DropArea> {
        self.drop_areas
            .iter()
            .rev()
            .filter(|area| area.rect.contains(position))
            .max_by_key(|area| area.folder)
    }

    fn drop_destination(&self, position: Pos2) -> Option<(u64, PathBuf, bool)> {
        self.drop_area_at(position)
            .map(|area| (area.tab_id, area.destination.clone(), area.folder))
    }

    fn paint_drag_feedback(&self, context: &egui::Context) {
        let hovered_external = context.input(|input| input.raw.hovered_files.len());
        let internal = self.drag_files.as_ref();
        if internal.is_none() && hovered_external == 0 {
            return;
        }
        let Some(position) = context.input(|input| input.pointer.latest_pos()) else {
            return;
        };
        let modifiers = context.input(|input| input.modifiers);
        let painter = context.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("file_drag_feedback"),
        ));
        let radius = if self.theme.shell_kind() == ShellKind::Classic {
            0.0
        } else {
            self.theme.metrics.rounding.clamp(4, 10) as f32
        };

        let (count, primary_name, primary_is_dir) = if let Some(source) = internal {
            let first = source.paths.first();
            let name = first
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Item".into());
            let is_dir = first.is_some_and(|p| p.is_dir());
            (source.paths.len(), name, is_dir)
        } else {
            let label = if hovered_external == 1 {
                "External file".into()
            } else {
                format!("{hovered_external} external files")
            };
            (hovered_external, label, false)
        };

        let target = self.drop_area_at(position);
        enum DropState {
            ValidCopy,
            ValidMove,
            Neutral,
            Invalid,
        }

        let (action_badge, action_text, hint_text, accent, state) = if let Some(area) = target {
            let dest_name = area
                .destination
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| area.destination.display().to_string());
            if let Some(source) = internal {
                let moving = drop_moves(
                    &source.paths,
                    &area.destination,
                    modifiers.shift,
                    modifiers.ctrl,
                );
                match drop_action(&source.paths, &area.destination, moving) {
                    Ok(Some(_)) => {
                        if moving {
                            (
                                "→",
                                format!("Move to {dest_name}"),
                                Some("Ctrl = Copy"),
                                Color32::from_rgb(202, 114, 24),
                                DropState::ValidMove,
                            )
                        } else {
                            (
                                "+",
                                format!("Copy to {dest_name}"),
                                Some("Shift = Move"),
                                self.theme.palette.accent(),
                                DropState::ValidCopy,
                            )
                        }
                    }
                    Ok(None) => (
                        "·",
                        "Already in this folder".into(),
                        None,
                        self.theme.palette.muted(),
                        DropState::Neutral,
                    ),
                    Err(error) => (
                        "✕",
                        error.into(),
                        None,
                        Color32::from_rgb(186, 52, 52),
                        DropState::Invalid,
                    ),
                }
            } else if self.current().remote_uri.is_some() {
                (
                    "✕",
                    "Remote view is read-only".into(),
                    None,
                    Color32::from_rgb(186, 52, 52),
                    DropState::Invalid,
                )
            } else {
                (
                    "+",
                    format!("Copy into {dest_name}"),
                    None,
                    self.theme.palette.accent(),
                    DropState::ValidCopy,
                )
            }
        } else {
            (
                "·",
                "Drop onto a folder, tab, or pane".into(),
                None,
                self.theme.palette.muted(),
                DropState::Neutral,
            )
        };

        // Native cursor feedback matching the drop state.
        context.set_cursor_icon(match state {
            DropState::ValidCopy => egui::CursorIcon::Copy,
            DropState::ValidMove => egui::CursorIcon::Move,
            DropState::Invalid => egui::CursorIcon::NoDrop,
            DropState::Neutral => egui::CursorIcon::Grabbing,
        });

        // Soft translucent highlight + crisp border on the hovered drop target.
        if let Some(area) = target {
            let [r, g, b, _] = accent.to_array();
            let fill_alpha = match state {
                DropState::ValidCopy | DropState::ValidMove => 34,
                DropState::Invalid => 28,
                DropState::Neutral => 18,
            };
            painter.rect_filled(
                area.rect.shrink(1.0),
                radius.min(6.0),
                Color32::from_rgba_unmultiplied(r, g, b, fill_alpha),
            );
            painter.rect_stroke(
                area.rect.shrink(1.0),
                radius.min(6.0),
                egui::Stroke::new(2.0, accent),
                egui::StrokeKind::Inside,
            );
        }

        // Truncate primary filename cleanly for the floating ghost card.
        let short_name = if primary_name.chars().count() > 26 {
            let head: String = primary_name.chars().take(25).collect();
            format!("{head}…")
        } else {
            primary_name
        };
        let title_galley = painter.layout_no_wrap(
            short_name,
            egui::FontId::proportional(12.5),
            self.theme.palette.text(),
        );
        let subtitle = match hint_text {
            Some(hint) => format!("{action_text}  ·  {hint}"),
            None => action_text,
        };
        let sub_galley = painter.layout_no_wrap(subtitle, egui::FontId::proportional(11.0), accent);

        let badge_pad = if count > 1 { 30.0 } else { 10.0 };
        let card_w = (title_galley.size().x + 42.0 + badge_pad)
            .max(sub_galley.size().x + 46.0)
            .clamp(190.0, 380.0);
        let card_h = 48.0;
        let viewport = context.content_rect();
        let raw_pos = position + egui::vec2(16.0, 16.0);
        let clamped_x = raw_pos
            .x
            .min((viewport.right() - card_w - 10.0).max(viewport.left() + 6.0));
        let clamped_y = raw_pos
            .y
            .min((viewport.bottom() - card_h - 10.0).max(viewport.top() + 6.0));
        let card = Rect::from_min_size(Pos2::new(clamped_x, clamped_y), egui::vec2(card_w, card_h));

        let panel = self.theme.palette.panel();
        let [pr, pg, pb, _] = panel.to_array();
        let card_bg = Color32::from_rgba_unmultiplied(pr, pg, pb, 240);
        let card_border = self.theme.palette.border();

        // Soft drop shadow + stacked back cards when dragging multiple items.
        painter.rect_filled(
            card.translate(egui::vec2(2.0, 4.0)),
            radius,
            Color32::from_rgba_unmultiplied(0, 0, 0, 38),
        );
        if count > 1 {
            let stack_layers = if count > 2 { 2 } else { 1 };
            for layer in (1..=stack_layers).rev() {
                let offset = egui::vec2(layer as f32 * 4.0, layer as f32 * 3.0);
                let back = card.translate(offset);
                painter.rect_filled(
                    back,
                    radius,
                    Color32::from_rgba_unmultiplied(pr, pg, pb, 215),
                );
                painter.rect_stroke(
                    back,
                    radius,
                    egui::Stroke::new(1.0, card_border),
                    egui::StrokeKind::Inside,
                );
            }
        }

        // Main floating ghost card.
        painter.rect_filled(card, radius, card_bg);
        painter.rect_stroke(
            card,
            radius,
            egui::Stroke::new(1.2, accent),
            egui::StrokeKind::Inside,
        );

        // Mini file/folder icon on the left side of the card.
        let ic = Pos2::new(card.left() + 19.0, card.top() + 18.0);
        if primary_is_dir {
            painter.rect_filled(
                Rect::from_min_max(ic + egui::vec2(-8.0, -6.0), ic + egui::vec2(-1.0, -3.0)),
                1.0,
                Color32::from_rgb(225, 174, 62),
            );
            painter.rect_filled(
                Rect::from_min_max(ic + egui::vec2(-8.0, -3.5), ic + egui::vec2(8.0, 6.5)),
                2.0,
                Color32::from_rgb(245, 198, 78),
            );
        } else {
            let doc = Rect::from_min_max(ic + egui::vec2(-6.5, -7.5), ic + egui::vec2(6.5, 7.5));
            painter.rect_filled(doc, 1.5, Color32::WHITE);
            painter.rect_stroke(
                doc,
                1.5,
                egui::Stroke::new(1.1, self.theme.palette.muted()),
                egui::StrokeKind::Inside,
            );
            painter.line_segment(
                [ic + egui::vec2(-3.5, -2.0), ic + egui::vec2(3.5, -2.0)],
                egui::Stroke::new(1.1, self.theme.palette.muted()),
            );
            painter.line_segment(
                [ic + egui::vec2(-3.5, 2.0), ic + egui::vec2(2.5, 2.0)],
                egui::Stroke::new(1.1, self.theme.palette.muted()),
            );
        }

        // Primary filename.
        painter.galley(
            Pos2::new(card.left() + 34.0, card.top() + 9.0),
            title_galley,
            self.theme.palette.text(),
        );

        // Action badge circle + destination subtitle.
        let badge_c = Pos2::new(card.left() + 19.0, card.bottom() - 13.0);
        painter.circle_filled(badge_c, 7.0, accent);
        painter.text(
            badge_c,
            Align2::CENTER_CENTER,
            action_badge,
            egui::FontId::proportional(10.5),
            Color32::WHITE,
        );
        painter.galley(
            Pos2::new(card.left() + 34.0, card.bottom() - 19.5),
            sub_galley,
            accent,
        );

        // Multi-item pill counter in the top-right corner of the card.
        if count > 1 {
            let count_text = count.to_string();
            let count_pos = Pos2::new(card.right() - 16.0, card.top() + 15.0);
            painter.circle_filled(count_pos, 9.5, accent);
            painter.text(
                count_pos,
                Align2::CENTER_CENTER,
                count_text,
                egui::FontId::proportional(10.5),
                Color32::WHITE,
            );
        }
    }

    fn accept_external_drop(&mut self, context: &egui::Context) {
        let files: Vec<_> = context.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        if files.is_empty() {
            return;
        }
        if self.current().remote_uri.is_some() {
            self.status = Some((
                "Remote browsing is read-only; drag-in is disabled".into(),
                true,
            ));
            return;
        }
        let position = context.input(|input| input.pointer.latest_pos());
        let target = position.and_then(|position| self.drop_destination(position));
        if position.is_some() && target.is_none() {
            self.status = Some(("Drop onto a local folder, tab or file pane".into(), true));
            return;
        }
        let destination = target
            .as_ref()
            .map_or_else(|| self.current().path.clone(), |(_, path, _)| path.clone());
        let action = match drop_action(&files, &destination, false) {
            Ok(Some(action)) => action,
            Ok(None) => return,
            Err(error) => {
                self.status = Some((error.into(), true));
                return;
            }
        };
        if let Some((id, _, _)) = target
            && let Some(index) = self.tabs.iter().position(|tab| tab.id == id)
        {
            self.tab_command(TabCommand::Activate(index));
        }
        self.run_action(action);
    }

    fn start_external_drag(&mut self) {
        let selected = self.selected_paths();
        self.start_external_drag_paths(&selected);
    }

    fn start_external_drag_paths(&mut self, paths: &[PathBuf]) {
        if self.current().remote_uri.is_some() {
            self.status = Some((
                "External drag only supports local files; download remote files first".into(),
                true,
            ));
            return;
        }
        if self.external_drag.is_some() {
            self.status = Some((
                "An external drag source is already active; finish it before starting another"
                    .into(),
                true,
            ));
            return;
        }
        match crate::external_drag::launch(paths) {
            Ok(session) => {
                let helper = session.helper;
                self.external_drag = Some(session);
                self.status = Some((
                    format!("Opened native {helper} drag source; drag into the target app"),
                    false,
                ));
            }
            Err(error) => self.status = Some((error, true)),
        }
    }

    fn spawn_window(&mut self) {
        if self.current().remote_uri.is_some() {
            self.status = Some((
                "New windows currently support local folders only".into(),
                true,
            ));
            return;
        }
        self.spawn_window_for(self.current().path.clone());
    }

    fn spawn_window_for(&mut self, path: PathBuf) {
        let program = match std::env::current_exe() {
            Ok(path) => path,
            Err(error) => {
                self.status = Some((format!("Cannot locate executable: {error}"), true));
                return;
            }
        };
        let mut command = Command::new(program);
        command.arg("--separate-window");
        if self.config.follow_rice
            && self.theme_file.is_some()
            && self.theme_file == native::menus::session_profile()
        {
            // The new window finds the session's look by itself, in time for
            // its first frame.
        } else if let Some(path) = self.theme_file.as_ref() {
            command.arg("--theme-file").arg(path);
        } else {
            command.arg("--theme").arg(&self.theme.id);
        }
        command.arg("--").arg(&path);
        match command.spawn() {
            Ok(_) => self.status = Some(("Opened a separate Explorer window".into(), false)),
            Err(error) => self.status = Some((format!("Cannot open window: {error}"), true)),
        }
    }

    fn close_tab(&mut self, index: usize) {
        self.inline_rename = None;
        if self.tabs.len() == 1 {
            self.navigate(config::home());
            return;
        }
        if self.closed_tabs.len() == MAX_CLOSED_TABS {
            self.closed_tabs.pop_front();
        }
        self.closed_tabs
            .push_back(TabSnapshot::capture(&self.tabs[index]));
        self.tabs[index].cancel_scan();
        self.tabs[index].clear_remote_preview();
        if self.split_pair.is_some_and(|(left, right)| {
            left == self.tabs[index].id || right == self.tabs[index].id
        }) {
            self.split_pair = None;
        }
        self.tabs.remove(index);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if index < self.active {
            self.active -= 1;
        }
        self.remember_session();
    }

    fn scan(&mut self, index: usize) {
        let show_hidden = self.config.show_hidden;
        let tab = &mut self.tabs[index];
        tab.needs_refresh = false;
        let cancel = tab.next_scan_token();
        tab.generation += 1;
        if tab.remote_uri.is_none() && native::is_computer(&tab.path) {
            // The drive overview is drawn from the list of volumes.
            tab.cancel_view();
            tab.entries = Arc::default();
            tab.visible.clear();
            tab.selected.clear();
            tab.error = None;
            tab.scan_warning = None;
            tab.loading = false;
            return;
        }
        tab.loading = true;
        tab.error = None;
        tab.scan_warning = None;
        if let Some(uri) = tab.remote_uri.clone() {
            tab.clear_remote_preview();
            let sender = self.remote_scan_sender.clone();
            let id = tab.id;
            let generation = tab.generation;
            let query = tab.query.trim().to_owned();
            let recursive = tab.recursive_search;
            thread::spawn(move || {
                let result = if query.is_empty() {
                    volume::list_remote(&uri, show_hidden, &cancel).map(|entries| {
                        volume::RemoteSearch {
                            entries,
                            notice: None,
                        }
                    })
                } else {
                    volume::search_remote(&uri, &query, recursive, show_hidden, &cancel)
                };
                if !cancel.load(Ordering::Relaxed) {
                    let _ = sender.send(RemoteScanResult {
                        tab: id,
                        generation,
                        uri,
                        result,
                    });
                }
            });
            return;
        }
        let task = (tab.id, tab.generation, tab.path.clone());
        let searching = (tab.recursive_search || tab.content_search) && !tab.query.is_empty();
        let recursive = tab.recursive_search;
        let contents = tab.content_search;
        let query = tab.query.clone();
        let sender = self.scan_sender.clone();
        thread::spawn(move || {
            let (path, reveal) = match filesystem::navigation_target(&task.2) {
                Ok(target) => target,
                Err(error) => {
                    let _ = sender.send(ScanResult {
                        tab: task.0,
                        generation: task.1,
                        path: task.2,
                        reveal: None,
                        result: Err(error),
                        folded_names: file_view::FoldedNames::default(),
                        dir_mtime: None,
                        free_space: None,
                    });
                    return;
                }
            };
            let mut result = if searching {
                filesystem::search_with_options(
                    &path,
                    &query,
                    show_hidden,
                    recursive,
                    contents,
                    &cancel,
                )
            } else {
                filesystem::scan_cancellable(&path, &cancel)
            };
            if let Ok(scan) = &mut result {
                scan.compact();
            }
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let dir_mtime = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok();
            let free_space = filesystem::free_space(&path);
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let folded_names = result
                .as_ref()
                .map(|scan| file_view::FoldedNames::from_entries(&scan.entries))
                .unwrap_or_default();
            let _ = sender.send(ScanResult {
                tab: task.0,
                generation: task.1,
                path,
                reveal,
                result,
                folded_names,
                dir_mtime,
                free_space,
            });
        });
    }

    fn refresh_all(&mut self) {
        let split = self.split_indices();
        for index in 0..self.tabs.len() {
            let visible =
                index == self.active || split.is_some_and(|(a, b)| index == a || index == b);
            if visible {
                self.tabs[index].needs_refresh = false;
                self.scan(index);
            } else {
                self.tabs[index].needs_refresh = true;
            }
        }
    }

    fn start_remote_preview(&mut self, uri: String) {
        if self.current().remote_uri.is_none()
            || !self
                .current()
                .remote_entries
                .iter()
                .any(|entry| entry.is_regular_file && entry.uri == uri)
        {
            self.status = Some((
                "Select an entry from the current network folder".into(),
                true,
            ));
            return;
        }
        let tab = self.current_mut();
        let cancel = tab.next_remote_preview_token(uri.clone());
        let id = tab.id;
        let generation = tab.remote_preview_generation;
        let sender = self.remote_preview_sender.clone();
        thread::spawn(move || {
            let result = volume::preview_remote_text(&uri, &cancel);
            if !cancel.load(Ordering::Relaxed) {
                let _ = sender.send(RemotePreviewResult {
                    tab: id,
                    generation,
                    uri,
                    result,
                });
            }
        });
    }

    fn start_remote_download(&mut self, uri: String, name: String, is_directory: bool) {
        if self.current().remote_uri.is_none()
            || !self.current().remote_entries.iter().any(|entry| {
                entry.is_directory == is_directory
                    && (is_directory || entry.is_regular_file)
                    && entry.uri == uri
                    && entry.name == name
            })
        {
            self.status = Some((
                "Select a regular file or folder from the network listing".into(),
                true,
            ));
            return;
        }
        // Only an explicitly selected absolute directory is accepted;
        // atomic no-overwrite publication protects existing names there.
        let destination = match remote_download::download_directory(&self.remote_download_directory)
        {
            Ok(directory) => directory,
            Err(error) => {
                self.status = Some((error.into(), true));
                return;
            }
        };
        if self.config.remote_download_directory.as_ref() != Some(&destination) {
            self.config.remote_download_directory = Some(destination.clone());
            self.dirty_config = true;
        }
        let job = remote_download::DownloadRequest {
            uri,
            encoded_name: name,
            directory: destination,
            is_directory,
        };
        if self.remote_download_active.as_ref() == Some(&(job.uri.clone(), job.directory.clone())) {
            self.status = Some(("This network entry is already downloading".into(), true));
            return;
        }
        if self.remote_download_busy || self.remote_download_queue_paused {
            self.status = Some(match self.remote_download_queue.enqueue(job) {
                Ok(waiting) => (
                    format!("Network download queued ({waiting} waiting)"),
                    false,
                ),
                Err(error) => (error.into(), true),
            });
        } else {
            self.launch_remote_download(job);
        }
    }

    fn launch_remote_download(&mut self, job: remote_download::DownloadRequest) {
        self.remote_download_active = Some((job.uri.clone(), job.directory.clone()));
        let cancelled = Arc::new(AtomicBool::new(false));
        let bytes = Arc::new(AtomicU64::new(0));
        self.remote_download_cancel = Arc::clone(&cancelled);
        self.remote_download_bytes = Arc::clone(&bytes);
        self.remote_download_busy = true;
        let sender = self.remote_download_sender.clone();
        thread::spawn(move || {
            let result = if job.is_directory {
                remote_download::download_folder(
                    &job.uri,
                    &job.encoded_name,
                    &job.directory,
                    &cancelled,
                    &bytes,
                )
            } else {
                remote_download::download(
                    &job.uri,
                    &job.encoded_name,
                    &job.directory,
                    &cancelled,
                    &bytes,
                )
            };
            let _ = sender.send(result);
        });
    }

    fn inspect_remote_staging(&mut self) {
        if self.remote_staging_busy {
            return;
        }
        let directory = match remote_download::download_directory(&self.remote_download_directory) {
            Ok(directory) => directory,
            Err(error) => {
                self.status = Some((error.into(), true));
                return;
            }
        };
        self.remote_staging_busy = true;
        self.remote_staging_result = None;
        let sender = self.remote_staging_sender.clone();
        thread::spawn(move || {
            let result =
                remote_download::inspect_staging(&directory).map_err(|error| error.to_string());
            let _ = sender.send((directory, result));
        });
    }

    fn start_next_remote_download(&mut self) {
        if !self.remote_download_busy
            && !self.remote_download_queue_paused
            && let Some(job) = self.remote_download_queue.dequeue()
        {
            self.launch_remote_download(job);
        }
    }

    fn open_remote_upload(&mut self) {
        let Some(target) = self.current().remote_uri.clone() else {
            return;
        };
        if !matches!(Location::parse(target.clone().into()),
            Ok(Location::Remote(location)) if matches!(location.scheme,
                crate::location::RemoteScheme::Dav | crate::location::RemoteScheme::Davs
                | crate::location::RemoteScheme::Sftp | crate::location::RemoteScheme::Smb))
        {
            self.status = Some(("This backend cannot prove an atomic no-replace publish; network writes stay disabled".into(), true));
            return;
        }
        self.remote_upload_target = target;
        self.remote_upload_source = self
            .tabs
            .iter()
            .find(|tab| tab.remote_uri.is_none() && tab.selected.len() == 1)
            .and_then(|tab| tab.selected.iter().next())
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        self.remote_upload_username.clear();
        self.remote_upload_domain.clear();
        volume::clear_password(&mut self.remote_upload_password);
        self.remote_upload_password_visible = false;
        self.remote_upload_allow_http = false;
        self.remote_upload_open = true;
    }

    fn remote_upload_dialog(&mut self, context: &egui::Context) {
        if !self.remote_upload_open {
            return;
        }
        let mut open = true;
        let mut upload = false;
        let is_sftp = self
            .remote_upload_target
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sftp://"));
        let is_smb = self
            .remote_upload_target
            .get(..6)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("smb://"));
        egui::Window::new(i18n::tr(if is_sftp {
            "Upload to SFTP · safe publication"
        } else if is_smb {
            "Upload to SMB · safe publication"
        } else {
            "Upload to WebDAV · safe publication"
        }))
            .open(&mut open)
            .collapsible(false)
            .default_width(490.0)
            .show(context, |ui| {
                ui.label(i18n::tr("Destination directory:"));
                ui.monospace(&self.remote_upload_target);
                ui.label(i18n::tr("Local regular file (absolute path):"));
                ui.add(egui::TextEdit::singleline(&mut self.remote_upload_source)
                    .desired_width(f32::INFINITY).hint_text("/home/user/Documents/file.txt"));
                ui.label(i18n::tr(if is_sftp {
                    "SSH username (blank = your SSH default):"
                } else if is_smb {
                    "SMB username (required):"
                } else {
                    "Username and password (or leave blank to try a saved login):"
                }));
                ui.add(egui::TextEdit::singleline(&mut self.remote_upload_username)
                    .desired_width(f32::INFINITY).hint_text(i18n::tr(if is_sftp { "SSH username" } else if is_smb { "SMB username" } else { "WebDAV username" })));
                if is_sftp {
                    ui.small(i18n::tr("Use a configured SSH key or SSH agent and a trusted known_hosts entry. Password login is unavailable in this safe upload path. Names and paths are restricted to ASCII letters, digits, spaces, dots, dashes and underscores."));
                } else {
                    ui.add(egui::TextEdit::singleline(&mut self.remote_upload_domain)
                        .desired_width(f32::INFINITY).hint_text(i18n::tr("Domain (optional)")));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.remote_upload_password)
                            .password(!self.remote_upload_password_visible)
                            .desired_width(380.0).hint_text(i18n::tr("Password")));
                        if ui.button(i18n::tr(if self.remote_upload_password_visible { "Hide" } else { "Show" })).clicked() {
                            self.remote_upload_password_visible = !self.remote_upload_password_visible;
                        }
                    });
                }
                if self.remote_upload_target.starts_with("dav://") {
                    ui.checkbox(&mut self.remote_upload_allow_http,
                        i18n::tr("Allow unencrypted HTTP for this upload"))
                        .on_hover_text(i18n::tr("HTTP may expose credentials and file contents on the network. Prefer davs:// with a trusted certificate."));
                }
                ui.separator();
                ui.small(i18n::tr(if is_sftp {
                    "RiceField probes OpenSSH hardlink collision safety, uploads into a private directory, reads every byte back, and publishes using an exclusive server-side hardlink. The server must support hardlink@openssh.com. Uncertain stages are recorded for manual review."
                } else if is_smb {
                    "RiceField requires SMB2/3, signed client connections and smbclient. It tests server-side no-replace hardlinks with competing clients before uploading a file. It then reads every staged byte back and publishes via a single hardlink. Access details use an ephemeral local pipe, never URL, arguments or disk. Servers lacking this capability remain read-only."
                } else {
                    "RiceField probes WebDAV overwrite protection, uploads a private stage and verifies every byte. The server must accept Overwrite:F; existing destinations are not replaced. Uncertain stages are recorded for manual review."
                }));
                upload = ui.add_enabled(!self.remote_upload_busy,
                    egui::Button::new(i18n::tr("Verify server and upload"))).clicked();
            });
        if upload {
            let source = PathBuf::from(self.remote_upload_source.trim());
            if !source.is_absolute() || self.remote_upload_source.trim().is_empty() {
                self.status = Some((
                    "Select a regular file using an absolute local path".into(),
                    true,
                ));
                return;
            }
            let request = remote_upload::UploadRequest {
                source,
                remote_directory: self.remote_upload_target.clone(),
                allow_insecure_http: self.remote_upload_allow_http,
                credentials: MountCredentials {
                    username: std::mem::take(&mut self.remote_upload_username),
                    domain: std::mem::take(&mut self.remote_upload_domain),
                    password: std::mem::take(&mut self.remote_upload_password),
                },
            };
            let cancelled = Arc::new(AtomicBool::new(false));
            self.remote_upload_cancel = Arc::clone(&cancelled);
            self.remote_upload_busy = true;
            let sender = self.remote_upload_sender.clone();
            thread::spawn(move || {
                let result = if request
                    .remote_directory
                    .get(..7)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sftp://"))
                {
                    remote_upload_sftp::upload(request, &cancelled)
                } else if request
                    .remote_directory
                    .get(..6)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("smb://"))
                {
                    remote_upload_smb::upload(request, &cancelled)
                } else {
                    remote_upload::upload(request, &cancelled)
                };
                let _ = sender.send(result);
            });
            self.remote_upload_open = false;
            self.remote_upload_password_visible = false;
            self.remote_upload_source.clear();
        } else if !open {
            volume::clear_password(&mut self.remote_upload_password);
            self.remote_upload_password_visible = false;
            self.remote_upload_open = false;
        }
    }

    fn toggle_hidden(&mut self) {
        self.config.show_hidden = !self.config.show_hidden;
        self.dirty_config = true;
        for index in 0..self.tabs.len() {
            if self.tabs[index].remote_uri.is_some()
                || self.tabs[index].recursive_search
                || self.tabs[index].content_search
            {
                self.scan(index);
            } else {
                self.rebuild_visible(index);
            }
        }
    }

    fn start_discovery(&mut self) {
        if self.discovery_busy {
            return;
        }
        self.discovery_open = true;
        self.discovery_busy = true;
        self.discovery_error = None;
        self.discovery_hosts.clear();
        self.discovery_cancel = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&self.discovery_cancel);
        let sender = self.discovery_sender.clone();
        thread::spawn(move || {
            let result = discovery::discover(&cancelled);
            let _ = sender.send(result);
        });
    }

    fn request_keyring(&mut self, forget: bool) {
        if self.keyring_busy || self.volume_connect_uri.is_empty() {
            return;
        }
        self.keyring_busy = true;
        let uri = self.volume_connect_uri.clone();
        let sender = self.keyring_sender.clone();
        thread::spawn(move || {
            let event = if forget {
                KeyringEvent::Forgotten {
                    result: keyring::forget(&uri),
                    uri,
                }
            } else {
                KeyringEvent::Loaded {
                    result: keyring::lookup(&uri),
                    uri,
                }
            };
            let _ = sender.send(event);
        });
    }

    fn open_network_login(&mut self, uri: String) {
        self.volume_connect_smb = uri.is_empty() || uri.starts_with("smb://");
        self.volume_connect_server = if self.volume_connect_smb {
            uri.strip_prefix("smb://")
                .unwrap_or("")
                .trim_end_matches('/')
                .to_owned()
        } else {
            String::new()
        };
        self.volume_connect_share.clear();
        self.volume_connect_show_discovery = false;
        self.volume_connect_last_target = uri.clone();
        self.volume_connect_uri = uri;
        self.volume_connect_user.clear();
        self.volume_connect_domain.clear();
        volume::clear_password(&mut self.volume_connect_password);
        self.volume_connect_remember = false;
        self.keyring_loaded_uri = None;
        self.volume_connect_open = true;
    }

    fn start_volume_action(&mut self, action: VolumeAction, remember_login: bool) {
        if self.volume_busy {
            return;
        }
        self.volume_busy = true;
        let sender = self.volume_sender.clone();
        thread::spawn(move || {
            let label = action.label();
            let connected_uri = match &action {
                VolumeAction::Connect(uri) | VolumeAction::ConnectAuthenticated(uri, _) => {
                    Some(uri.clone())
                }
                _ => None,
            };
            let result = volume::execute(&action).map(|()| {
                let mut message = format!("{label} succeeded. Refreshing mounted volumes…");
                if remember_login
                    && let VolumeAction::ConnectAuthenticated(uri, credentials) = &action
                {
                    match keyring::save(uri, credentials) {
                        Ok(()) => message.push_str(" Login saved in the Linux keyring."),
                        Err(error) => message.push_str(&format!(" Login was not saved: {error}")),
                    }
                }
                (message, connected_uri)
            });
            let _ = sender.send(result);
        });
    }

    pub(super) fn network_page(&mut self, ui: &mut egui::Ui, page: &network_page::PageStyle) {
        let theme = self.theme.clone();
        let mut action = None;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.panel())
                    .inner_margin(egui::Margin::same(14)),
            )
            .show(ui, |ui| {
                let state = network_page::PageState {
                    hosts: &self.discovery_hosts,
                    busy: self.discovery_busy,
                    error: self.discovery_error.as_deref(),
                };
                action = network_page::show(
                    ui,
                    page,
                    &state,
                    theme.palette.text(),
                    theme.palette.accent(),
                    theme.palette.selection(),
                    theme.palette.border(),
                    |source| i18n::tr(source).to_owned(),
                );
            });
        match action {
            Some(network_page::PageAction::Open(uri)) => self.navigate_remote(uri),
            Some(network_page::PageAction::OpenInNewTab(uri)) => {
                self.close_network_page();
                self.new_remote_tab(uri);
            }
            Some(network_page::PageAction::SignIn(uri)) => {
                self.close_network_page();
                self.open_network_login(uri);
            }
            Some(network_page::PageAction::Rescan) => self.start_discovery(),
            None => {}
        }
    }

    fn close_network_page(&mut self) {
        if self.discovery_open {
            self.discovery_cancel.store(true, Ordering::Relaxed);
            self.discovery_open = false;
        }
    }

    fn network_browser(&mut self, context: &egui::Context) {
        if !self.discovery_open || network_page::style(self.theme.shell_kind()).is_some() {
            return;
        }
        let mut open = true;
        let mut retry = false;
        let mut connect = None;
        let mut browse = None;
        let mut browse_new_tab = None;
        egui::Window::new(i18n::tr("Discover network computers"))
            .open(&mut open)
            .resizable(true)
            .default_width(440.0)
            .show(context, |ui| {
                ui.label(i18n::tr(
                    "Nearby advertised SMB/NAS servers (no automatic connections):",
                ));
                ui.horizontal(|ui| {
                    retry = ui
                        .add_enabled(
                            !self.discovery_busy,
                            egui::Button::new(i18n::tr("Scan again")),
                        )
                        .clicked();
                    if self.discovery_busy {
                        ui.spinner();
                        ui.label(i18n::tr("Looking for network shares…"));
                    }
                });
                if let Some(error) = &self.discovery_error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                } else if !self.discovery_busy && self.discovery_hosts.is_empty() {
                    ui.label(i18n::tr(
                        "No NAS was advertised. You can still connect using its address.",
                    ));
                }
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for host in &self.discovery_hosts {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(&host.label);
                                    ui.small(format!("{} · {}", host.uri, host.source));
                                });
                                if ui
                                    .button(i18n::tr("Browse shares"))
                                    .on_hover_text(i18n::tr(
                                        "List shares using GVfs; sign in when a share requires it",
                                    ))
                                    .clicked()
                                {
                                    browse = Some(host.uri.clone());
                                }
                                if ui
                                    .button(i18n::tr("New tab"))
                                    .on_hover_text(i18n::tr(
                                        "Browse this server without replacing the current folder",
                                    ))
                                    .clicked()
                                {
                                    browse_new_tab = Some(host.uri.clone());
                                }
                                if ui.button(i18n::tr("Sign in")).clicked() {
                                    connect = Some(host.uri.clone());
                                }
                            });
                            ui.separator();
                        }
                    });
            });
        if retry {
            self.start_discovery();
        }
        if let Some(uri) = browse_new_tab {
            self.discovery_cancel.store(true, Ordering::Relaxed);
            self.discovery_open = false;
            self.new_remote_tab(uri);
        } else if let Some(uri) = browse {
            self.discovery_cancel.store(true, Ordering::Relaxed);
            self.discovery_open = false;
            self.navigate_remote(uri);
        } else if let Some(uri) = connect {
            self.discovery_cancel.store(true, Ordering::Relaxed);
            self.discovery_open = false;
            self.open_network_login(uri);
        } else if !open {
            self.discovery_cancel.store(true, Ordering::Relaxed);
            self.discovery_open = false;
        }
    }

    fn volume_dialog(&mut self, context: &egui::Context) {
        if self.volume_connect_open {
            let mut open = true;
            let mut close_from_footer = false;
            let mut connect = false;
            let mut browse_shares = false;
            let height = (context.content_rect().height() - 32.0).max(220.0);
            let width = (context.content_rect().width() - 32.0).max(260.0);
            egui::Window::new(i18n::tr("Connect to NAS / network"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(460.0_f32.min(width))
                .max_width(width)
                .max_height(height)
                .show(context, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height((height - 96.0).max(116.0))
                        .show(ui, |ui| {
                            ui.heading(i18n::tr("Connect to your NAS"));
                            ui.small(i18n::tr("Enter its IP/hostname, or find a NAS on your local network."));
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.selectable_value(
                                    &mut self.volume_connect_smb,
                                    true,
                                    i18n::tr("SMB / NAS"),
                                );
                                ui.selectable_value(
                                    &mut self.volume_connect_smb,
                                    false,
                                    i18n::tr("Other protocols"),
                                );
                            });
                            ui.separator();
                            if self.volume_connect_smb {
                                ui.label(i18n::tr("Server or IP address"));
                                ui.add_sized(
                                    [ui.available_width(), 27.0],
                                    egui::TextEdit::singleline(&mut self.volume_connect_server)
                                        .hint_text("192.168.178.66 / nas.local / \\\\nas\\share"),
                                );
                                ui.label(i18n::tr("Share name (optional)"));
                                ui.add_sized(
                                    [ui.available_width(), 27.0],
                                    egui::TextEdit::singleline(&mut self.volume_connect_share)
                                        .hint_text("medien"),
                                );
                                ui.small(i18n::tr("Leave the share empty to browse available folders first."));
                                if ui
                                    .add_enabled(
                                        !self.discovery_busy,
                                        egui::Button::new(i18n::tr("Find NAS on network")),
                                    )
                                    .clicked()
                                {
                                    self.volume_connect_show_discovery = true;
                                    self.start_discovery();
                                }
                                if self.volume_connect_show_discovery {
                                    if self.discovery_busy {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.label(i18n::tr("Searching for advertised NAS servers…"));
                                        });
                                    }
                                    if let Some(error) = &self.discovery_error {
                                        ui.colored_label(Color32::LIGHT_RED, error);
                                    } else if !self.discovery_busy && self.discovery_hosts.is_empty() {
                                        ui.small(i18n::tr("No NAS found. Enter its IP address manually."));
                                    }
                                    egui::ScrollArea::vertical()
                                        .max_height(156.0)
                                        .show(ui, |ui| {
                                            for host in self.discovery_hosts.clone() {
                                                if ui
                                                    .add_sized(
                                                        [ui.available_width(), 29.0],
                                                        egui::Button::new(&host.label),
                                                    )
                                                    .on_hover_text(format!("{} · {}", host.uri, host.source))
                                                    .clicked()
                                                {
                                                    self.volume_connect_server = host
                                                        .uri
                                                        .trim_start_matches("smb://")
                                                        .trim_end_matches('/')
                                                        .to_owned();
                                                    self.volume_connect_share.clear();
                                                }
                                            }
                                        });
                                }
                            } else {
                                ui.label(i18n::tr("Network address"));
                                ui.add_sized(
                                    [ui.available_width(), 27.0],
                                    egui::TextEdit::singleline(&mut self.volume_connect_uri)
                                        .hint_text("sftp://server/path · davs://server/share"),
                                );
                                ui.small(i18n::tr("SFTP, WebDAV and MTP use a full network URI."));
                            }

                            // An address edit must never reuse a saved password
                            // from a different server/share.
                            let target = if self.volume_connect_smb {
                                crate::location::smb_target(
                                    &self.volume_connect_server,
                                    &self.volume_connect_share,
                                )
                                .map_err(str::to_owned)
                            } else {
                                match Location::parse(self.volume_connect_uri.clone().into()) {
                                    Ok(Location::Remote(remote)) => Ok(remote.uri),
                                    _ => Err("Enter a valid SFTP, WebDAV or MTP address".into()),
                                }
                            };
                            let current_target = target.as_ref().cloned().unwrap_or_default();
                            if current_target != self.volume_connect_last_target
                                || self
                                    .keyring_loaded_uri
                                    .as_ref()
                                    .is_some_and(|loaded| loaded != &current_target)
                            {
                                volume::clear_password(&mut self.volume_connect_password);
                                self.keyring_loaded_uri = None;
                                self.volume_connect_remember = false;
                            }
                            self.volume_connect_last_target = current_target.clone();
                            if self.volume_connect_smb {
                                self.volume_connect_uri = current_target;
                            }
                            match &target {
                                Ok(uri) => {
                                    ui.small(format!("{}: {uri}", i18n::tr("Target")));
                                }
                                Err(error) => {
                                    ui.colored_label(Color32::LIGHT_RED, error);
                                }
                            }

                            let selecting_share = self.volume_connect_smb
                                && target
                                    .as_ref()
                                    .is_ok_and(|uri| crate::location::smb_needs_share_selection(uri));
                            if selecting_share {
                                ui.small(i18n::tr("Browse the NAS to pick a share, then enter credentials if needed."));
                            } else {
                                ui.add_space(8.0);
                                ui.label(i18n::tr("Username (optional)"));
                                ui.add_sized(
                                    [ui.available_width(), 26.0],
                                    egui::TextEdit::singleline(&mut self.volume_connect_user)
                                        .hint_text(i18n::tr("NAS username")),
                                );
                                ui.label(i18n::tr("Password (optional)"));
                                ui.add_sized(
                                    [ui.available_width(), 26.0],
                                    egui::TextEdit::singleline(&mut self.volume_connect_password)
                                        .password(true)
                                        .hint_text(i18n::tr("NAS password")),
                                );
                                ui.collapsing(i18n::tr("Advanced login options"), |ui| {
                                    ui.label(i18n::tr("Domain / workgroup (optional):"));
                                    ui.add_sized(
                                        [ui.available_width(), 26.0],
                                        egui::TextEdit::singleline(&mut self.volume_connect_domain)
                                            .hint_text("WORKGROUP"),
                                    );
                                    ui.checkbox(
                                        &mut self.volume_connect_remember,
                                        i18n::tr("Remember login in Linux keyring"),
                                    )
                                    .on_hover_text(i18n::tr("Only after a successful connection. Requires libsecret-tools and an unlocked Secret Service; never stored in RiceField settings."));
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add_enabled(
                                                !self.keyring_busy && target.is_ok(),
                                                egui::Button::new(i18n::tr("Use saved login")),
                                            )
                                            .clicked()
                                        {
                                            self.request_keyring(false);
                                        }
                                        if ui
                                            .add_enabled(
                                                !self.keyring_busy && target.is_ok(),
                                                egui::Button::new(i18n::tr("Forget saved login")),
                                            )
                                            .clicked()
                                        {
                                            self.request_keyring(true);
                                        }
                                        if self.keyring_busy {
                                            ui.spinner();
                                        }
                                    });
                                    ui.small(i18n::tr("Credentials are never stored in the URL. Saving uses your Linux keyring."));
                                });
                            }
                            ui.add_space(4.0);
                        });
                    ui.separator();
                    let ready = if self.volume_connect_smb {
                        crate::location::smb_target(
                            &self.volume_connect_server,
                            &self.volume_connect_share,
                        )
                        .ok()
                    } else {
                        match Location::parse(self.volume_connect_uri.clone().into()) {
                            Ok(Location::Remote(remote)) => Some(remote.uri),
                            _ => None,
                        }
                    };
                    let selecting_share = ready.as_ref().is_some_and(|uri| {
                        self.volume_connect_smb
                            && crate::location::smb_needs_share_selection(uri)
                    });
                    ui.horizontal(|ui| {
                        if ui.button(i18n::tr("Cancel")).clicked() {
                            close_from_footer = true;
                        }
                        if ui
                            .add_enabled(
                                !self.volume_busy && ready.is_some(),
                                egui::Button::new(if selecting_share {
                                    i18n::tr("Browse shares")
                                } else {
                                    i18n::tr("Connect")
                                }),
                            )
                            .clicked()
                        {
                            browse_shares = selecting_share;
                            connect = !selecting_share;
                        }
                        if self.volume_busy {
                            ui.spinner();
                        }
                    });
                });
            if browse_shares {
                if let Ok(uri) = crate::location::smb_target(
                    &self.volume_connect_server,
                    &self.volume_connect_share,
                ) {
                    self.navigate_remote(uri);
                    self.volume_connect_open = false;
                    volume::clear_password(&mut self.volume_connect_password);
                    self.volume_connect_remember = false;
                    self.keyring_loaded_uri = None;
                }
            } else if connect {
                match Location::parse(self.volume_connect_uri.clone().into()) {
                    Ok(Location::Remote(remote)) => {
                        let credentials = MountCredentials {
                            username: self.volume_connect_user.clone(),
                            domain: self.volume_connect_domain.clone(),
                            password: std::mem::take(&mut self.volume_connect_password),
                        };
                        let action = if credentials.username.is_empty()
                            && credentials.domain.is_empty()
                            && credentials.password.is_empty()
                        {
                            VolumeAction::Connect(remote.uri)
                        } else {
                            VolumeAction::ConnectAuthenticated(remote.uri, credentials)
                        };
                        if self.volume_connect_remember
                            && !matches!(&action, VolumeAction::ConnectAuthenticated(_, _))
                        {
                            self.status =
                                Some(("Enter a password before saving a login".into(), true));
                            return;
                        }
                        let remember_login = self.volume_connect_remember;
                        self.start_volume_action(action, remember_login);
                        self.volume_connect_open = false;
                        self.volume_connect_uri.clear();
                        self.volume_connect_remember = false;
                        self.keyring_loaded_uri = None;
                    }
                    Ok(Location::Local(_)) => {
                        self.status = Some(("Enter a supported network URI".into(), true))
                    }
                    Err(error) => self.status = Some((error.into(), true)),
                }
            } else if !open || close_from_footer {
                volume::clear_password(&mut self.volume_connect_password);
                self.volume_connect_remember = false;
                self.keyring_loaded_uri = None;
                self.volume_connect_open = false;
            }
        }
        if let Some((object_path, label)) = self.volume_unlock_target.clone() {
            let mut open = true;
            let mut approve = false;
            egui::Window::new(i18n::tr("Unlock encrypted removable volume"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(context, |ui| {
                    ui.strong(label);
                    ui.label(i18n::tr("Enter the volume passphrase. UDisks2 and Polkit handle authorization; RiceField never saves this password."));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.volume_unlock_password)
                            .password(true)
                            .hint_text(i18n::tr("Volume passphrase")),
                    );
                    approve = ui
                        .add_enabled(
                            !self.volume_busy && !self.volume_unlock_password.is_empty(),
                            egui::Button::new(i18n::tr("Unlock volume")),
                        )
                        .clicked();
                });
            if approve {
                let credentials = MountCredentials {
                    username: String::new(),
                    domain: String::new(),
                    password: std::mem::take(&mut self.volume_unlock_password),
                };
                self.volume_unlock_target = None;
                self.start_volume_action(
                    VolumeAction::UnlockDevice(object_path, credentials),
                    false,
                );
            } else if !open {
                volume::clear_password(&mut self.volume_unlock_password);
                self.volume_unlock_target = None;
            }
        }
        if let Some(action) = self.volume_confirm.clone() {
            let mut approve = false;
            let mut dismiss = false;
            egui::Window::new(i18n::template(
                "Confirm {action}",
                &[("action", i18n::tr(action.label()).into())],
            ))
            .collapsible(false)
            .resizable(false)
            .show(context, |ui| {
                if matches!(action, VolumeAction::LockEncrypted(_)) {
                    ui.label(i18n::tr(
                        "Unmount all decrypted filesystems before locking this volume.",
                    ));
                    ui.label(i18n::tr(
                        "UDisks2 will refuse to lock a busy encrypted mapping.",
                    ));
                } else {
                    ui.label(i18n::tr(
                        "Open files or transfers on this volume may fail after disconnecting it.",
                    ));
                    ui.label(i18n::tr("Make sure writes are complete before continuing."));
                }
                ui.horizontal(|ui| {
                    approve = ui
                        .add_enabled(
                            !self.volume_busy,
                            egui::Button::new(i18n::tr(action.label())),
                        )
                        .clicked();
                    dismiss = ui.button(i18n::tr("Cancel")).clicked();
                });
            });
            if approve {
                self.start_volume_action(action, false);
            }
            if approve || dismiss {
                self.volume_confirm = None;
            }
        }
    }

    /// Read places, disks and folder times on workers. Network mounts get a
    /// worker of their own, so a server that does not answer delays nothing.
    fn start_inventory(&mut self, folders: Vec<(u64, PathBuf)>, context: &egui::Context) {
        fn times(folders: Vec<(u64, PathBuf)>) -> RefreshResult {
            RefreshResult::Folders(
                folders
                    .into_iter()
                    .map(|(id, path)| {
                        let modified = std::fs::metadata(&path)
                            .and_then(|meta| meta.modified())
                            .ok();
                        (id, path, modified)
                    })
                    .collect(),
            )
        }
        let check_network = !self.network_refresh_in_flight
            && self
                .network_checked
                .is_none_or(|when| when.elapsed() >= NETWORK_CHECK_INTERVAL);
        if check_network {
            self.network_refresh_in_flight = true;
            self.network_checked = Some(Instant::now());
        }
        let (sender, context) = (self.refresh_sender.clone(), context.clone());
        thread::spawn(move || {
            let send = |part| {
                let _ = sender.send(part);
                context.request_repaint();
            };
            send(RefreshResult::Places(config::sidebar_places()));
            let volumes = filesystem::mounted_volumes();
            send(RefreshResult::Volumes(volumes.clone()));
            let mounts: Vec<PathBuf> = volumes
                .iter()
                .filter(|volume| volume.network)
                .map(|volume| volume.path.clone())
                .collect();
            let (remote, local): (Vec<_>, Vec<_>) = folders
                .into_iter()
                .partition(|(_, path)| mounts.iter().any(|mount| path.starts_with(mount)));
            if check_network {
                let (sender, context) = (sender.clone(), context.clone());
                thread::spawn(move || {
                    let unreachable = network_mounts::unreachable(&mounts);
                    let _ = sender.send(RefreshResult::Unreachable(unreachable.clone()));
                    context.request_repaint();
                    let answering = remote
                        .into_iter()
                        .filter(|(_, path)| !network_mounts::covers(&unreachable, path))
                        .collect();
                    let _ = sender.send(times(answering));
                    let _ = sender.send(RefreshResult::VolumeSpace(compute_volume_space(
                        mounts
                            .iter()
                            .filter(|mount| !network_mounts::covers(&unreachable, mount)),
                    )));
                    let _ = sender.send(RefreshResult::NetworkDone);
                    context.request_repaint();
                });
            }
            send(RefreshResult::VolumeUsage(compute_volume_usage(&volumes)));
            send(RefreshResult::VolumeSpace(compute_volume_space(
                volumes
                    .iter()
                    .filter(|volume| !volume.network)
                    .map(|volume| &volume.path),
            )));
            send(times(local));
            send(RefreshResult::Templates(config::list_templates()));
            send(RefreshResult::Devices(crate::udisks2::volumes()));
            send(RefreshResult::LocalDone);
        });
    }

    /// Strength of a sidebar row: a place on a silent server is greyed.
    fn place_opacity(&self, path: &Path) -> f32 {
        if network_mounts::covers(&self.unreachable_mounts, path) {
            0.45
        } else {
            1.0
        }
    }

    fn navigate(&mut self, path: PathBuf) {
        self.close_network_page();
        if network_mounts::covers(&self.unreachable_mounts, &path) {
            // Listing it would block until the mount gives up. Ask again now;
            // the row turns normal as soon as the server answers.
            self.status = Some((
                format!("{} is not reachable right now", path.display()),
                true,
            ));
            self.network_checked = None;
            self.last_refresh_check = Instant::now() - Duration::from_secs(30);
            return;
        }
        self.inline_rename = None;
        self.thumbnails.clear_pending();
        if path == self.current().path && self.current().remote_uri.is_none() {
            self.scan(self.active);
            return;
        }
        self.preview_path = None;
        self.preview_content = None;
        self.preview_quick_look = false;
        self.apply_folder_view(&path);
        self.current_mut().visit(Location::Local(path));
        self.scan(self.active);
        self.remember_session();
    }

    fn navigate_address(&mut self, address: String) {
        match Location::parse(address.into()) {
            Ok(Location::Local(path)) => self.navigate(path),
            Ok(Location::Remote(remote)) => {
                self.navigate_remote(remote.uri);
            }
            Err(error) => {
                // Preserve the actual local tab; never scan an unsupported URI
                // as a relative filename or leak URI credentials into status.
                let existing = self
                    .current()
                    .remote_uri
                    .clone()
                    .unwrap_or_else(|| self.current().path.display().to_string());
                self.current_mut().address = existing;
                self.status = Some((error.into(), true));
            }
        }
    }

    fn navigate_remote(&mut self, uri: String) {
        self.close_network_page();
        self.inline_rename = None;
        self.thumbnails.clear_pending();
        if self.current().remote_uri.as_deref() == Some(&uri) {
            self.scan(self.active);
            return;
        }
        let Ok(remote @ Location::Remote(_)) = Location::parse(uri.into()) else {
            self.status = Some(("Invalid network address".into(), true));
            return;
        };
        self.preview_path = None;
        self.preview_content = None;
        self.preview_quick_look = false;
        self.current_mut().visit(remote);
        self.scan(self.active);
        self.remember_session();
    }

    fn history(&mut self, backwards: bool) {
        self.inline_rename = None;
        if self.current_mut().travel(backwards) {
            self.preview_path = None;
            self.preview_content = None;
            self.preview_quick_look = false;
            self.scan(self.active);
            self.remember_session();
        }
    }

    fn parent(&mut self) {
        if let Some(uri) = self.current().remote_uri.as_deref() {
            if let Some((parent, _)) = uri.trim_end_matches('/').rsplit_once('/')
                && parent.contains("://")
            {
                self.navigate_remote(parent.to_owned());
            }
            return;
        }
        if native::is_computer(&self.current().path) {
            return;
        }
        if let Some(parent) = self.current().path.parent().map(Path::to_path_buf) {
            self.navigate(parent);
        } else if self.native_skin().is_some() {
            self.navigate(PathBuf::from(native::COMPUTER));
        }
    }

    fn rebuild_visible(&mut self, index: usize) {
        let tab = &mut self.tabs[index];
        tab.view_cancel.store(true, Ordering::Relaxed);
        tab.view_revision = tab.view_revision.wrapping_add(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        tab.view_cancel = Arc::clone(&cancelled);
        if tab.entries.len() < BACKGROUND_VIEW_THRESHOLD {
            let visible = project_local_view(
                &tab.entries,
                &tab.folded_names,
                &tab.query,
                tab.content_search,
                &self.config,
                &cancelled,
            )
            .unwrap_or_default();
            self.finish_local_view(index, visible);
            return;
        }
        // The data set is shared without copying paths on the rendering thread.
        // While projecting, no stale/hidden selection may be acted upon.
        if tab.view_saved_selection.is_none() {
            tab.view_saved_selection = Some(std::mem::take(&mut tab.selected));
        }
        tab.visible.clear();
        tab.view_pending = true;
        tab.last_selected = None;
        let entries = Arc::clone(&tab.entries);
        let folded_names = Arc::clone(&tab.folded_names);
        let query = tab.query.clone();
        let content_search = tab.content_search;
        let config = self.config.clone();
        let id = tab.id;
        let scan_generation = tab.generation;
        let revision = tab.view_revision;
        let sender = self.view_sender.clone();
        thread::spawn(move || {
            if let Some(visible) = project_local_view(
                &entries,
                &folded_names,
                &query,
                content_search,
                &config,
                &cancelled,
            ) {
                let _ = sender.send(ViewResult {
                    tab: id,
                    scan_generation,
                    revision,
                    visible,
                });
            }
        });
    }

    fn finish_local_view(&mut self, index: usize, visible: Vec<usize>) {
        if commit_local_view(&mut self.tabs[index], visible) > 0 {
            self.status = Some((
                "Some requested items are missing or hidden by the current filters".into(),
                true,
            ));
        }
    }

    fn poll_background(&mut self, context: &egui::Context) {
        let native_outcome = self.native_drag.as_ref().map(|(_, rx)| rx.try_recv());
        if let Some(result) = native_outcome {
            match result {
                Ok(crate::xdnd::NativeDragOutcome::Dropped) => {
                    self.native_drag = None;
                    self.refresh_all();
                    self.status = Some(("Dropped into target application".into(), false));
                }
                Ok(crate::xdnd::NativeDragOutcome::Cancelled)
                | Err(mpsc::TryRecvError::Disconnected) => {
                    self.native_drag = None;
                }
                Ok(crate::xdnd::NativeDragOutcome::Unavailable(_)) => {
                    if let Some((source, _)) = self.native_drag.take() {
                        self.start_external_drag_paths(&source.paths);
                    }
                }
                Ok(crate::xdnd::NativeDragOutcome::ReturnedToWindow { x, y }) => {
                    if let Some((source, _)) = self.native_drag.take() {
                        // Surface-local logical pixels to egui points.
                        let native = context
                            .input(|input| input.viewport().native_pixels_per_point)
                            .unwrap_or(1.0);
                        let factor = native / context.pixels_per_point();
                        let position = Pos2::new(x as f32 * factor, y as f32 * factor);
                        let modifiers = context.input(|input| input.modifiers);
                        self.drop_files_at(source, position, modifiers);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let drag_result = self
            .external_drag
            .as_ref()
            .map(|session| (session.helper, session.completed.try_recv()));
        if let Some((helper, result)) = drag_result {
            match result {
                Ok(Ok(status)) if status.success() => {
                    self.external_drag = None;
                }
                Ok(Ok(status)) => {
                    self.external_drag = None;
                    self.status = Some((
                        format!(
                            "{helper} could not complete external drag (exit {status}); use Ctrl+C and paste if drag-and-drop is unavailable"
                        ),
                        true,
                    ));
                }
                Ok(Err(error)) => {
                    self.external_drag = None;
                    self.status = Some((format!("{helper} drag helper failed: {error}"), true));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.external_drag = None;
                    self.status = Some((
                        format!("{helper} drag helper exited without a result"),
                        true,
                    ));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        while let Some(error) = self.config_writer.next_error() {
            self.status = Some((format!("Cannot save preferences: {error}"), true));
        }
        while let Ok(message) = self.theme_reload_receiver.try_recv() {
            if !current_theme_reload(
                self.theme_file.as_deref(),
                self.theme_reload_pending,
                &message,
            ) {
                continue;
            }
            self.theme_reload_pending = None;
            self.theme_file_state = message.fingerprint;
            self.status.take_if(|(text, _)| text == LOADING_THEME);
            match message.theme {
                Ok(Some(theme)) => {
                    let theme = if self.follows_session_profile() {
                        reconcile_with_live_rice(theme, active_recipe::live_theme_id())
                    } else {
                        theme
                    };
                    self.theme = theme;
                    self.theme.apply(context);
                    if self.native_skin().is_none() {
                        self.status = Some(("External TOML theme reloaded".into(), false));
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.status = Some((
                        format!("Theme update rejected; previous theme preserved: {error}"),
                        true,
                    ));
                }
            }
        }
        if let Some(receiver) = &self.history_receiver {
            let mut events = Vec::new();
            while let Ok(event) = receiver.try_recv() {
                events.push(event);
            }
            for event in events {
                match event {
                    transfer_history::Event::Loaded(Ok(records)) => {
                        for record in records {
                            if self.recent_operations.len() >= MAX_RECENT_OPERATIONS {
                                break;
                            }
                            self.recent_operations
                                .push_back(CompletedOperation::from_history(record));
                        }
                    }
                    transfer_history::Event::Loaded(Err(error)) => {
                        self.status = Some((
                            format!(
                                "Previous transfer history unavailable (preserved unchanged): {error}"
                            ),
                            true,
                        ));
                    }
                    // A second window is normal: the first one keeps the
                    // history, so a held lock is nothing to warn about.
                    transfer_history::Event::SaveError(error)
                        if error.ends_with("(os error 11)") => {}
                    transfer_history::Event::SaveError(error) => {
                        self.status = Some((
                            format!("Transfer history could not be saved: {error}"),
                            true,
                        ));
                    }
                }
            }
        }
        while let Ok(report) = self.launch_receiver.try_recv() {
            self.status = Some(report);
        }
        while let Ok((generation, result)) = self.open_with_receiver.try_recv() {
            if let Some(Dialog::OpenWith {
                generation: active,
                apps,
                ..
            }) = self.dialog.as_mut()
                && *active == generation
            {
                *apps = Some(result);
            }
        }
        while let Ok(result) = self.portal_receiver.try_recv() {
            self.status = Some(match result {
                Ok(()) => (
                    "System app chooser requested; select an application in the desktop dialog"
                        .into(),
                    false,
                ),
                Err(error) => (format!("System app chooser unavailable: {error}"), true),
            });
        }
        while let Ok((generation, result)) = self.duplicate_receiver.try_recv() {
            if let Some(Dialog::Duplicates {
                generation: active,
                result: slot,
            }) = self.dialog.as_mut()
                && *active == generation
            {
                *slot = Some(result);
            }
        }
        self.thumbnails.poll(context);
        if self.folder_tree.poll() {
            context.request_repaint();
        }
        while let Ok(event) = self.archive_receiver.try_recv() {
            match event {
                ArchiveEvent::Listed { generation, result }
                    if generation == self.archive_generation =>
                {
                    if let Some(dialog) = self.archive_dialog.as_mut() {
                        dialog.running = false;
                        match result {
                            Ok(entries) => {
                                if let ArchiveMode::Browse {
                                    selected,
                                    entries: existing,
                                    ..
                                } = &mut dialog.mode
                                {
                                    *selected = (0..entries.len()).collect();
                                    *existing = Some(entries);
                                }
                            }
                            Err(error) => {
                                dialog.message = Some((error, true));
                            }
                        }
                    }
                }
                ArchiveEvent::Progress {
                    generation,
                    bytes,
                    path,
                } if generation == self.archive_generation => {
                    if let Some(dialog) = self.archive_dialog.as_mut() {
                        dialog.transferred = bytes;
                        dialog.current_file = path;
                    }
                }
                ArchiveEvent::Finished {
                    generation,
                    changed,
                    result,
                } if generation == self.archive_generation => {
                    let success = result.is_ok();
                    if let Some(dialog) = self.archive_dialog.as_mut() {
                        dialog.running = false;
                        dialog.message = Some(match result {
                            Ok(message) => {
                                self.status = Some((message.clone(), false));
                                (message, false)
                            }
                            Err(error) => (error, true),
                        });
                    }
                    if changed && success {
                        self.scan(self.active);
                    }
                }
                _ => {} // Obsolete/closed archive dialog: never apply stale worker results.
            }
        }
        while let Ok(event) = self.clipboard_receiver.try_recv() {
            match event {
                ClipboardEvent::Written { revision, success } => {
                    self.desktop_copy_running = false;
                    if let Some((paths, cut, latest)) = self.pending_desktop_copy.take() {
                        self.start_desktop_copy(paths, cut, latest);
                    } else if revision == self.clipboard_revision
                        && self.status.as_ref().is_some_and(|(message, _)| {
                            message.contains("syncing desktop clipboard")
                        })
                        && let Some(files) = &self.clipboard
                    {
                        self.status = Some((
                            format!(
                                "{} {} item(s){}",
                                if files.cut { "Cut" } else { "Copied" },
                                files.paths.len(),
                                if success {
                                    ""
                                } else {
                                    " (internal clipboard only)"
                                }
                            ),
                            false,
                        ));
                    }
                }
                ClipboardEvent::Read { id, files } => {
                    self.desktop_read_running = false;
                    if let Some(pending) = self.pending_paste.take_if(|pending| pending.id == id) {
                        if pending.started.elapsed() >= CLIPBOARD_WAIT {
                            self.status = Some((
                                "Desktop clipboard is not responding; no files were pasted".into(),
                                true,
                            ));
                        } else if pending.is_current(
                            self.clipboard_revision,
                            self.current(),
                            Instant::now(),
                        ) {
                            let clipboard = self.clipboard_for_paste(files);
                            self.finish_paste(clipboard, pending.destination, pending.mode);
                        } else {
                            self.status = Some((
                                "Paste cancelled because the active folder or clipboard changed"
                                    .into(),
                                false,
                            ));
                        }
                    }
                }
            }
        }
        if self
            .pending_paste
            .as_ref()
            .is_some_and(|pending| pending.started.elapsed() >= CLIPBOARD_WAIT)
        {
            // Do not silently act on an old internal cut buffer if the
            // desktop clipboard is stuck. Ignore any late worker response.
            self.pending_paste = None;
            self.status = Some((
                "Desktop clipboard is not responding; no files were pasted".into(),
                true,
            ));
        }
        while let Ok((generation, id, staged, result)) =
            self.recovery_comparison_receiver.try_recv()
        {
            if self.recovery_comparison_active.as_deref() == Some(id.as_str()) {
                self.recovery_comparison_active = None;
            }
            if generation == self.recovery_generation
                && self
                    .recovery_records
                    .iter()
                    .any(|entry| entry.record.id == id)
            {
                self.recovery_comparisons.insert(id, (staged, result));
            }
        }
        while let Ok((generation, result)) = self.recovery_receiver.try_recv() {
            if generation == self.recovery_generation {
                self.recovery_loading = false;
                self.recovery_resolution_active = false;
                match result {
                    Ok(records) => {
                        self.recovery_records = records;
                        self.recovery_error = None;
                    }
                    Err(error) => {
                        // Keep the last known records visible if a later scan fails.
                        self.recovery_error = Some(error.to_string());
                    }
                }
                self.update_recovery_notice_fingerprint();
                if std::mem::take(&mut self.recovery_rescan_requested) {
                    self.check_unfinished_moves();
                }
            }
        }
        while let Ok((generation, result)) = self.remote_journal_receiver.try_recv() {
            if generation != self.remote_journal_generation {
                continue;
            }
            self.remote_journal_loading = false;
            match result {
                Ok(inspection) => {
                    self.remote_journal_records = inspection.uploads;
                    self.remote_probe_records = inspection.probes;
                    self.remote_journal_warnings = inspection.warnings;
                    self.remote_journal_error = None;
                    self.remote_journal_confirm = None;
                }
                Err(error) => {
                    // Retain previously inspected evidence on later failures.
                    self.remote_journal_error = Some(error);
                }
            }
            self.update_recovery_notice_fingerprint();
            if std::mem::take(&mut self.remote_journal_rescan_requested) {
                self.check_unfinished_webdav_uploads();
            }
        }
        while let Ok(message) = self.preview_receiver.try_recv() {
            self.preview_worker_running = false;
            if message.generation == self.preview_generation
                && self.preview_path.as_ref() == Some(&message.path)
            {
                self.preview_loading = false;
                self.preview_content = Some(match message.result {
                    Ok(preview::Preview::Image {
                        rgba,
                        width,
                        height,
                    }) => {
                        let image =
                            egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba);
                        PreviewContent::Image(context.load_texture(
                            "rice-preview",
                            image,
                            egui::TextureOptions::LINEAR,
                        ))
                    }
                    Ok(preview::Preview::Text(text)) => PreviewContent::Text(text),
                    Ok(preview::Preview::Info(text)) => PreviewContent::Info(text),
                    Err(error) => PreviewContent::Info(format!("Preview unavailable: {error}")),
                });
            }
            if let Some((generation, path)) = self.preview_pending.take()
                && self.preview_path.as_ref() == Some(&path)
                && generation == self.preview_generation
            {
                self.start_preview_worker(generation, path);
            }
        }
        while let Ok(message) = self.property_receiver.try_recv() {
            self.property_worker_running = false;
            accept_property_result(&mut self.dialog, message);
            // A blocked or slow mount cannot spawn an unbounded collection of
            // property readers. Only the latest requested path is kept.
            if let Some((generation, path)) = self.property_pending.take()
                && matches!(
                    &self.dialog,
                    Some(Dialog::Properties {
                        path: active_path,
                        generation: active_generation,
                        ..
                    }) if *active_generation == generation && *active_path == path
                )
            {
                self.start_property_worker(generation, path);
            }
        }
        while let Ok(message) = self.analysis_receiver.try_recv() {
            self.analysis_worker_running = false;
            if let Some(Dialog::Properties {
                path,
                generation,
                analysis,
                ..
            }) = self.dialog.as_mut()
                && *path == message.path
                && *generation == message.generation
            {
                *analysis = Some(message.result);
            }
        }
        while let Ok(result) = self.refresh_receiver.try_recv() {
            match result {
                RefreshResult::Places(places) => self.places = places,
                RefreshResult::Volumes(volumes) => self.volumes = volumes,
                RefreshResult::VolumeUsage(usage) => self.volume_usage = usage,
                RefreshResult::VolumeSpace(space) => self.volume_space.extend(space),
                RefreshResult::Templates(templates) => self.templates = templates,
                RefreshResult::Devices(devices) => self.device_volumes = devices,
                RefreshResult::LocalDone => self.refresh_in_flight = false,
                RefreshResult::Unreachable(mounts) => self.unreachable_mounts = mounts,
                RefreshResult::NetworkDone => self.network_refresh_in_flight = false,
                RefreshResult::Folders(folders) => {
                    for (tab_id, path, modified) in folders {
                        if let Some(index) = self.tabs.iter().position(|tab| {
                            tab.id == tab_id && tab.path == path && tab.remote_uri.is_none()
                        }) && !self.tabs[index].loading
                            && self.tabs[index].dir_mtime != modified
                        {
                            self.scan(index);
                        }
                    }
                }
            }
        }
        let mut refresh_trash = false;
        while let Ok(event) = self.trash_receiver.try_recv() {
            match event {
                TrashEvent::Listed(result) => {
                    if let Some(Dialog::TrashBrowser {
                        loading,
                        entries,
                        selected,
                        ..
                    }) = self.dialog.as_mut()
                    {
                        *loading = false;
                        if let Ok(ref list) = result {
                            let valid: HashSet<&std::ffi::OsStr> =
                                list.iter().map(|entry| entry.id.as_os_str()).collect();
                            selected.retain(|id| valid.contains(id.as_os_str()));
                        }
                        *entries = result;
                    }
                }
                TrashEvent::ActionDone(result) => {
                    self.status = Some(match result {
                        Ok(message) => (message, false),
                        Err(error) => (error, true),
                    });
                    self.refresh_all();
                    if matches!(self.dialog, Some(Dialog::TrashBrowser { .. })) {
                        refresh_trash = true;
                    }
                }
            }
        }
        if refresh_trash {
            self.reload_trash_browser();
        }
        while let Ok(result) = self.volume_receiver.try_recv() {
            self.volume_busy = false;
            self.status = Some(match result {
                Ok((message, connected_uri)) => {
                    if let Some(uri) = connected_uri {
                        if self.config.remote_favorites.len() < 32
                            && !self.config.remote_favorites.contains(&uri)
                        {
                            self.config.remote_favorites.push(uri.clone());
                            self.dirty_config = true;
                        }
                        self.navigate_remote(uri);
                    }
                    (message, false)
                }
                Err(error) => (error, true),
            });
            self.last_refresh_check = Instant::now() - Duration::from_secs(30);
        }
        while let Ok(event) = self.keyring_receiver.try_recv() {
            self.keyring_busy = false;
            match event {
                KeyringEvent::Loaded { uri, result }
                    if self.volume_connect_open && self.volume_connect_uri == uri =>
                {
                    match result {
                        Ok(Some(mut credentials)) => {
                            self.volume_connect_user = std::mem::take(&mut credentials.username);
                            self.volume_connect_domain = std::mem::take(&mut credentials.domain);
                            volume::clear_password(&mut self.volume_connect_password);
                            self.volume_connect_password =
                                std::mem::take(&mut credentials.password);
                            self.volume_connect_remember = true;
                            self.keyring_loaded_uri = Some(uri);
                            self.status =
                                Some(("Saved NAS login loaded from Linux keyring".into(), false));
                        }
                        Ok(None) => {
                            self.status =
                                Some(("No login saved for this network location".into(), false))
                        }
                        Err(error) => self.status = Some((error, true)),
                    }
                }
                KeyringEvent::Forgotten { uri, result }
                    if self.volume_connect_open && self.volume_connect_uri == uri =>
                {
                    self.status = Some(match result {
                        Ok(()) => {
                            self.volume_connect_remember = false;
                            self.keyring_loaded_uri = None;
                            volume::clear_password(&mut self.volume_connect_password);
                            (
                                "Saved network login removed from Linux keyring".into(),
                                false,
                            )
                        }
                        Err(error) => (error, true),
                    });
                }
                _ => {}
            }
        }
        while let Ok(result) = self.discovery_receiver.try_recv() {
            self.discovery_busy = false;
            match result {
                Ok(hosts) => {
                    self.discovery_hosts = hosts;
                    self.discovery_error = None;
                }
                Err(error) if error == "Discovery cancelled" => {}
                Err(error) => self.discovery_error = Some(error),
            }
        }
        while let Ok(message) = self.scan_receiver.try_recv() {
            if let Some(index) = self
                .tabs
                .iter()
                .position(|tab| tab.accepts_scan_result(message.tab, message.generation))
            {
                let tab = &mut self.tabs[index];
                tab.loading = false;
                tab.dir_mtime = message.dir_mtime;
                tab.free_space = message.free_space;
                match message.result {
                    Ok(scan) => {
                        if tab.path != message.path {
                            tab.path = message.path;
                            tab.address = tab.path.display().to_string();
                        }
                        tab.scan_warning = (scan.unreadable > 0).then(|| {
                            format!(
                                "{} entry/entries could not be inspected; other items remain visible. First error: {}",
                                scan.unreadable,
                                scan.first_error.as_deref().unwrap_or("unknown")
                            )
                        });
                        if let Some(notice) = scan.notice {
                            tab.scan_warning = Some(match tab.scan_warning.take() {
                                Some(warning) => format!("{warning} · {notice}"),
                                None => notice,
                            });
                        }
                        tab.folded_names = Arc::new(message.folded_names);
                        tab.entries = Arc::new(scan.entries);
                        tab.error = None;
                        if !tab.selected.is_empty() {
                            let available: HashSet<&Path> = tab
                                .entries
                                .iter()
                                .map(|entry| entry.path.as_path())
                                .collect();
                            tab.selected
                                .retain(|path| available.contains(path.as_path()));
                        }
                        if let Some(path) = message.reveal {
                            tab.pending_reveal.insert(path);
                        }
                        self.rebuild_visible(index);
                        self.remember_session();
                    }
                    Err(error) => {
                        tab.cancel_view();
                        tab.entries = Arc::new(Vec::new());
                        tab.folded_names = Arc::new(file_view::FoldedNames::default());
                        tab.visible.clear();
                        tab.selected.clear();
                        tab.pending_reveal.clear();
                        tab.error = Some(filesystem::folder_error_message(&tab.path, &error));
                        tab.scan_warning = None;
                    }
                }
            }
        }
        while let Ok(message) = self.view_receiver.try_recv() {
            if let Some(index) = self
                .tabs
                .iter()
                .position(|tab| tab.accepts_view_result(&message))
            {
                self.finish_local_view(index, message.visible);
                context.request_repaint();
            }
        }
        while let Ok(message) = self.remote_scan_receiver.try_recv() {
            if let Some(tab) = self.tabs.iter_mut().find(|tab| {
                tab.accepts_scan_result(message.tab, message.generation)
                    && tab.remote_uri.as_deref() == Some(message.uri.as_str())
            }) {
                tab.loading = false;
                match message.result {
                    Ok(report) => {
                        tab.remote_entries = report.entries;
                        sort_remote_entries(
                            &mut tab.remote_entries,
                            tab.remote_sort,
                            tab.remote_sort_descending,
                        );
                        tab.invalidate_remote_visible();
                        if tab.remote_selected_uri.as_ref().is_some_and(|uri| {
                            !tab.remote_entries.iter().any(|entry| &entry.uri == uri)
                        }) {
                            tab.remote_selected_uri = None;
                        }
                        tab.scan_warning = report.notice;
                        tab.error = None;
                    }
                    Err(error) => {
                        tab.remote_entries.clear();
                        tab.invalidate_remote_visible();
                        tab.remote_selected_uri = None;
                        tab.scan_warning = None;
                        tab.error = Some(error);
                    }
                }
            }
        }
        while let Ok(message) = self.remote_preview_receiver.try_recv() {
            if let Some(tab) = self.tabs.iter_mut().find(|tab| {
                tab.accepts_remote_preview(message.tab, message.generation, &message.uri)
            }) {
                tab.remote_preview_result = Some(message.result);
            }
        }
        while let Ok(result) = self.remote_download_receiver.try_recv() {
            self.remote_download_busy = false;
            self.remote_download_active = None;
            if result.is_err() && !self.remote_download_queue.is_empty() {
                self.remote_download_queue_paused = true;
            }
            if self.remote_download_queue.is_empty() {
                self.remote_download_queue_paused = false;
            }
            self.status = Some(match result {
                Ok(path) => (format!("Downloaded to {}", path.display()), false),
                Err(error) => (error, true),
            });
            self.start_next_remote_download();
        }
        while let Ok(result) = self.remote_upload_receiver.try_recv() {
            self.remote_upload_busy = false;
            self.check_unfinished_webdav_uploads();
            self.status = Some(match result {
                Ok(report) => {
                    if self.current().remote_uri.as_deref()
                        == report.uri.rsplit_once('/').map(|p| p.0)
                    {
                        self.scan(self.active);
                    }
                    (
                        format!(
                            "Published {} ({} bytes) without replacing an existing file",
                            report.uri, report.bytes
                        ),
                        false,
                    )
                }
                Err(error) => (
                    format!(
                        "Remote upload needs review: {error}. Inspect any recorded server staging before retrying."
                    ),
                    true,
                ),
            });
        }
        while let Ok(result) = self.remote_staging_receiver.try_recv() {
            self.remote_staging_busy = false;
            self.remote_staging_result = Some(result);
        }
        while let Ok(event) = self.op_receiver.try_recv() {
            match event {
                OperationEvent::Progress(progress) => self.progress = Some(progress),
                OperationEvent::Finished(message) => {
                    let OperationResult {
                        id,
                        report,
                        moved_paths,
                        retry_unstarted,
                    } = message;
                    let undo_succeeded = report.result.is_ok();
                    let rename_undo = report.rename_undo;
                    let batch_rename_undo = report.batch_rename_undo;
                    let creation_undo = report.creation_undo;
                    let transfer_undo = report.transfer_undo;
                    if let Some(origin_id) = self.pending_undo_origin.take()
                        && undo_succeeded
                        && let Some(entry) = self
                            .recent_operations
                            .iter_mut()
                            .find(|entry| entry.id == origin_id)
                    {
                        entry.rename_undo = None;
                        entry.batch_rename_undo = None;
                        entry.creation_undo = None;
                        entry.transfer_undo = None;
                    }
                    self.busy = false;
                    let label = self
                        .active_operation
                        .take()
                        .map(|(_, label)| label)
                        .unwrap_or_else(|| "File operation".into());
                    self.progress = None;
                    let elapsed = self
                        .active_started
                        .take()
                        .map(|start| start.elapsed())
                        .unwrap_or_default();
                    if let Some(moved) = moved_paths
                        && self
                            .clipboard
                            .as_ref()
                            .is_some_and(|clipboard| clipboard.cut && clipboard.paths == moved)
                        && let Some(remaining) = remaining_cut_paths(&report.items)
                    {
                        // A cut batch may have partially succeeded even when its overall
                        // result is an error. Never offer completed paths for a retry.
                        self.clipboard = if remaining.is_empty() {
                            None
                        } else {
                            Some(Clipboard {
                                paths: remaining,
                                cut: true,
                            })
                        };
                        // The external desktop clipboard may still contain the original
                        // full cut list. Ignore it while honoring the internal remainder.
                        if !self.consumed_cut_paths.as_ref().is_some_and(|consumed| {
                            moved.iter().all(|path| consumed.contains(path))
                        }) {
                            self.consumed_cut_paths = Some(moved);
                        }
                    }
                    let (summary, outcome) = match report.result {
                        Ok(success) => (success, OperationOutcome::Succeeded),
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                            self.queue_paused = !self.operation_queue.is_empty();
                            let detail = if self.queue_paused {
                                format!(
                                    "Cancelled: {error}. Completed items remain; waiting copies are paused."
                                )
                            } else {
                                format!(
                                    "Cancelled: {error}. Previously completed items remain in place."
                                )
                            };
                            (detail, OperationOutcome::Cancelled)
                        }
                        Err(error) => {
                            self.queue_paused = !self.operation_queue.is_empty();
                            (
                                format!("Operation failed: {error}"),
                                OperationOutcome::Failed,
                            )
                        }
                    };
                    self.status = Some((
                        format!("#{id}: {summary}"),
                        outcome == OperationOutcome::Failed,
                    ));
                    let completed = CompletedOperation {
                        id,
                        label,
                        summary,
                        outcome,
                        finished_at: SystemTime::now(),
                        elapsed,
                        counts: ItemCounts::from_items(&report.items),
                        items: report.items,
                        rename_undo,
                        batch_rename_undo,
                        creation_undo,
                        transfer_undo,
                        retry_unstarted,
                        from_history: false,
                    };
                    if let Some(writer) = &self.history_sender {
                        match writer.try_send(completed.history_record()) {
                            Ok(()) => {}
                            Err(mpsc::TrySendError::Full(_)) => {
                                self.status = Some((
                                    "Transfer completed, but the history writer is backlogged"
                                        .into(),
                                    true,
                                ));
                            }
                            Err(mpsc::TrySendError::Disconnected(_)) => {
                                self.status = Some((
                                    "Transfer completed, but history persistence stopped".into(),
                                    true,
                                ));
                            }
                        }
                    }
                    self.recent_operations.push_front(completed);
                    if self.recent_operations.len() > MAX_RECENT_OPERATIONS {
                        self.recent_operations.pop_back();
                    }
                    self.refresh_all();
                    self.check_unfinished_moves();
                    self.start_next_operation();
                }
            }
        }
        while let Ok(message) = self.paste_preview_receiver.try_recv() {
            if let Some(Dialog::PasteOptions {
                preview_generation,
                preview,
                ..
            }) = self.dialog.as_mut()
                && *preview_generation == message.generation
            {
                *preview = Some(message.result);
            }
        }
    }

    /// Recompute only after the asynchronous journal inspections complete,
    /// rather than hashing up to hundreds of entries on each rendered frame.
    /// This preference affects *only* the passive reminder, never scanning,
    /// warning details, upload admission, or the recovery records themselves.
    fn update_recovery_notice_fingerprint(&mut self) {
        let mut items: Vec<String> = self
            .recovery_records
            .iter()
            .map(|entry| format!("local:{}:{:?}", entry.record.id, entry.record.state))
            .collect();
        items.extend(
            self.remote_journal_records
                .iter()
                .map(|entry| format!("upload:{}", entry.id)),
        );
        items.extend(
            self.remote_probe_records
                .iter()
                .map(|entry| format!("probe:{}", entry.id)),
        );
        items.extend(
            self.remote_journal_warnings
                .iter()
                .map(|warning| format!("warning:{warning}")),
        );
        if let Some(error) = &self.recovery_error {
            items.push(format!("local-error:{error}"));
        }
        if let Some(error) = &self.remote_journal_error {
            items.push(format!("remote-error:{error}"));
        }
        self.recovery_notice_fingerprint = recovery_notice_digest(items);
    }

    fn recovery_banner(&mut self, ui: &mut egui::Ui) {
        let Some(fingerprint) = self.recovery_notice_fingerprint.clone() else {
            return;
        };
        if !recovery_notice_visible(
            Some(&fingerprint),
            self.config.hidden_recovery_notice_fingerprint.as_deref(),
        ) {
            return;
        }
        egui::Panel::top("unfinished_move_notice")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(87, 58, 31))
                    .inner_margin(egui::Margin::symmetric(12, 7)),
            )
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        Color32::WHITE,
                        if self.recovery_error.is_some() || self.remote_journal_error.is_some() {
                            "File transfer recovery records need attention".to_owned()
                        } else if !self.remote_journal_warnings.is_empty() {
                            "Some remote recovery evidence needs attention".to_owned()
                        } else if !self.remote_journal_records.is_empty()
                            || !self.remote_probe_records.is_empty()
                        {
                            format!(
                                "{} unfinished local move(s), {} uncertain remote upload(s), {} safety probe(s) — review before remote cleanup",
                                self.recovery_records.len(),
                                self.remote_journal_records.len(),
                                self.remote_probe_records.len(),
                            )
                        } else {
                            format!(
                                "{} unfinished cross-device file move(s) — source and destination may both exist",
                                self.recovery_records.len()
                            )
                        },
                    );
                    if ui.button(i18n::tr("Review safely…")).clicked() {
                        self.recovery_open = true;
                    }
                    if ui
                        .button(i18n::tr("Hide reminder"))
                        .on_hover_text(i18n::tr("Hide this notice without deleting recovery records. It will reappear when the evidence changes. You can still open recovery from Transfers."))
                        .clicked()
                    {
                        self.config.hidden_recovery_notice_fingerprint = Some(fingerprint);
                        self.dirty_config = true;
                    }
                });
            });
    }

    fn recovery_dialog(&mut self, context: &egui::Context) {
        if !self.recovery_open {
            return;
        }
        let mut open = true;
        let mut rescan = false;
        let mut compare = None;
        let mut browse_parent = None;
        let mut prepare_copy = None;
        let mut acknowledge_webdav = None;
        let mut acknowledge_probe = None;
        let mut confirm_webdav = self.remote_journal_confirm.clone();
        #[cfg(unix)]
        let mut resolve = None;
        #[cfg(target_os = "linux")]
        let mut publish_staged = None;
        #[cfg(target_os = "linux")]
        let mut adopt_staged = None;
        #[cfg(target_os = "linux")]
        let mut discard_staged = None;
        #[cfg(unix)]
        let mut confirm_resolution = self.recovery_resolution_confirm.clone();
        egui::Window::new(i18n::tr("File transfer recovery"))
            .open(&mut open)
            .default_width(610.0)
            .default_height(340.0)
            .resizable(true)
            .show(context, |ui| {
                ui.label(i18n::tr("Recovery never deletes original files or overwrites destinations. Confirmed actions can publish a verified private stage, discard only an unpublished private stage, or retire a verified publication record. No action runs automatically."));
                ui.label(i18n::tr("Compare file contents on demand (maximum 512 MiB and 10,000 entries). A match is only a snapshot, never authorization to delete a source."));
                ui.small(i18n::tr("You can prepare a new Copy with a full preview. For v1 records without saved source identity, this uses only the current source path after a separate warning. Neither route completes the interrupted Move or clears its journal."));
                if let Some(error) = &self.recovery_error {
                    ui.colored_label(Color32::LIGHT_RED, i18n::template("Cannot read all journal records: {error}", &[("error", error.clone())]));
                }
                if self.recovery_loading {
                    ui.spinner();
                    ui.label(i18n::tr("Checking operation records…"));
                    if self.recovery_resolution_active
                        && ui.button(i18n::tr("Cancel verification")).clicked()
                    {
                        self.recovery_comparison_cancel.store(true, Ordering::Relaxed);
                    }
                }
                ui.separator();
                egui::ScrollArea::vertical().max_height(330.0).show(ui, |ui| {
                    for inspection in &self.recovery_records {
                        let record = &inspection.record;
                        ui.group(|ui| {
                            ui.strong(format!("{} — {:?}", record.id, record.state));
                            ui.label(i18n::template("Source: {path}", &[("path", record.source.display().to_string())]));
                            ui.small(i18n::template("Current source: {status}", &[("status", inspection.source.label().to_string())]));
                            ui.small(i18n::template("Source identity: {status}", &[("status", inspection.source_identity.label().to_string())]));
                            ui.label(i18n::template("Destination: {path}", &[("path", record.destination.display().to_string())]));
                            ui.small(i18n::template("Current destination: {status}", &[("status", inspection.destination.label().to_string())]));
                            ui.small(i18n::template("Destination identity: {status}", &[("status", inspection.destination_identity.label().to_string())]));
                            ui.small(i18n::template("Staging → publication: {status}", &[("status", inspection.publication_evidence.label().to_string())]));
                            if let Some(staging) = &record.staging {
                                ui.label(i18n::template("Staging: {path}", &[("path", staging.display().to_string())]));
                            }
                            if let Some(staging) = &inspection.staging {
                                ui.small(i18n::template("Current staging: {status}", &[("status", staging.label().to_string())]));
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(i18n::tr("Browse source folder")).clicked() {
                                    browse_parent = record.source.parent().map(Path::to_path_buf);
                                }
                                if ui.button(i18n::tr("Browse destination folder")).clicked() {
                                    browse_parent = record.destination.parent().map(Path::to_path_buf);
                                }
                                if let Some(staging) = &record.staging
                                    && matches!(
                                        inspection.staging.as_ref(),
                                        Some(journal::PathStatus::Directory)
                                    )
                                    && ui.button(i18n::tr("Browse staging folder")).clicked()
                                {
                                    browse_parent = Some(staging.clone());
                                }
                            });
                            if ui.add_enabled(
                                inspection.can_offer_fresh_copy()
                                    && record.destination.parent().is_some(),
                                egui::Button::new(i18n::tr("Prepare separate Copy (keep both)…")),
                            ).on_hover_text(i18n::tr("Start a new copy preview only; keep the original source and recovery record. Unavailable if the saved source identity changed or cannot be checked.")).clicked()
                                && let Some(parent) = record.destination.parent()
                            {
                                prepare_copy = Some((record.source.clone(), parent.to_path_buf()));
                            }
                            if inspection.can_offer_unproven_fresh_copy()
                                && record.destination.parent().is_some()
                                && !self.recovery_loading
                                && self.recovery_comparison_active.is_none()
                            {
                                let confirmation = format!("legacy-copy:{}", record.id);
                                if confirm_resolution.as_deref() == Some(confirmation.as_str()) {
                                    ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("This old journal did not save the original inode. The current source path may contain a DIFFERENT file. Prepare a completely NEW Keep Both copy preview from what exists now? Nothing is deleted or replayed, and this journal remains open."));
                                    ui.horizontal(|ui| {
                                        if ui.button(i18n::tr("Confirm new Copy preview")).clicked() {
                                            if let Some(parent) = record.destination.parent() {
                                                prepare_copy = Some((record.source.clone(), parent.to_path_buf()));
                                            }
                                            confirm_resolution = None;
                                        }
                                        if ui.button(i18n::tr("Cancel")).clicked() {
                                            confirm_resolution = None;
                                        }
                                    });
                                } else if ui.button(i18n::tr("New Copy from unproven legacy path…")).clicked() {
                                    confirm_resolution = Some(confirmation);
                                }
                            }
                            let guidance = match record.state {
                                JournalState::Prepared => "Copy may be incomplete or may not have started.",
                                JournalState::StagedVerified => "Staged data was verified; final publication may have occurred.",
                                JournalState::Published => "Destination was published; the original is intentionally retained.",
                                JournalState::DiscardingStage => "Private stage discard was confirmed but interrupted. It cannot be published; verify the original and explicitly continue cleanup.",
                                JournalState::StageDiscarded => "Private stage was discarded; original retained.",
                                JournalState::Completed => "Verified copy completed; original retained.",
                            };
                            ui.small(i18n::tr(guidance));
                            ui.colored_label(Color32::LIGHT_YELLOW, inspection.guidance());
                            if self.recovery_comparison_active.as_deref() == Some(record.id.as_str()) {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(i18n::tr("Comparing bytes in background…"));
                                    if ui.button(i18n::tr("Cancel comparison")).clicked() {
                                        self.recovery_comparison_cancel
                                            .store(true, Ordering::Relaxed);
                                    }
                                });
                            } else {
                                let enabled = !self.recovery_loading
                                    && self.recovery_comparison_active.is_none();
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .add_enabled(
                                            enabled,
                                            egui::Button::new(i18n::tr("Compare source and destination")),
                                        )
                                        .clicked()
                                    {
                                        compare = Some((record.clone(), false));
                                    }
                                    if record.state == JournalState::StagedVerified
                                        && matches!(
                                            inspection.staging.as_ref(),
                                            Some(journal::PathStatus::Directory)
                                        )
                                        && ui
                                            .add_enabled(
                                                enabled,
                                                egui::Button::new(i18n::tr("Compare source and staged copy")),
                                            )
                                            .clicked()
                                    {
                                        compare = Some((record.clone(), true));
                                    }
                                });
                            }
                            if let Some((staged, result)) = self.recovery_comparisons.get(&record.id) {
                                ui.small(i18n::tr(if *staged {
                                    "Read-only comparison against staged payload:"
                                } else {
                                    "Read-only comparison against destination:"
                                }));
                                let color = match result {
                                    journal::Comparison::Identical { .. } => Color32::LIGHT_GREEN,
                                    journal::Comparison::Different(_) => Color32::LIGHT_RED,
                                    journal::Comparison::Inconclusive(_) => Color32::LIGHT_YELLOW,
                                };
                                ui.colored_label(color, result.label());
                                #[cfg(target_os = "linux")]
                                if *staged
                                    && matches!(result, journal::Comparison::Identical { .. })
                                    && inspection.can_offer_legacy_stage_adoption()
                                    && !self.recovery_loading
                                    && self.recovery_comparison_active.is_none()
                                {
                                    let confirmation = format!("adopt:{}", record.id);
                                    if confirm_resolution.as_deref() == Some(confirmation.as_str()) {
                                        ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("Re-verify this legacy v2 private stage and save NEW current inode evidence? The old journal cannot prove historical stage provenance. No files are moved, published or deleted. A later publication or discard requires its own confirmation and fresh verification."));
                                        ui.horizontal(|ui| {
                                            if ui.button(i18n::tr("Confirm verify and adopt")).clicked() {
                                                adopt_staged = Some(record.id.clone());
                                                confirm_resolution = None;
                                            }
                                            if ui.button(i18n::tr("Cancel")).clicked() {
                                                confirm_resolution = None;
                                            }
                                        });
                                    } else if ui.button(i18n::tr("Verify and adopt legacy private stage…")).clicked() {
                                        confirm_resolution = Some(confirmation);
                                    }
                                }
                                #[cfg(target_os = "linux")]
                                if *staged
                                    && matches!(result, journal::Comparison::Identical { .. })
                                    && inspection.can_offer_stage_publication()
                                    && !self.recovery_loading
                                    && self.recovery_comparison_active.is_none()
                                {
                                    let confirmation = format!("publish:{}", record.id);
                                    if confirm_resolution.as_deref() == Some(confirmation.as_str()) {
                                        ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("Publish this verified staged copy to the currently vacant destination? The original remains untouched. The operation will recheck source, stage, nested metadata and target and refuse a collision; an interrupted publication may require another recovery review."));
                                        ui.horizontal(|ui| {
                                            if ui.button(i18n::tr("Confirm safe publication")).clicked() {
                                                publish_staged = Some(record.id.clone());
                                                confirm_resolution = None;
                                            }
                                            if ui.button(i18n::tr("Cancel")).clicked() {
                                                confirm_resolution = None;
                                            }
                                        });
                                    } else if ui.button(i18n::tr("Publish verified staged copy…")).clicked() {
                                        confirm_resolution = Some(confirmation);
                                    }
                                }
                                #[cfg(target_os = "linux")]
                                if *staged
                                    && matches!(result, journal::Comparison::Identical { .. })
                                    && inspection.can_offer_stage_discard()
                                    && !self.recovery_loading
                                    && self.recovery_comparison_active.is_none()
                                {
                                    let confirmation = format!("discard:{}", record.id);
                                    if confirm_resolution.as_deref() == Some(confirmation.as_str()) {
                                        ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("Discard this unpublished private staged copy? This permanently removes ONLY the staging payload after a fresh byte/identity check; the original and destination remain untouched. An interruption leaves a durable cleanup record, never an auto-retry."));
                                        ui.horizontal(|ui| {
                                            if ui.button(i18n::tr("Confirm discard private stage")).clicked() {
                                                discard_staged = Some(record.id.clone());
                                                confirm_resolution = None;
                                            }
                                            if ui.button(i18n::tr("Cancel")).clicked() {
                                                confirm_resolution = None;
                                            }
                                        });
                                    } else if ui.button(i18n::tr("Discard verified private stage…")).clicked() {
                                        confirm_resolution = Some(confirmation);
                                    }
                                }
                                #[cfg(unix)]
                                if !*staged
                                    && matches!(result, journal::Comparison::Identical { .. })
                                    && matches!(record.state, JournalState::Published | JournalState::StagedVerified)
                                    && matches!(inspection.source, journal::PathStatus::File | journal::PathStatus::Symlink | journal::PathStatus::Directory)
                                    && !self.recovery_loading
                                    && self.recovery_comparison_active.is_none()
                                {
                                    if confirm_resolution.as_deref() == Some(record.id.as_str()) {
                                        ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("Confirm retiring this journal record? Both files are kept. A fresh identity and byte comparison will run again; failures leave the record intact."));
                                        ui.horizontal(|ui| {
                                            if ui.button(i18n::tr("Confirm journal resolution")).clicked() {
                                                resolve = Some(record.id.clone());
                                                confirm_resolution = None;
                                            }
                                            if ui.button(i18n::tr("Cancel")).clicked() {
                                                confirm_resolution = None;
                                            }
                                        });
                                    } else if ui.button(i18n::tr("Resolve verified copy…")).clicked() {
                                        confirm_resolution = Some(record.id.clone());
                                    }
                                }
                            }
                            #[cfg(target_os = "linux")]
                            if inspection.can_continue_stage_discard()
                                && !self.recovery_loading
                                && self.recovery_comparison_active.is_none()
                            {
                                let confirmation = format!("continue-discard:{}", record.id);
                                if confirm_resolution.as_deref() == Some(confirmation.as_str()) {
                                    ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("Continue removal of the SAME recorded private stage only? Its payload may already be incomplete. RiceField rechecks the original, vacant destination and pinned staging inode, and refuses substitutions. The original is never removed."));
                                    ui.horizontal(|ui| {
                                        if ui.button(i18n::tr("Confirm continue private cleanup")).clicked() {
                                            discard_staged = Some(record.id.clone());
                                            confirm_resolution = None;
                                        }
                                        if ui.button(i18n::tr("Cancel")).clicked() {
                                            confirm_resolution = None;
                                        }
                                    });
                                } else if ui.button(i18n::tr("Continue interrupted stage discard…")).clicked() {
                                    confirm_resolution = Some(confirmation);
                                }
                            }
                        });
                    }
                });
                if !self.remote_journal_records.is_empty()
                    || !self.remote_probe_records.is_empty()
                    || !self.remote_journal_warnings.is_empty()
                    || self.remote_journal_error.is_some()
                {
                    ui.separator();
                    ui.heading(i18n::tr("Uncertain remote transfers and safety probes"));
                    ui.label(i18n::tr("A timeout or crash may have left private objects on the remote server. RiceField never queries, retries, moves or deletes them during recovery. Review the named paths before discarding local evidence."));
                    if let Some(error) = &self.remote_journal_error {
                        ui.colored_label(Color32::LIGHT_RED, i18n::template("Cannot inspect remote evidence: {error}", &[("error", error.clone())]));
                    }
                    if !self.remote_journal_warnings.is_empty() {
                        ui.colored_label(Color32::LIGHT_YELLOW,
                            i18n::tr("Some recovery artifacts are unreadable or incomplete. Valid records remain visible; no remote objects or local evidence were deleted. Upload admission still uses strict journal validation."));
                        for warning in &self.remote_journal_warnings {
                            ui.small(warning);
                        }
                    }
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for record in &self.remote_journal_records {
                        ui.group(|ui| {
                            ui.strong(i18n::template("Remote upload {id}", &[("id", record.id.clone())]));
                            ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("State: UNKNOWN / NOT SERVER-VERIFIED — publication and cleanup may have succeeded or failed"));
                            ui.label(i18n::tr("Intended destination:"));
                            ui.monospace(&record.destination_uri);
                            ui.label(i18n::tr("Private stage (may or may not exist):"));
                            ui.monospace(&record.stage_uri);
                            if record.stage_uri.starts_with("sftp://") || record.stage_uri.starts_with("smb://") {
                                ui.small(i18n::tr("The stage is a uniquely named server directory. Inspect its /payload entry before removing anything. SMB directory permissions depend on the NAS share ACLs."));
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(i18n::tr("Copy stage URI")).clicked() {
                                    context.copy_text(record.stage_uri.clone());
                                }
                                if ui.button(i18n::tr("Copy destination URI")).clicked() {
                                    context.copy_text(record.destination_uri.clone());
                                }
                            });
                            ui.small(i18n::tr("Inspect both server-side paths independently and retain any ambiguous data. The record does not prove whether publication succeeded."));
                            if confirm_webdav.as_deref() == Some(record.id.as_str()) {
                                ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("Have you independently verified the remote stage and destination, and handled any retained data? Confirming removes ONLY this local journal record, not server files."));
                                ui.horizontal_wrapped(|ui| {
                                    if ui.add_enabled(!self.remote_journal_loading, egui::Button::new(i18n::tr("Confirm discard local record"))).clicked() {
                                        acknowledge_webdav = Some(record.clone());
                                        confirm_webdav = None;
                                    }
                                    if ui.button(i18n::tr("Cancel")).clicked() {
                                        confirm_webdav = None;
                                    }
                                });
                            } else if ui.add_enabled(!self.remote_journal_loading, egui::Button::new(i18n::tr("I reviewed the server; discard record…"))).clicked() {
                                confirm_webdav = Some(record.id.clone());
                            }
                        });
                    }
                    for record in &self.remote_probe_records {
                        ui.group(|ui| {
                            ui.strong(i18n::template("Remote safety probe {id}", &[("id", record.id.clone())]));
                            ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("State: PROBE UNCERTAIN — inspect the prefix independently; this is not a user file"));
                            ui.label(i18n::tr("Private safety-probe prefix:"));
                            ui.monospace(&record.prefix_uri);
                            ui.small(i18n::tr(if record.prefix_uri.starts_with("sftp://") || record.prefix_uri.starts_with("smb://") {
                                "The SFTP/SMB probe prefix is a uniquely named directory. Inspect a, b and target-0 through target-3. Never assume the directory was cleaned."
                            } else {
                                "Check rounds 0–3: each prefix may have -ROUND-a, -ROUND-b and -ROUND-destination objects. They contain disposable test data, not the selected upload."
                            }));
                            if ui.button(i18n::tr("Copy probe prefix")).clicked() {
                                context.copy_text(record.prefix_uri.clone());
                            }
                            let confirm_key = format!("probe:{}", record.id);
                            if confirm_webdav.as_deref() == Some(confirm_key.as_str()) {
                                ui.colored_label(Color32::LIGHT_YELLOW, i18n::tr("Have you independently checked the named probe objects on the server and handled any leftovers? Confirming removes ONLY this local evidence record, not server files."));
                                ui.horizontal_wrapped(|ui| {
                                    if ui.add_enabled(!self.remote_journal_loading, egui::Button::new(i18n::tr("Confirm discard probe record"))).clicked() {
                                        acknowledge_probe = Some(record.clone());
                                        confirm_webdav = None;
                                    }
                                    if ui.button(i18n::tr("Cancel")).clicked() {
                                        confirm_webdav = None;
                                    }
                                });
                            } else if ui.add_enabled(!self.remote_journal_loading, egui::Button::new(i18n::tr("I reviewed the probe objects; discard record…"))).clicked() {
                                confirm_webdav = Some(confirm_key);
                            }
                        });
                    }
                    });
                }
                if self.remote_journal_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(i18n::tr("Checking private remote evidence…"));
                    });
                }
                ui.separator();
                if ui.button(i18n::tr("Rescan records")).clicked() {
                    rescan = true;
                }
            });
        self.recovery_open = open;
        self.remote_journal_confirm = confirm_webdav;
        if let Some(record) = acknowledge_webdav {
            self.acknowledge_webdav_upload(record);
        }
        if let Some(record) = acknowledge_probe {
            self.acknowledge_webdav_probe(record);
        }
        #[cfg(unix)]
        {
            self.recovery_resolution_confirm = confirm_resolution;
            if let Some(id) = resolve {
                self.resolve_recovery_record(id);
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(id) = adopt_staged {
            self.adopt_recovery_stage(id);
        }
        #[cfg(target_os = "linux")]
        if let Some(id) = publish_staged {
            self.publish_recovery_stage(id);
        }
        #[cfg(target_os = "linux")]
        if let Some(id) = discard_staged {
            self.discard_recovery_stage(id);
        }
        if !open {
            self.recovery_comparison_cancel
                .store(true, Ordering::Relaxed);
        }
        if let Some((record, staged)) = compare {
            self.compare_recovery_record(&record, staged);
        }
        if rescan {
            self.check_unfinished_moves();
            self.check_unfinished_webdav_uploads();
        }
        if let Some(folder) = browse_parent {
            self.recovery_open = false;
            self.recovery_comparison_cancel
                .store(true, Ordering::Relaxed);
            // Source/destination actions select their parent; staging opens
            // only if observed as a real directory. Scan on a worker.
            self.navigate(folder);
        }
        if let Some((source, destination)) = prepare_copy {
            self.recovery_open = false;
            self.recovery_comparison_cancel
                .store(true, Ordering::Relaxed);
            let clipboard = Clipboard {
                paths: vec![source],
                cut: false,
            };
            let conflict = ConflictPolicy::KeepBoth;
            let rules = vec![filesystem::TransferRule::Global; clipboard.paths.len()];
            let preview_generation =
                self.request_paste_preview(&clipboard, &destination, conflict, &rules);
            self.dialog = Some(Dialog::PasteOptions {
                clipboard,
                destination,
                conflict,
                rules,
                preview_generation,
                preview: None,
            });
        }
    }

    /// One shared transfer surface for every rice. Historic and native-like
    /// shells keep it hidden when idle, while their menus/controls still
    /// expose transfer history whenever requested.
    fn transfer_strip(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme.clone();
        let phantom = self.native_skin() == Some(native::Skin::Phantom);
        if (phantom
            || matches!(
                theme.shell_kind(),
                ShellKind::Luna
                    | ShellKind::Aero
                    | ShellKind::Ribbon
                    | ShellKind::Aqua
                    | ShellKind::Finder
                    | ShellKind::Chromeos
                    | ShellKind::Classic
            ))
            && !self.busy
            && self.operation_queue.is_empty()
            && self.active_operation.is_none()
            && !self.show_operations
        {
            return;
        }
        egui::Panel::top("transfer_status")
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.background())
                    .inner_margin(egui::Margin::symmetric(10, 3)),
            )
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let count = self.operation_queue.len() + usize::from(self.busy);
                    if ui.small_button(format!("Transfers ({count})")).clicked() {
                        self.show_operations = true;
                    }
                    if let Some((id, label)) = &self.active_operation {
                        ui.label(format!("#{id} {label}"));
                        if let Some(progress) = &self.progress {
                            if progress.total > 0 {
                                ui.add_sized(
                                    [110.0, 14.0],
                                    egui::ProgressBar::new(
                                        (progress.transferred as f32 / progress.total as f32)
                                            .clamp(0.0, 1.0),
                                    ),
                                );
                            } else {
                                ui.spinner();
                            }
                            if let Some(started) = self.active_started {
                                ui.small(transfer_progress_details(progress, started.elapsed()));
                            }
                        }
                    }
                    if !self.operation_queue.is_empty() {
                        ui.label(format!("{} waiting", self.operation_queue.len()));
                        if self.queue_paused {
                            ui.colored_label(Color32::from_rgb(165, 83, 30), "Queue paused");
                        }
                    }
                    // Several rice shells intentionally omit the bottom status bar.
                    // Their file-operation errors must still be visible without
                    // opening the Transfers dialog or switching themes.
                    if !theme.shell.status_bar.unwrap_or(true)
                        && let Some((message, failed)) = &self.status
                    {
                        ui.separator();
                        ui.colored_label(
                            if *failed {
                                Color32::LIGHT_RED
                            } else {
                                theme.palette.accent()
                            },
                            shorten(message, 72),
                        )
                        .on_hover_text(message);
                    }
                });
            });
    }

    fn latest_undo(&self) -> Option<(u64, Action)> {
        let entry = self.recent_operations.front()?;
        if entry.from_history || entry.outcome != OperationOutcome::Succeeded {
            return None;
        }
        entry
            .rename_undo
            .as_ref()
            .map(|candidate| candidate.action())
            .or_else(|| {
                entry
                    .batch_rename_undo
                    .as_ref()
                    .map(|candidate| candidate.action())
            })
            .or_else(|| {
                entry
                    .creation_undo
                    .as_ref()
                    .map(|candidate| candidate.action())
            })
            .or_else(|| {
                entry
                    .transfer_undo
                    .as_ref()
                    .map(|candidate| candidate.action())
            })
            .map(|action| (entry.id, action))
    }

    fn start_undo(&mut self, origin_id: u64, action: Action) {
        if self.busy || self.queue_paused || !self.operation_queue.is_empty() {
            self.status = Some(("Finish or clear pending transfers before Undo".into(), true));
            return;
        }
        self.run_action(action);
        if self.busy {
            self.pending_undo_origin = Some(origin_id);
        }
    }

    fn undo_latest(&mut self) {
        if let Some((origin_id, action)) = self.latest_undo() {
            self.start_undo(origin_id, action);
        } else {
            self.status = Some((
                "The latest operation has no safe Undo (partial batches, changed files, permanent deletes and earlier sessions cannot be replayed)".into(),
                true,
            ));
        }
    }

    fn transfer_dialog(&mut self, context: &egui::Context) {
        if !self.show_operations {
            return;
        }
        let mut open = true;
        let mut remove = None;
        let mut undo_request = None;
        let mut review_unstarted = None;
        let mut inspect_location = None;
        egui::Window::new(i18n::tr("Transfers"))
            .open(&mut open)
            .default_width(440.0)
            .resizable(true)
            .show(context, |ui| {
                if let Some((id, label)) = &self.active_operation {
                    ui.strong(i18n::template("Running #{id}: {label}", &[("id", id.to_string()), ("label", label.clone())]));
                    if let Some(progress) = &self.progress {
                        ui.label(format!("{}: {}", progress.phase, progress.current.display()));
                        if let Some(started) = self.active_started {
                            ui.small(transfer_progress_details(progress, started.elapsed()));
                        }
                    }
                    if ui.button(i18n::tr("Cancel running transfer")).clicked() {
                        self.cancel.store(true, Ordering::Relaxed);
                    }
                    ui.small(i18n::tr("Cancellation stops future work; already completed items are not undone."));
                } else {
                    ui.label(i18n::tr("No transfer is running."));
                }
                if self.recovery_notice_fingerprint.is_some() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(i18n::tr("Review recovery records…")).clicked() {
                            self.recovery_open = true;
                        }
                        ui.small(i18n::tr("Recovery records remain available even when their reminder is hidden."));
                    });
                }
                ui.separator();
                ui.strong(i18n::template("Waiting ({count})", &[("count", self.operation_queue.len().to_string())]));
                ui.small(i18n::tr("Only copy requests can wait. Removing a waiting job makes no filesystem changes."));
                if !self.operation_queue.is_empty() {
                    let label = if self.queue_paused {
                        i18n::tr("Resume waiting copies")
                    } else {
                        i18n::tr("Pause waiting copies")
                    };
                    if ui.button(label).clicked() {
                        self.queue_paused = !self.queue_paused;
                        self.status = Some((
                            if self.queue_paused {
                                "Waiting copies paused; any running transfer continues."
                            } else {
                                "Waiting copies resumed."
                            }
                            .into(),
                            false,
                        ));
                    }
                }
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for job in self.operation_queue.iter() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("#{} {}", job.id, job.label));
                            if ui.button(i18n::tr("Remove")).clicked() {
                                remove = Some(job.id);
                            }
                        });
                    }
                });
                ui.separator();
                ui.strong(i18n::template("Recent results ({count})", &[("count", self.recent_operations.len().to_string())]));
                ui.small(i18n::tr("Inspect any uncertain result before retrying. Earlier sessions keep read-only per-file results; history never enables Undo or replay."));
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for entry in &self.recent_operations {
                        let outcome = match entry.outcome {
                            OperationOutcome::Succeeded => i18n::tr("Completed"),
                            OperationOutcome::Cancelled => i18n::tr("Cancelled"),
                            OperationOutcome::Failed => i18n::tr("Failed"),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(if entry.from_history {
                                format!("Earlier · {outcome}")
                            } else {
                                format!("#{} · {outcome}", entry.id)
                            });
                            ui.label(&entry.label);
                            ui.small(filesystem::age(Some(entry.finished_at)));
                            ui.small(format!("Took {}", elapsed_label(entry.elapsed)));
                            if let Some(candidate) = &entry.rename_undo
                                && ui
                                    .add_enabled(
                                        !self.busy
                                            && !self.queue_paused
                                            && self.operation_queue.is_empty(),
                                        egui::Button::new(i18n::tr("Undo rename")),
                                    )
                                    .on_hover_text("Restore the previous name if this entry is unchanged and the original name is still free. Never overwrites another file; available only in this session.")
                                    .clicked()
                            {
                                undo_request = Some((entry.id, candidate.action()));
                            }
                            if let Some(candidate) = &entry.batch_rename_undo
                                && ui
                                    .add_enabled(
                                        !self.busy
                                            && !self.queue_paused
                                            && self.operation_queue.is_empty(),
                                        egui::Button::new(i18n::tr("Undo batch rename")),
                                    )
                                    .on_hover_text("Restore every original filename in this completed batch only if all renamed entries still match their post-rename snapshots. Never overwrite unrelated entries; session-only.")
                                    .clicked()
                            {
                                undo_request = Some((entry.id, candidate.action()));
                            }
                            if let Some(candidate) = &entry.creation_undo
                                && ui
                                    .add_enabled(
                                        !self.busy
                                            && !self.queue_paused
                                            && self.operation_queue.is_empty(),
                                        egui::Button::new(i18n::tr("Undo new item")),
                                    )
                                    .on_hover_text("Only an unchanged empty file or folder can be undone. Files go to Trash; folders are removed only if empty. Available in this session.")
                                    .clicked()
                            {
                                undo_request = Some((entry.id, candidate.action()));
                            }
                            if let Some(candidate) = &entry.transfer_undo
                                && ui
                                    .add_enabled(
                                        !self.busy
                                            && !self.queue_paused
                                            && self.operation_queue.is_empty(),
                                        egui::Button::new(candidate.label()),
                                    )
                                    .on_hover_text("Session-only: verify the exact object, refuse changed contents or occupied names. Copied files go to desktop Trash; cross-device moves and partial batches never receive Undo.")
                                    .clicked()
                            {
                                undo_request = Some((entry.id, candidate.action()));
                            }
                            if let Some(proposal) = &entry.retry_unstarted
                                && ui
                                    .add_enabled(
                                        !self.busy
                                            && !self.queue_paused
                                            && self.operation_queue.is_empty(),
                                        egui::Button::new(i18n::tr("Review unstarted items")),
                                    )
                                    .on_hover_text("Open a new safety preview for files never attempted. Failed, cancelled and completed files are excluded because their state may be uncertain. No transfer runs automatically.")
                                    .clicked()
                            {
                                review_unstarted = Some(proposal.clone());
                            }
                        });
                        if entry.outcome == OperationOutcome::Failed {
                            ui.colored_label(Color32::LIGHT_RED, &entry.summary);
                        } else {
                            ui.small(&entry.summary);
                        }
                        if !entry.items.is_empty() {
                            let ItemCounts {
                                completed,
                                retained,
                                skipped,
                                failed,
                                not_started,
                            } = entry.counts;
                            ui.collapsing(
                                format!(
                                    "Per-file results: {completed} done · {retained} copied (source kept) · {skipped} skipped · {failed} errors · {not_started} not started"
                                ),
                                |ui| {
                                    if entry.from_history {
                                        let total = completed
                                            .saturating_add(retained)
                                            .saturating_add(skipped)
                                            .saturating_add(failed)
                                            .saturating_add(not_started);
                                        if total > entry.items.len() {
                                            ui.small(format!(
                                                "Showing {} of {total} items; failed or unfinished entries are retained first.",
                                                entry.items.len()
                                            ));
                                        }
                                        ui.small("Historical entries are display-only, not recovery or file-operation targets.");
                                    }
                                    egui::ScrollArea::vertical()
                                        .max_height(190.0)
                                        .show_rows(ui, 25.0, entry.items.len(), |ui, range| {
                                            for item in &entry.items[range] {
                                                ui.horizontal(|ui| {
                                                    let state = match item.state {
                                                        filesystem::ItemState::NotStarted => {
                                                            i18n::tr("Not started")
                                                        }
                                                        filesystem::ItemState::Completed => i18n::tr("Done"),
                                                        filesystem::ItemState::CopiedSourceRetained => i18n::tr("Copied — source kept"),
                                                        filesystem::ItemState::Skipped => i18n::tr("Skipped"),
                                                        filesystem::ItemState::Failed => i18n::tr("Failed"),
                                                        filesystem::ItemState::Cancelled => {
                                                            i18n::tr("Cancelled")
                                                        }
                                                    };
                                                    ui.small(state);
                                                    let name = item.source.display().to_string();
                                                    let mut details = name.clone();
                                                    if let Some(target) = &item.target {
                                                        details.push_str(&format!(
                                                            "\nDestination: {}",
                                                            target.display()
                                                        ));
                                                    }
                                                    if let Some(error) = &item.detail {
                                                        details.push_str(&format!("\n{error}"));
                                                    }
                                                    let path = item.target.as_ref().unwrap_or(&item.source);
                                                    if ui.small_button(i18n::tr("Inspect"))
                                                        .on_hover_text(format!("Open the containing folder in a new tab: {}. No files are changed.", path.display()))
                                                        .clicked()
                                                    {
                                                        inspect_location = path.parent().map(Path::to_path_buf);
                                                    }
                                                    ui.monospace(shorten(&name, 34))
                                                        .on_hover_text(details);
                                                });
                                            }
                                        });
                                },
                            );
                        }
                        ui.separator();
                    }
                });
            });
        self.show_operations = open;
        if let Some(id) = remove
            && self.operation_queue.remove(id)
        {
            self.status = Some((format!("Removed waiting copy #{id}"), false));
            if self.operation_queue.is_empty() {
                self.queue_paused = false;
            }
        }
        if let Some((origin_id, action)) = undo_request {
            self.start_undo(origin_id, action);
        }
        if let Some(path) = inspect_location {
            self.new_tab(path);
        }
        if let Some(proposal) = review_unstarted {
            let preview_generation = self.request_paste_preview(
                &proposal.clipboard,
                &proposal.destination,
                proposal.conflict,
                &proposal.rules,
            );
            self.dialog = Some(Dialog::PasteOptions {
                clipboard: proposal.clipboard,
                destination: proposal.destination,
                conflict: proposal.conflict,
                rules: proposal.rules,
                preview_generation,
                preview: None,
            });
            self.show_operations = false;
        }
        self.start_next_operation();
    }

    fn run_action(&mut self, action: Action) {
        if self
            .archive_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.running)
        {
            self.status = Some((
                "Wait for the archive operation or cancel it first".into(),
                true,
            ));
            return;
        }
        if self.current().remote_uri.is_some() {
            self.status = Some((
                "Remote writes are disabled: generic GIO rename cannot guarantee atomic no-overwrite publication".into(),
                true,
            ));
            return;
        }
        if self.queue_paused
            && !matches!(
                &action,
                Action::Copy { .. } | Action::CopyAs { .. } | Action::CopyWithRules { .. }
            )
        {
            self.status = Some((
                "Waiting copies are paused. Resume or remove them first.".into(),
                true,
            ));
            return;
        }
        if self.busy
            && !matches!(
                &action,
                Action::Copy { .. } | Action::CopyAs { .. } | Action::CopyWithRules { .. }
            )
        {
            self.status = Some((
                "A transfer is running. Only Copy can be queued; retry this action when it finishes."
                    .into(),
                true,
            ));
            return;
        }
        let (action, vanished) = prune_vanished_transfer_sources(action);
        if vanished > 0 {
            self.refresh_all();
        }
        let Some(action) = action else {
            self.status = Some((
                format!("Skipped {vanished} vanished item(s); folder refreshed"),
                true,
            ));
            return;
        };
        match self.operation_queue.enqueue(action) {
            Ok(id) => {
                if self.busy {
                    self.status = Some((format!("Copy #{id} queued"), false));
                }
                self.start_next_operation();
                if vanished > 0 {
                    self.status = Some((
                        format!("Skipped {vanished} vanished item(s); continuing transfer"),
                        false,
                    ));
                }
            }
            Err(error) => {
                self.status = Some((format!("Cannot queue transfer: {error}"), true));
            }
        }
    }

    fn open_archive_browse(&mut self, path: PathBuf) {
        if self.busy
            || self
                .archive_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.running)
        {
            self.status = Some(("Finish the current operation first".into(), true));
            return;
        }
        if !archive::Format::is_archive(&path) || self.current().remote_uri.is_some() {
            self.status = Some(("Select a supported local archive".into(), true));
            return;
        }
        let destination = self.current().path.clone();
        let folder_name = format!("{}-extracted", archive_stem(&path));
        self.archive_dialog = Some(ArchiveDialog {
            mode: ArchiveMode::Browse {
                path: path.clone(),
                destination,
                entries: None,
                selected: BTreeSet::new(),
                folder_name,
                password: String::new(),
            },
            running: false,
            message: None,
            transferred: 0,
            current_file: String::new(),
        });
        self.start_archive_operation(ArchiveOperation::List {
            path,
            password: None,
        });
    }

    fn open_archive_create(&mut self) {
        if self.busy
            || self
                .archive_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.running)
        {
            self.status = Some(("Finish the current operation first".into(), true));
            return;
        }
        if self.current().remote_uri.is_some() {
            return;
        }
        let sources = self.selected_paths();
        if sources.is_empty() {
            return;
        }
        let stem = if sources.len() == 1 {
            sources[0]
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Archive".into())
        } else {
            "Archive".into()
        };
        self.archive_dialog = Some(ArchiveDialog {
            mode: ArchiveMode::Create {
                sources,
                destination: self.current().path.clone(),
                stem,
                format: archive::Format::Zip,
                encrypt: false,
                password: String::new(),
            },
            running: false,
            message: None,
            transferred: 0,
            current_file: String::new(),
        });
    }

    fn start_archive_operation(&mut self, operation: ArchiveOperation) {
        if self.busy {
            self.status = Some((
                "A file transfer is running; archive operation postponed".into(),
                true,
            ));
            return;
        }
        self.archive_cancel.store(true, Ordering::Relaxed);
        self.archive_cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.archive_cancel);
        self.archive_generation = self.archive_generation.wrapping_add(1);
        let generation = self.archive_generation;
        let sender = self.archive_sender.clone();
        if let Some(dialog) = self.archive_dialog.as_mut() {
            dialog.running = true;
            dialog.message = None;
            dialog.transferred = 0;
            dialog.current_file.clear();
        }
        thread::spawn(move || {
            let operation = match operation {
                ArchiveOperation::List { path, password } => {
                    let result =
                        archive::inspect_with_password(&path, password.as_deref(), &cancel)
                            .map_err(|error| error.to_string());
                    let _ = sender.send(ArchiveEvent::Listed { generation, result });
                    return;
                }
                other => other,
            };
            let changed = matches!(
                &operation,
                ArchiveOperation::Extract { .. } | ArchiveOperation::Create { .. }
            );
            let mut last_report = Instant::now() - Duration::from_secs(1);
            let mut total = 0u64;
            let mut report = |progress: archive::ArchiveProgress| {
                total = total.saturating_add(progress.bytes);
                if last_report.elapsed() >= Duration::from_millis(100) {
                    let _ = sender.send(ArchiveEvent::Progress {
                        generation,
                        bytes: total,
                        path: progress.path.display().to_string(),
                    });
                    last_report = Instant::now();
                }
            };
            let result = match operation {
                ArchiveOperation::Verify { path, password } => {
                    archive::verify_with_password(&path, password.as_deref(), &cancel, &mut report)
                        .map(|count| format!("Verified {count} archive entries"))
                }
                ArchiveOperation::Extract {
                    path,
                    destination,
                    folder,
                    selected,
                    password,
                } => archive::extract_with_password(
                    &path,
                    &destination,
                    &folder,
                    &selected,
                    password.as_deref(),
                    &cancel,
                    &mut report,
                )
                .map(|path| format!("Extracted to {}", path.display())),
                ArchiveOperation::Create {
                    sources,
                    destination,
                    stem,
                    format,
                    password,
                } => archive::create_with_password(
                    &sources,
                    &destination,
                    &stem,
                    format,
                    password.as_deref(),
                    &cancel,
                    &mut report,
                )
                .map(|path| format!("Created {}", path.display())),
                ArchiveOperation::List { .. } => unreachable!(),
            }
            .map_err(|error| error.to_string());
            let _ = sender.send(ArchiveEvent::Finished {
                generation,
                changed,
                result,
            });
        });
    }

    fn start_next_operation(&mut self) {
        if self.busy || self.queue_paused {
            return;
        }
        let Some(job) = self.operation_queue.dequeue() else {
            return;
        };
        self.busy = true;
        self.active_operation = Some((job.id, job.label));
        self.active_started = Some(Instant::now());
        self.progress = None;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel);
        let moved_paths = match &job.action {
            Action::Move { sources, .. } | Action::MoveWithRules { sources, .. } => {
                Some(sources.clone())
            }
            _ => None,
        };
        let sender = self.op_sender.clone();
        thread::spawn(move || {
            let report = filesystem::perform_with_report(&job.action, &cancel, &mut |progress| {
                let _ = sender.send(OperationEvent::Progress(progress));
            });
            let retry_unstarted = retry_unstarted_items(&job.action, &report.items);
            let _ = sender.send(OperationEvent::Finished(OperationResult {
                id: job.id,
                report,
                moved_paths,
                retry_unstarted,
            }));
        });
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        self.current().selected.iter().cloned().collect()
    }

    fn copy_selection(&mut self, cut: bool) {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        self.clipboard_revision = self.clipboard_revision.wrapping_add(1);
        self.pending_paste = None;
        self.clipboard = Some(Clipboard {
            paths: paths.clone(),
            cut,
        });
        self.consumed_cut_paths = None;
        self.status = Some((
            format!(
                "{} {} item(s) (internal clipboard; syncing desktop clipboard)",
                if cut { "Cut" } else { "Copied" },
                paths.len(),
            ),
            false,
        ));
        if self.desktop_copy_running {
            // Keep only the latest copy request. A stuck desktop clipboard
            // provider must not spawn an unbounded set of write workers.
            self.pending_desktop_copy = Some((paths, cut, self.clipboard_revision));
        } else {
            self.start_desktop_copy(paths, cut, self.clipboard_revision);
        }
    }

    fn start_desktop_copy(&mut self, paths: Vec<PathBuf>, cut: bool, revision: u64) {
        self.desktop_copy_running = true;
        let sender = self.clipboard_sender.clone();
        thread::spawn(move || {
            let success = clipboard::copy_files(&paths, cut).is_ok();
            let _ = sender.send(ClipboardEvent::Written { revision, success });
        });
    }

    fn copy_selected_paths(&mut self, context: &egui::Context) {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        let text = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        context.copy_text(text);
        self.status = Some((format!("Copied {} path(s) as text", paths.len()), false));
    }

    fn clipboard_for_paste(&self, desktop: Option<clipboard::Files>) -> Option<Clipboard> {
        choose_paste_clipboard(
            desktop,
            self.clipboard.clone(),
            self.consumed_cut_paths.as_deref(),
        )
    }

    fn paste_action(
        clipboard: Clipboard,
        destination: PathBuf,
        conflict: ConflictPolicy,
    ) -> Action {
        if clipboard.cut {
            Action::Move {
                sources: clipboard.paths,
                destination,
                conflict,
            }
        } else {
            Action::Copy {
                sources: clipboard.paths,
                destination,
                conflict,
            }
        }
    }

    fn paste_action_with_rules(
        clipboard: Clipboard,
        destination: PathBuf,
        conflict: ConflictPolicy,
        rules: &[filesystem::TransferRule],
    ) -> Action {
        if !clipboard.cut
            && clipboard.paths.len() == 1
            && let [filesystem::TransferRule::ExactName(name)] = rules
        {
            return Action::CopyAs {
                source: clipboard.paths[0].clone(),
                destination,
                name: name.clone(),
            };
        }
        if rules
            .iter()
            .any(|rule| *rule != filesystem::TransferRule::Global)
        {
            if clipboard.cut {
                return Action::MoveWithRules {
                    sources: clipboard.paths,
                    destination,
                    conflict,
                    rules: rules.to_vec(),
                };
            }
            return Action::CopyWithRules {
                sources: clipboard.paths,
                destination,
                conflict,
                rules: rules.to_vec(),
            };
        }
        Self::paste_action(clipboard, destination, conflict)
    }

    fn paste(&mut self) {
        self.request_desktop_paste(PasteMode::Immediate);
    }

    fn paste_with_options(&mut self) {
        self.request_desktop_paste(PasteMode::Options);
    }

    fn request_desktop_paste(&mut self, mode: PasteMode) {
        if native::is_computer(&self.current().path) {
            return;
        }
        if self.pending_paste.is_some() {
            return;
        }
        let destination = self.current().path.clone();
        // A copy initiated here is authoritative until desktop sync returns.
        // If a desktop read has hung, do not start another unbounded worker.
        if self.desktop_copy_running {
            self.finish_paste(self.clipboard.clone(), destination, mode);
            return;
        }
        if self.desktop_read_running {
            if self.clipboard_revision != self.desktop_read_revision {
                // A newer in-app copy supersedes the hung external read.
                self.finish_paste(self.clipboard.clone(), destination, mode);
            } else {
                self.status = Some((
                    "Still waiting for the desktop clipboard; no files were pasted".into(),
                    true,
                ));
            }
            return;
        }
        self.next_paste_id = self.next_paste_id.wrapping_add(1);
        let id = self.next_paste_id;
        self.pending_paste = Some(PendingPaste {
            id,
            revision: self.clipboard_revision,
            tab_id: self.current().id,
            tab_generation: self.current().generation,
            destination,
            mode,
            started: Instant::now(),
        });
        self.desktop_read_running = true;
        self.desktop_read_revision = self.clipboard_revision;
        self.status = Some(("Reading desktop clipboard…".into(), false));
        let sender = self.clipboard_sender.clone();
        thread::spawn(move || {
            let files = clipboard::paste_files();
            let _ = sender.send(ClipboardEvent::Read { id, files });
        });
    }

    fn finish_paste(
        &mut self,
        clipboard: Option<Clipboard>,
        destination: PathBuf,
        mode: PasteMode,
    ) {
        let Some(clipboard) = clipboard else {
            self.status = Some((
                "No files on the clipboard (or desktop clipboard unavailable)".into(),
                true,
            ));
            return;
        };
        self.clipboard = Some(clipboard.clone());
        match mode {
            PasteMode::Immediate => self.run_action(Self::paste_action(
                clipboard,
                destination,
                ConflictPolicy::KeepBoth,
            )),
            PasteMode::Options => {
                let conflict = ConflictPolicy::KeepBoth;
                let rules = vec![filesystem::TransferRule::Global; clipboard.paths.len()];
                let preview_generation =
                    self.request_paste_preview(&clipboard, &destination, conflict, &rules);
                self.dialog = Some(Dialog::PasteOptions {
                    clipboard,
                    destination,
                    conflict,
                    rules,
                    preview_generation,
                    preview: None,
                });
            }
        }
    }

    fn request_paste_preview(
        &mut self,
        clipboard: &Clipboard,
        destination: &Path,
        conflict: ConflictPolicy,
        rules: &[filesystem::TransferRule],
    ) -> u64 {
        self.paste_preview_cancel.store(true, Ordering::Relaxed);
        self.paste_preview_cancel = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&self.paste_preview_cancel);
        self.paste_preview_generation = self.paste_preview_generation.saturating_add(1);
        let generation = self.paste_preview_generation;
        let sources = clipboard.paths.clone();
        let destination = destination.to_path_buf();
        let moving = clipboard.cut;
        let rules = rules.to_vec();
        let sender = self.paste_preview_sender.clone();
        thread::spawn(move || {
            // Typing an exact name must not launch a full directory scan for
            // every keystroke. Superseded workers exit before preflight; the
            // cancellation token also stops a preflight already in progress.
            thread::sleep(Duration::from_millis(160));
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let result = if rules
                .iter()
                .any(|rule| *rule != filesystem::TransferRule::Global)
            {
                filesystem::preview_transfer_with_rules_cancellable(
                    &sources,
                    &destination,
                    conflict,
                    moving,
                    &rules,
                    &cancelled,
                )
            } else {
                filesystem::preview_transfer_cancellable(
                    &sources,
                    &destination,
                    conflict,
                    moving,
                    &cancelled,
                )
            }
            .map_err(|error| error.to_string());
            if !cancelled.load(Ordering::Relaxed) {
                let _ = sender.send(PastePreviewResult { generation, result });
            }
        });
        generation
    }

    fn activate(&mut self, entry: &Entry) {
        if entry.is_dir {
            self.navigate(entry.path.clone());
        } else {
            #[cfg(target_os = "linux")]
            let output: std::io::Result<()> = {
                launch::open_default(
                    entry.path.clone(),
                    entry.name().to_string(),
                    self.launch_sender.clone(),
                );
                Ok(())
            };
            #[cfg(target_os = "macos")]
            let output = Command::new("open").arg(&entry.path).spawn().map(|_| ());
            #[cfg(target_os = "windows")]
            let output = Command::new("explorer")
                .arg(&entry.path)
                .spawn()
                .map(|_| ());
            if let Err(error) = output {
                self.status = Some((format!("Cannot open {}: {error}", entry.name()), true));
            }
        }
    }

    fn select_entry(&mut self, entry: &Entry, visible_index: usize, modifiers: Modifiers) {
        let tab = self.current_mut();
        if modifiers.shift {
            if let Some(anchor) = tab.last_selected {
                if !modifiers.command {
                    tab.selected.clear();
                }
                for visible in anchor.min(visible_index)..=anchor.max(visible_index) {
                    if let Some(entry) = tab
                        .visible
                        .get(visible)
                        .and_then(|index| tab.entries.get(*index))
                    {
                        tab.selected.insert(entry.path.clone());
                    }
                }
            } else {
                tab.selected.insert(entry.path.clone());
            }
        } else if modifiers.command {
            if !tab.selected.remove(&entry.path) {
                tab.selected.insert(entry.path.clone());
            }
            tab.last_selected = Some(visible_index);
        } else {
            tab.selected.clear();
            tab.selected.insert(entry.path.clone());
            tab.last_selected = Some(visible_index);
        }
    }

    fn toggle_bookmark(&mut self) {
        let current = self.current().path.clone();
        if let Some(index) = self
            .config
            .bookmarks
            .iter()
            .position(|path| path == &current)
        {
            self.config.bookmarks.remove(index);
            self.status = Some(("Bookmark removed".into(), false));
        } else {
            self.config.bookmarks.push(current);
            self.status = Some(("Folder bookmarked".into(), false));
        }
        self.dirty_config = true;
    }

    /// Bundled Windows 10 / macOS looks follow the desktop's light/dark preference live.
    /// Looks loaded from a file (including RiceBowl's own profile, which it rewrites on a
    /// switch) are left to their file.
    fn follow_system_scheme(&mut self, context: &egui::Context) {
        let watcher = self
            .scheme_watcher
            .get_or_insert_with(|| crate::system_scheme::Watcher::start(context.clone()));
        let scheme_changed = watcher.take_change().is_some();
        self.follow_active_recipe(context, scheme_changed);
        if !scheme_changed {
            return;
        }
        if self.theme_file.is_some() {
            // A RiceBowl profile without explicit colours follows the desktop;
            // re-read it so the bundled look picks its light or dark palette.
            self.reload_theme_file(context, true);
            return;
        }
        if !self.theme.native {
            return;
        }
        let id = self.theme.id.clone();
        if let Some(theme) = Theme::builtin(&id) {
            self.theme = theme;
            self.theme.apply(context);
        }
    }

    /// True while the look is RiceBowl's session profile (or the bundled look
    /// of the running rice) rather than something the user fixed.
    fn follows_session_profile(&self) -> bool {
        self.config.follow_rice
            && (self.theme_file.is_none() || self.theme_file == native::menus::session_profile())
    }

    /// Re-read the live rice selection. Called on start-up-adjacent events only
    /// (window focus gained, desktop colour scheme change), never on a timer.
    fn follow_active_recipe(&mut self, context: &egui::Context, scheme_changed: bool) {
        let focused = context.input(|input| input.viewport().focused.unwrap_or(input.focused));
        let gained = focused && !self.window_focused;
        self.window_focused = focused;
        if !(gained || scheme_changed) || !self.follows_session_profile() {
            return;
        }
        let Some(live) = active_recipe::live_theme_id() else {
            return;
        };
        if self.theme.id == live {
            return;
        }
        if self.theme_file.is_some() {
            // The profile reload applies the live look (and its accent).
            self.reload_theme_file(context, true);
        } else if let Some(theme) = Theme::builtin(live) {
            self.theme = theme;
            self.theme.apply(context);
            context.request_repaint();
        }
    }

    fn set_theme(&mut self, context: &egui::Context, id: &str) {
        if let Some(theme) = Theme::builtin(id) {
            self.theme = theme;
            self.theme_file = None;
            self.theme_file_state = None;
            self.theme_reload_pending = None;
            self.config.theme = id.to_owned();
            self.config.custom_theme_file = None;
            self.config.follow_rice = false;
            self.dirty_config = true;
            self.theme.apply(context);
        }
    }

    fn theme_file_fingerprint(path: &Path) -> Option<ThemeFingerprint> {
        let meta = fs::metadata(path).ok()?;
        // RiceBowl replaces its profile atomically. Inode/device detect
        // replacements even when new content has identical length and mtime.
        Some((meta.modified().ok()?, meta.len(), meta.dev(), meta.ino()))
    }

    fn reload_theme_file(&mut self, context: &egui::Context, force: bool) {
        let Some(path) = self.theme_file.as_ref().cloned() else {
            return;
        };
        if self.theme_reload_pending.is_some() {
            return;
        }
        self.theme_reload_generation = self.theme_reload_generation.wrapping_add(1);
        let generation = self.theme_reload_generation;
        self.theme_reload_pending = Some(generation);
        let previous = self.theme_file_state;
        let sender = self.theme_reload_sender.clone();
        let context = context.clone();
        thread::spawn(move || {
            let fingerprint = Self::theme_file_fingerprint(&path);
            let theme = if !force && previous == fingerprint {
                Ok(None)
            } else {
                Theme::from_file(&path).and_then(|theme| {
                    (fingerprint == Self::theme_file_fingerprint(&path))
                        .then_some(Some(theme))
                        .ok_or_else(|| {
                            "Theme changed while reading; retry after next refresh".into()
                        })
                })
            };
            let _ = sender.send(ThemeReloadResult {
                generation,
                path,
                fingerprint,
                theme,
            });
            context.request_repaint();
        });
    }

    fn keyboard(&mut self, context: &egui::Context) {
        for (key, modifiers) in pressed_keys(context) {
            self.keyboard_event(context, key, modifiers);
            // A preceding event may open a confirmation in the same frame.
            if self.dialog.is_some()
                || self.volume_connect_open
                || self.volume_unlock_target.is_some()
                || self.volume_confirm.is_some()
            {
                return;
            }
        }
        let typing = context.egui_wants_keyboard_input() || self.focus_address || self.focus_search;
        if !typing {
            let text_events: Vec<String> = context.input(|input| {
                if input.modifiers.command || input.modifiers.alt || input.modifiers.ctrl {
                    return Vec::new();
                }
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::Text(text)
                            if !text.is_empty()
                                && text != " "
                                && text.chars().all(|ch| !ch.is_control()) =>
                        {
                            Some(text.clone())
                        }
                        _ => None,
                    })
                    .collect()
            });
            for text in text_events {
                self.handle_type_ahead(&text);
            }
        }
    }

    fn keyboard_event(&mut self, context: &egui::Context, key: Key, modifiers: Modifiers) {
        let (ctrl, alt, shift) = (modifiers.command, modifiers.alt, modifiers.shift);
        let l = key == Key::L;
        let f = key == Key::F;
        let t = key == Key::T;
        let w = key == Key::W;
        let c = key == Key::C;
        let x = key == Key::X;
        let v = key == Key::V;
        let z = key == Key::Z;
        let h = key == Key::H;
        let r = key == Key::R;
        let n = key == Key::N;
        let f2 = key == Key::F2;
        let delete = key == Key::Delete;
        let left = key == Key::ArrowLeft;
        let right = key == Key::ArrowRight;
        let up = key == Key::ArrowUp;
        let down = key == Key::ArrowDown;
        let a = key == Key::A;
        let d = key == Key::D;
        let enter = key == Key::Enter;
        let space = key == Key::Space;
        let page_up = key == Key::PageUp;
        let page_down = key == Key::PageDown;
        let f3 = key == Key::F3;
        if ctrl && l {
            self.focus_address = true;
        }
        if ctrl && f {
            self.focus_search = true;
        }
        if ctrl && t {
            self.tab_command(if shift {
                TabCommand::ReopenClosed
            } else {
                TabCommand::New
            });
        }
        if ctrl && w {
            self.tab_command(TabCommand::Close(self.active));
        }
        if ctrl && !alt && page_up {
            self.tab_command(if shift {
                TabCommand::Move {
                    index: self.active,
                    direction: -1,
                }
            } else {
                TabCommand::Cycle(-1)
            });
        }
        if ctrl && !alt && page_down {
            self.tab_command(if shift {
                TabCommand::Move {
                    index: self.active,
                    direction: 1,
                }
            } else {
                TabCommand::Cycle(1)
            });
        }
        if f3 && !ctrl && !alt {
            self.navigation_command(NavigationCommand::Split);
        }
        // New-folder/new-window are application shortcuts, even after a tab
        // switch leaves an address/search widget holding keyboard focus.
        // Never dispatch them through an active modal dialog, however.
        if ctrl && n && !alt && self.dialog.is_none() {
            // Windows and macOS: Ctrl+N is a window, Ctrl+Shift+N a folder.
            if shift != self.native_skin().is_some() {
                self.navigation_command(NavigationCommand::NewWindow);
            } else {
                self.file_command(FileCommand::NewFolder);
            }
        }
        // Text inputs must keep their normal copy/cut/paste shortcuts.
        let typing = context.egui_wants_keyboard_input() || self.focus_address || self.focus_search;
        if !typing {
            if self.current().remote_uri.is_some() && !ctrl && !alt {
                if up || down {
                    let tab = self.current_mut();
                    tab.remote_selected_uri = next_remote_selection(
                        &tab.remote_entries,
                        &tab.query,
                        tab.remote_selected_uri.as_deref(),
                        down,
                    );
                }
                if enter && let Some(uri) = self.current().remote_selected_uri.clone() {
                    let needle = self.current().query.trim().to_lowercase();
                    if let Some(entry) = self
                        .current()
                        .remote_entries
                        .iter()
                        .find(|entry| entry.uri == uri && remote_matches_needle(entry, &needle))
                        .cloned()
                    {
                        if entry.is_directory {
                            self.navigate_remote(uri);
                        } else if entry.is_regular_file {
                            self.start_remote_preview(uri);
                        }
                    }
                }
            }
            if key == Key::Escape {
                self.preview_quick_look = false;
                self.preview_path = None;
                self.preview_content = None;
                if self.current().remote_uri.is_some() {
                    self.current_mut().remote_selected_uri = None;
                    self.current_mut().clear_remote_preview();
                }
            }
            if ctrl && a && self.current().remote_uri.is_none() {
                let paths: Vec<_> = self
                    .current()
                    .visible
                    .iter()
                    .map(|&index| self.current().entries[index].path.clone())
                    .collect();
                self.current_mut().selected = paths.into_iter().collect();
            }
            if ctrl && c {
                if shift {
                    self.copy_selected_paths(context);
                } else {
                    self.file_command(FileCommand::Copy);
                }
            }
            if ctrl && x {
                self.file_command(FileCommand::Cut);
            }
            if ctrl && v {
                self.file_command(FileCommand::Paste);
            }
            if ctrl && z && !shift && !alt {
                self.undo_latest();
            }
            if ctrl && shift && d {
                self.start_external_drag();
            } else if ctrl && d {
                let sources = self.selected_paths();
                if !sources.is_empty() {
                    self.run_action(Action::Copy {
                        sources,
                        destination: self.current().path.clone(),
                        conflict: ConflictPolicy::KeepBoth,
                    });
                }
            }
            if space {
                if self.preview_quick_look {
                    self.preview_quick_look = false;
                    self.preview_path = None;
                    self.preview_content = None;
                } else if self.current().selected.len() == 1
                    && let Some(path) = self.selected_paths().first()
                {
                    self.preview_quick_look = true;
                    self.open_preview(path.clone());
                }
            }
            if alt
                && enter
                && self.current().selected.len() == 1
                && let Some(path) = self.selected_paths().first()
            {
                self.open_properties(path.clone());
            }
            if f2 {
                self.file_command(FileCommand::Rename);
            }
            if delete {
                if shift {
                    self.file_command(FileCommand::Delete);
                } else {
                    self.file_command(FileCommand::Trash);
                }
            }
            if self.current().remote_uri.is_none() && !ctrl && !alt {
                let cols = self.last_grid_columns.max(1) as isize;
                if down {
                    self.move_keyboard_selection(cols, shift);
                } else if up {
                    self.move_keyboard_selection(-cols, shift);
                } else if right && cols > 1 {
                    self.move_keyboard_selection(1, shift);
                } else if left && cols > 1 {
                    self.move_keyboard_selection(-1, shift);
                } else if key == Key::Home {
                    self.jump_keyboard_selection(0, shift);
                } else if key == Key::End {
                    let last = self.current().visible.len().saturating_sub(1);
                    self.jump_keyboard_selection(last, shift);
                } else if page_down {
                    self.move_keyboard_selection(cols * 10, shift);
                } else if page_up {
                    self.move_keyboard_selection(-(cols * 10), shift);
                } else if key == Key::Backspace {
                    self.navigation_command(NavigationCommand::Parent);
                }
            }
            if ctrl && key == Key::I && !alt && !shift {
                self.invert_selection();
            }
            if ctrl && key == Key::S && !alt && !shift && self.current().remote_uri.is_none() {
                self.dialog = Some(Dialog::SelectPattern {
                    pattern: "*".to_owned(),
                });
            }
            if key == Key::F1 && !ctrl && !alt && !shift {
                self.dialog = Some(Dialog::Shortcuts {
                    filter: String::new(),
                });
            }
            if key == Key::F4 && !ctrl && !alt && self.current().remote_uri.is_none() {
                let path = self.current().path.clone();
                self.open_terminal_for(path);
            }
            if enter && !alt && self.current().selected.len() == 1 {
                let selected = self.selected_paths();
                if let Some(entry) = self
                    .current()
                    .entries
                    .iter()
                    .find(|entry| selected.first() == Some(&entry.path))
                    .cloned()
                {
                    self.activate(&entry);
                }
            }
        }
        if ctrl && (key == Key::Plus || key == Key::Equals) && !alt {
            self.adjust_zoom(0.1);
        }
        if ctrl && key == Key::Minus && !alt {
            self.adjust_zoom(-0.1);
        }
        if ctrl && key == Key::Num0 && !alt {
            self.reset_zoom();
        }
        if key == Key::F5 && !ctrl && !alt {
            self.navigation_command(NavigationCommand::Refresh);
        }
        if key == Key::F9 && !ctrl && !alt {
            self.config.show_sidebar = !self.config.show_sidebar;
            self.dirty_config = true;
        }
        if alt && key == Key::Home && !ctrl {
            self.navigate(config::home());
        }
        if ctrl && h {
            self.navigation_command(NavigationCommand::Hidden);
        }
        if ctrl && r {
            self.navigation_command(NavigationCommand::Refresh);
        }
        if alt && left {
            self.navigation_command(NavigationCommand::Back);
        }
        if alt && right {
            self.navigation_command(NavigationCommand::Forward);
        }
        if alt && up {
            self.navigation_command(NavigationCommand::Parent);
        }
    }

    fn rename_selected(&mut self) {
        let paths = self.selected_paths();
        if paths.len() > 1 {
            if paths.len() > filesystem::MAX_BATCH_RENAME {
                self.status = Some((
                    format!(
                        "Batch rename supports at most {} selected items",
                        filesystem::MAX_BATCH_RENAME
                    ),
                    true,
                ));
            } else {
                self.dialog = Some(Dialog::BatchRename {
                    paths,
                    prefix: String::new(),
                    suffix: String::new(),
                    find: String::new(),
                    replace: String::new(),
                    regex: false,
                    numbering: false,
                    number_start: 1,
                    number_width: 3,
                    case: filesystem::RenameCase::Unchanged,
                    preserve_extension: true,
                });
            }
            return;
        }
        if let Some(path) = paths.first() {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if (self.config.view != "grid" || self.native_skin().is_some())
                && self.current().remote_uri.is_none()
            {
                self.inline_rename = Some((path.clone(), name, true));
            } else {
                self.dialog = Some(Dialog::Name {
                    mode: NameMode::Rename(path.clone()),
                    value: name,
                });
            }
        }
    }

    fn find_duplicates_in_view(&mut self) {
        if self.current().remote_uri.is_some() {
            self.status = Some((
                "Duplicate scan is available for local folders only".into(),
                true,
            ));
            return;
        }
        let entries: Vec<_> = self
            .current()
            .visible
            .iter()
            .map(|&index| self.current().entries[index].clone())
            .collect();
        self.duplicate_cancel.store(true, Ordering::Relaxed);
        self.duplicate_cancel = Arc::new(AtomicBool::new(false));
        self.duplicate_generation = self.duplicate_generation.wrapping_add(1);
        let generation = self.duplicate_generation;
        self.dialog = Some(Dialog::Duplicates {
            generation,
            result: None,
        });
        let stop = Arc::clone(&self.duplicate_cancel);
        let sender = self.duplicate_sender.clone();
        thread::spawn(move || {
            let result = duplicates::find(&entries, &stop).map_err(|error| error.to_string());
            let _ = sender.send((generation, result));
        });
    }

    fn choose_open_with(&mut self) {
        if self.current().remote_uri.is_some() {
            return;
        }
        let selected = self.selected_paths();
        let [path] = selected.as_slice() else {
            return;
        };
        self.choose_open_with_path(path.clone());
    }

    fn choose_open_with_path(&mut self, path: PathBuf) {
        if self.current().remote_uri.is_some() || !path.is_absolute() {
            return;
        }
        self.open_with_cancel.store(true, Ordering::Relaxed);
        self.open_with_cancel = Arc::new(AtomicBool::new(false));
        self.open_with_generation = self.open_with_generation.wrapping_add(1);
        let generation = self.open_with_generation;
        self.dialog = Some(Dialog::OpenWith {
            path: path.clone(),
            generation,
            apps: None,
        });
        let cancelled = Arc::clone(&self.open_with_cancel);
        let sender = self.open_with_sender.clone();
        thread::spawn(move || {
            let result = open_with::applications_with_mime(&path, &cancelled);
            let _ = sender.send((generation, result));
        });
    }

    pub(crate) fn open_trash_browser(&mut self) {
        self.dialog = Some(Dialog::TrashBrowser {
            loading: true,
            entries: Ok(Vec::new()),
            selected: BTreeSet::new(),
            confirm_empty: false,
        });
        self.reload_trash_browser();
    }

    fn reload_trash_browser(&mut self) {
        if let Some(Dialog::TrashBrowser { loading, .. }) = self.dialog.as_mut() {
            *loading = true;
        }
        let sender = self.trash_sender.clone();
        thread::spawn(move || {
            let _ = sender.send(TrashEvent::Listed(trash_view::list_trash()));
        });
    }

    fn restore_trash_items(&mut self, ids: Vec<std::ffi::OsString>) {
        if ids.is_empty() {
            return;
        }
        let sender = self.trash_sender.clone();
        thread::spawn(move || {
            let mut restored = 0usize;
            for id in ids {
                match trash_view::restore_entry(&id) {
                    Ok(_) => restored += 1,
                    Err(error) => {
                        let _ = sender.send(TrashEvent::ActionDone(Err(if restored > 0 {
                            format!("Restored {restored} item(s), then failed: {error}")
                        } else {
                            error
                        })));
                        return;
                    }
                }
            }
            let _ = sender.send(TrashEvent::ActionDone(Ok(format!(
                "Restored {restored} item(s) from Trash"
            ))));
        });
    }

    fn purge_trash_items(&mut self, ids: Vec<std::ffi::OsString>) {
        if ids.is_empty() {
            return;
        }
        let sender = self.trash_sender.clone();
        thread::spawn(move || {
            let result = trash_view::purge_entries(&ids)
                .map(|count| format!("Permanently deleted {count} item(s) from Trash"));
            let _ = sender.send(TrashEvent::ActionDone(result));
        });
    }

    fn empty_trash(&mut self) {
        let sender = self.trash_sender.clone();
        thread::spawn(move || {
            let result = trash_view::empty_trash().map(|count| {
                if count == 0 {
                    "Trash is already empty".to_owned()
                } else {
                    format!("Emptied Trash ({count} item(s) deleted)")
                }
            });
            let _ = sender.send(TrashEvent::ActionDone(result));
        });
    }

    fn open_custom_actions(&mut self) {
        self.dialog = Some(Dialog::CustomActions {
            draft: CustomAction::default(),
            editing: None,
            error: None,
        });
    }

    fn invert_selection(&mut self) {
        if self.current().remote_uri.is_some() {
            return;
        }
        let tab = self.current_mut();
        let next: BTreeSet<PathBuf> = tab
            .visible
            .iter()
            .filter_map(|&index| tab.entries.get(index))
            .filter(|entry| !tab.selected.contains(&entry.path))
            .map(|entry| entry.path.clone())
            .collect();
        tab.selected = next;
        tab.last_selected = None;
    }

    fn select_by_pattern(&mut self, pattern: &str) {
        if self.current().remote_uri.is_some() {
            return;
        }
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            self.status = Some(("Enter a valid glob pattern (for example *.rs)".into(), true));
            return;
        }
        let glob = file_view::CompiledGlob::new(trimmed);
        let tab = self.current_mut();
        let has_folded = tab.folded_names.len() == tab.entries.len();
        let mut matched = BTreeSet::new();
        let mut last = None;
        for (vis_idx, &entry_idx) in tab.visible.iter().enumerate() {
            if let Some(entry) = tab.entries.get(entry_idx) {
                let is_match = if has_folded {
                    glob.matches_folded(&tab.folded_names[entry_idx])
                } else {
                    glob.matches(&entry.name())
                };
                if is_match {
                    matched.insert(entry.path.clone());
                    last = Some(vis_idx);
                }
            }
        }
        let count = matched.len();
        tab.selected = matched;
        tab.last_selected = last;
        if let Some(idx) = last {
            tab.scroll_to_selected = Some(idx);
        }
        self.status = Some((format!("Selected {count} matching item(s)"), false));
    }

    fn adjust_zoom(&mut self, delta: f32) {
        let next = (self.config.clamped_zoom() + delta).clamp(0.6, 2.0);
        let rounded = (next * 10.0).round() / 10.0;
        if (rounded - self.config.zoom_level).abs() > f32::EPSILON {
            self.config.zoom_level = rounded;
            self.dirty_config = true;
            self.status = Some((format!("Zoom {}%", (rounded * 100.0).round() as u32), false));
        }
    }

    fn reset_zoom(&mut self) {
        if (self.config.zoom_level - 1.0).abs() > f32::EPSILON {
            self.config.zoom_level = 1.0;
            self.dirty_config = true;
            self.status = Some(("Zoom reset to 100%".into(), false));
        }
    }

    fn jump_keyboard_selection(&mut self, target: usize, extend: bool) {
        if self.current().remote_uri.is_some() {
            return;
        }
        let len = self.current().visible.len();
        if len == 0 {
            return;
        }
        let target = target.min(len - 1);
        let anchor = self.current().last_selected.unwrap_or(0).min(len - 1);
        let tab = self.current_mut();
        if extend {
            let (start, end) = if anchor <= target {
                (anchor, target)
            } else {
                (target, anchor)
            };
            tab.selected.clear();
            for vis_idx in start..=end {
                if let Some(entry) = tab
                    .visible
                    .get(vis_idx)
                    .and_then(|&entry_idx| tab.entries.get(entry_idx))
                {
                    tab.selected.insert(entry.path.clone());
                }
            }
        } else {
            tab.selected.clear();
            if let Some(entry) = tab
                .visible
                .get(target)
                .and_then(|&entry_idx| tab.entries.get(entry_idx))
            {
                tab.selected.insert(entry.path.clone());
            }
            tab.last_selected = Some(target);
        }
        tab.scroll_to_selected = Some(target);
        if self.preview_path.is_some()
            && let Some(entry) = self
                .current()
                .visible
                .get(target)
                .and_then(|&entry_idx| self.current().entries.get(entry_idx))
                .cloned()
        {
            self.open_preview(entry.path);
        }
    }

    fn move_keyboard_selection(&mut self, delta: isize, extend: bool) {
        if self.current().remote_uri.is_some() {
            return;
        }
        let len = self.current().visible.len();
        if len == 0 {
            return;
        }
        let current = self.current().last_selected.or_else(|| {
            self.current().visible.iter().position(|&entry_idx| {
                self.current()
                    .entries
                    .get(entry_idx)
                    .is_some_and(|e| self.current().selected.contains(&e.path))
            })
        });
        let target = match current {
            Some(idx) => (idx as isize + delta).clamp(0, (len - 1) as isize) as usize,
            None => {
                if delta >= 0 {
                    0
                } else {
                    len - 1
                }
            }
        };
        if extend {
            // Preserve anchor while advancing focus to target.
            let anchor = current.unwrap_or(0);
            self.current_mut().last_selected = Some(anchor);
            self.jump_keyboard_selection(target, true);
            self.current_mut().last_selected = Some(target);
        } else {
            self.jump_keyboard_selection(target, false);
        }
    }

    fn handle_type_ahead(&mut self, text: &str) {
        if self.current().remote_uri.is_some() || text.is_empty() {
            return;
        }
        let now = Instant::now();
        if self
            .type_ahead_at
            .is_some_and(|at| now.duration_since(at) > Duration::from_millis(900))
        {
            self.type_ahead.clear();
        }
        self.type_ahead.push_str(&text.to_lowercase());
        self.type_ahead_at = Some(now);
        let needle = self.type_ahead.as_str();
        let found = {
            let tab = self.current();
            let has_folded = tab.folded_names.len() == tab.entries.len();
            tab.visible.iter().position(|&entry_idx| {
                if has_folded {
                    tab.folded_names[entry_idx].starts_with(needle)
                } else {
                    tab.entries
                        .get(entry_idx)
                        .is_some_and(|e| e.name().to_lowercase().starts_with(needle))
                }
            })
        };
        if let Some(vis_idx) = found {
            self.jump_keyboard_selection(vis_idx, false);
        }
    }

    fn ask_trash(&mut self) {
        let selected = self.selected_paths();
        if !selected.is_empty() {
            self.dialog = Some(Dialog::Trash(selected));
        }
    }

    fn ask_delete(&mut self) {
        let selected = self.selected_paths();
        if !selected.is_empty() {
            self.dialog = Some(Dialog::Delete(selected));
        }
    }

    fn open_properties(&mut self, path: PathBuf) {
        self.analysis_cancel.store(true, Ordering::Relaxed);
        self.property_generation = self.property_generation.wrapping_add(1);
        self.properties_tab = 0;
        let generation = self.property_generation;
        self.dialog = Some(Dialog::Properties {
            path: path.clone(),
            mode: String::new(),
            owner: String::new(),
            group: String::new(),
            attribute_name: "user.".into(),
            attribute_value: String::new(),
            acl_user: String::new(),
            acl_permissions: "r--".into(),
            generation,
            details: None,
            analysis: None,
            verify_hash: String::new(),
        });
        if self.property_worker_running {
            self.property_pending = Some((generation, path));
        } else {
            self.start_property_worker(generation, path);
        }
    }

    fn extract_archive_here(&mut self, path: PathBuf) {
        if !archive::Format::is_archive(&path) || self.current().remote_uri.is_some() {
            return;
        }
        let destination = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.current().path.clone());
        let raw_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "extracted".to_owned());
        let lower_name = raw_name.to_lowercase();
        let base_stem = [
            ".tar.gz", ".tar.xz", ".tar.zst", ".tar.bz2", ".tgz", ".txz", ".zip", ".7z", ".rar",
            ".tar",
        ]
        .iter()
        .find_map(|ext| {
            lower_name
                .ends_with(ext)
                .then(|| raw_name[..raw_name.len() - ext.len()].to_owned())
        })
        .filter(|stem| filesystem::valid_name(stem))
        .unwrap_or_else(|| "extracted".to_owned());
        let mut folder = base_stem.clone();
        let mut suffix = 2u32;
        while destination.join(&folder).exists() && suffix < 1000 {
            folder = format!("{base_stem} ({suffix})");
            suffix += 1;
        }
        self.status = Some((format!("Extracting into {folder}…"), false));
        self.start_archive_operation(ArchiveOperation::Extract {
            path,
            destination,
            folder,
            selected: Vec::new(),
            password: None,
        });
    }

    fn open_tags_dialog(&mut self, path: PathBuf) {
        match tags::read_tags(&path) {
            Ok(existing) => {
                self.dialog = Some(Dialog::Tags {
                    path,
                    tags: existing,
                    custom: String::new(),
                    error: None,
                });
            }
            Err(error) => {
                self.dialog = Some(Dialog::Tags {
                    path,
                    tags: Vec::new(),
                    custom: String::new(),
                    error: Some(error),
                });
            }
        }
    }

    fn compare_two_files(&mut self, left: PathBuf, right: PathBuf) {
        const MAX_COMPARE: u64 = 16 * 1024 * 1024;
        let (Ok(left_meta), Ok(right_meta)) = (fs::metadata(&left), fs::metadata(&right)) else {
            self.status = Some(("Cannot read metadata for selected files".into(), true));
            return;
        };
        if !left_meta.is_file() || !right_meta.is_file() {
            self.status = Some(("Select two regular files to compare".into(), true));
            return;
        }
        let left_size = left_meta.len();
        let right_size = right_meta.len();
        if left_size > MAX_COMPARE || right_size > MAX_COMPARE {
            let summary = format!(
                "Files exceed 16 MiB inline comparison limit.\nLeft:  {} ({})\nRight: {} ({})",
                left.display(),
                filesystem::human_size(left_size),
                right.display(),
                filesystem::human_size(right_size),
            );
            self.dialog = Some(Dialog::CompareFiles {
                left,
                right,
                summary,
                identical: false,
            });
            return;
        }
        let (Ok(a), Ok(b)) = (fs::read(&left), fs::read(&right)) else {
            self.status = Some(("Cannot read file contents for comparison".into(), true));
            return;
        };
        if a == b {
            let summary = format!(
                "Files are byte-for-byte identical ({}).",
                filesystem::human_size(left_size)
            );
            self.dialog = Some(Dialog::CompareFiles {
                left,
                right,
                summary,
                identical: true,
            });
            return;
        }
        let first_diff = a
            .iter()
            .zip(&b)
            .position(|(x, y)| x != y)
            .unwrap_or_else(|| a.len().min(b.len()));
        let mut summary = format!(
            "Files differ starting at byte {first_diff}.\nLeft:  {}\nRight: {}",
            filesystem::human_size(left_size),
            filesystem::human_size(right_size)
        );
        if let (Ok(ta), Ok(tb)) = (std::str::from_utf8(&a), std::str::from_utf8(&b)) {
            let mut shown = 0usize;
            for (idx, (la, lb)) in ta.lines().zip(tb.lines()).enumerate() {
                if la != lb {
                    summary.push_str(&format!(
                        "\n\nLine {}:\n- {}\n+ {}",
                        idx + 1,
                        shorten(la, 90),
                        shorten(lb, 90)
                    ));
                    shown += 1;
                    if shown >= 5 {
                        break;
                    }
                }
            }
        }
        self.dialog = Some(Dialog::CompareFiles {
            left,
            right,
            summary,
            identical: false,
        });
    }

    fn pane_diff_map(&self, tab_index: usize) -> HashMap<String, DiffStatus> {
        let mut map = HashMap::new();
        if !self.split_compare {
            return map;
        }
        let Some((left, right)) = self.split_indices() else {
            return map;
        };
        let other_index = if tab_index == left {
            right
        } else if tab_index == right {
            left
        } else {
            return map;
        };
        if self.tabs[tab_index].remote_uri.is_some() || self.tabs[other_index].remote_uri.is_some()
        {
            return map;
        }
        let other: HashMap<String, (bool, u64)> = self.tabs[other_index]
            .entries
            .iter()
            .map(|e| (e.name().into_owned(), (e.is_dir, e.size)))
            .collect();
        for entry in self.tabs[tab_index].entries.iter() {
            let name = entry.name().into_owned();
            match other.get(&name) {
                None => {
                    map.insert(name, DiffStatus::OnlyHere);
                }
                Some(&(other_dir, other_size))
                    if other_dir != entry.is_dir || (!entry.is_dir && other_size != entry.size) =>
                {
                    map.insert(name, DiffStatus::Different);
                }
                _ => {}
            }
        }
        map
    }

    fn save_current_folder_view(&mut self) {
        if !self.config.remember_folder_view || self.current().remote_uri.is_some() {
            return;
        }
        let key = self.current().path.display().to_string();
        if self.config.folder_views.len() >= 64
            && !self.config.folder_views.contains_key(&key)
            && let Some(first) = self.config.folder_views.keys().next().cloned()
        {
            self.config.folder_views.remove(&first);
        }
        self.config.folder_views.insert(
            key,
            crate::config::FolderViewPref {
                view: self.config.view.clone(),
                sort_by: self.config.sort_by.clone(),
                descending: self.config.descending,
            },
        );
        self.dirty_config = true;
    }

    fn apply_folder_view(&mut self, path: &Path) {
        if !self.config.remember_folder_view {
            return;
        }
        let key = path.display().to_string();
        if let Some(pref) = self.config.folder_views.get(&key).cloned() {
            self.config.view = pref.view;
            self.config.sort_by = pref.sort_by;
            self.config.descending = pref.descending;
        }
    }

    fn start_property_worker(&mut self, generation: u64, path: PathBuf) {
        self.property_worker_running = true;
        let sender = self.property_sender.clone();
        thread::spawn(move || {
            let result = read_property_snapshot(&path).map_err(|error| error.to_string());
            let _ = sender.send(PropertyResult {
                generation,
                path,
                result,
            });
        });
    }

    fn start_deep_analysis(&mut self, path: PathBuf, generation: u64) {
        if self.analysis_worker_running {
            return;
        }
        self.analysis_worker_running = true;
        let cancel = Arc::new(AtomicBool::new(false));
        self.analysis_cancel = Arc::clone(&cancel);
        let sender = self.analysis_sender.clone();
        thread::spawn(move || {
            let result = metadata::deep_analysis(&path, &cancel).map_err(|error| error.to_string());
            let _ = sender.send(PropertyAnalysis {
                generation,
                path,
                result,
            });
        });
    }

    fn open_preview(&mut self, path: PathBuf) {
        self.preview_generation = self.preview_generation.wrapping_add(1);
        let generation = self.preview_generation;
        self.preview_path = Some(path.clone());
        self.preview_content = None;
        self.preview_loading = true;
        if self.preview_worker_running {
            self.preview_pending = Some((generation, path));
        } else {
            self.start_preview_worker(generation, path);
        }
    }

    fn start_preview_worker(&mut self, generation: u64, path: PathBuf) {
        self.preview_worker_running = true;
        let sender = self.preview_sender.clone();
        thread::spawn(move || {
            let result = std::panic::catch_unwind(|| preview::load(&path))
                .unwrap_or_else(|_| Err(std::io::Error::other("Preview decoder failed")));
            let _ = sender.send(PreviewResult {
                generation,
                path,
                result,
            });
        });
    }

    fn chrome_region(&mut self, ui: &mut egui::Ui, top: bool) {
        let theme = self.theme.clone();
        let components = if top {
            theme.top_components()
        } else {
            theme.bottom_components()
        };
        if components.is_empty() {
            return;
        }
        let panel = if top {
            egui::Panel::top("chrome")
        } else {
            egui::Panel::bottom("secondary_chrome")
        };
        panel
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.chrome())
                    .inner_margin(
                        if matches!(theme.shell_kind(), ShellKind::Luna | ShellKind::Classic) {
                            egui::Margin::ZERO
                        } else if theme.shell_kind() == ShellKind::Aero {
                            egui::Margin::symmetric(8, 5)
                        } else {
                            egui::Margin::same(7)
                        },
                    ),
            )
            .show(ui, |ui| {
                for (index, component) in components.iter().enumerate() {
                    if theme.shell_kind() == ShellKind::Classic {
                        if *component == ChromeComponent::Tabs && self.tabs.len() == 1 {
                            continue;
                        }
                        egui::Frame::new()
                            .fill(Color32::from_rgb(192, 192, 192))
                            .stroke(egui::Stroke::new(0.7, Color32::from_gray(102)))
                            .inner_margin(egui::Margin::symmetric(5, 3))
                            .show(ui, |ui| match component {
                                ChromeComponent::MenuBar => self.menu_bar(ui),
                                ChromeComponent::Tabs => self.tabs_bar(ui),
                                ChromeComponent::Navigation => self.navigation_bar(ui),
                                ChromeComponent::CommandBar => self.command_bar(ui, &theme),
                            });
                        continue;
                    }
                    if theme.shell_kind() == ShellKind::Aero
                        && *component == ChromeComponent::Tabs
                        && self.tabs.len() == 1
                    {
                        continue;
                    }
                    // Windows 10's classic Explorer has a ribbon but no
                    // single-folder tab row; keep RiceField's multi-tab UI
                    // when two or more tabs are actually open.
                    if matches!(theme.shell_kind(), ShellKind::Ribbon | ShellKind::Chromeos)
                        && *component == ChromeComponent::Tabs
                        && self.tabs.len() == 1
                    {
                        continue;
                    }
                    if theme.shell_kind() == ShellKind::Luna {
                        if *component == ChromeComponent::Tabs && self.tabs.len() == 1 {
                            continue;
                        }
                        // In Luna the menu, navigation toolbar and tab strip
                        // occupy their own bands; decorations remain the WM's
                        // responsibility, not RiceField's.
                        let fill = match component {
                            ChromeComponent::MenuBar => Color32::from_rgb(246, 245, 239),
                            ChromeComponent::Navigation => Color32::from_rgb(238, 236, 226),
                            ChromeComponent::Tabs => Color32::from_rgb(207, 222, 247),
                            ChromeComponent::CommandBar => Color32::from_rgb(250, 249, 244),
                        };
                        egui::Frame::new()
                            .fill(fill)
                            .inner_margin(egui::Margin::symmetric(7, 4))
                            .show(ui, |ui| match component {
                                ChromeComponent::MenuBar => self.menu_bar(ui),
                                ChromeComponent::Tabs => self.tabs_bar(ui),
                                ChromeComponent::Navigation => self.navigation_bar(ui),
                                ChromeComponent::CommandBar => self.command_bar(ui, &theme),
                            });
                        continue;
                    }
                    if index != 0 && theme.shell_kind() != ShellKind::Aero {
                        ui.add_space(3.0);
                    }
                    match component {
                        ChromeComponent::MenuBar => self.menu_bar(ui),
                        ChromeComponent::Tabs => self.tabs_bar(ui),
                        ChromeComponent::Navigation => self.navigation_bar(ui),
                        ChromeComponent::CommandBar => self.command_bar(ui, &theme),
                    }
                }
            });
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let is_luna = self.theme.shell_kind() == ShellKind::Luna;
        let is_classic = self.theme.shell_kind() == ShellKind::Classic;
        let menu_text = if is_classic {
            Color32::BLACK
        } else if is_luna {
            Color32::from_rgb(33, 48, 77)
        } else {
            Color32::WHITE
        };
        ui.horizontal(|ui| {
            if !is_luna && !is_classic {
                ui.label(egui::RichText::new("RiceField").color(menu_text).strong());
                ui.separator();
            }
            ui.menu_button(egui::RichText::new("File").color(menu_text), |ui| {
                ui.set_min_width(175.0);
                if ui.button("New folder  Ctrl+N").clicked() {
                    self.dialog = Some(Dialog::Name {
                        mode: NameMode::Folder(self.current().path.clone()),
                        value: String::new(),
                    });
                    ui.close();
                }
                if ui.button("New empty file").clicked() {
                    self.dialog = Some(Dialog::Name {
                        mode: NameMode::File(self.current().path.clone()),
                        value: String::new(),
                    });
                    ui.close();
                }
                if ui.button("New tab  Ctrl+T").clicked() {
                    self.new_tab(self.current().path.clone());
                    ui.close();
                }
            });
            ui.menu_button(egui::RichText::new("Edit").color(menu_text), |ui| {
                ui.set_min_width(240.0);
                if ui
                    .add_enabled(
                        self.latest_undo().is_some()
                            && !self.busy
                            && !self.queue_paused
                            && self.operation_queue.is_empty(),
                        egui::Button::new("Undo last reversible action  Ctrl+Z"),
                    )
                    .clicked()
                {
                    self.undo_latest();
                    ui.close();
                }
                ui.separator();
                if ui.button("Copy  Ctrl+C").clicked() {
                    self.copy_selection(false);
                    ui.close();
                }
                if ui.button("Cut  Ctrl+X").clicked() {
                    self.copy_selection(true);
                    ui.close();
                }
                if ui.button("Paste  Ctrl+V").clicked() {
                    self.paste();
                    ui.close();
                }
                if ui.button("Rename  F2").clicked() {
                    self.rename_selected();
                    ui.close();
                }
                if ui.button("Move to Trash  Delete").clicked() {
                    self.ask_trash();
                    ui.close();
                }
            });
            ui.menu_button(egui::RichText::new("View").color(menu_text), |ui| {
                ui.set_min_width(175.0);
                if ui.button("List").clicked() {
                    self.config.view = "list".into();
                    self.dirty_config = true;
                    ui.close();
                }
                if ui.button("Icons").clicked() {
                    self.config.view = "grid".into();
                    self.dirty_config = true;
                    ui.close();
                }
                if ui.button("Show hidden files").clicked() {
                    self.toggle_hidden();
                    ui.close();
                }
                if is_luna {
                    ui.separator();
                    if ui.button("Show folder tree").clicked() {
                        shell_components::luna_toggle_panel(
                            ui.ctx(),
                            shell_components::LunaPanel::FolderTree,
                        );
                        ui.close();
                    }
                    if ui.button("Search in folder").clicked() {
                        shell_components::luna_toggle_panel(
                            ui.ctx(),
                            shell_components::LunaPanel::Search,
                        );
                        ui.close();
                    }
                }
            });
            if is_classic {
                ui.menu_button(egui::RichText::new("Go").color(menu_text), |ui| {
                    ui.set_min_width(190.0);
                    for (label, action) in [
                        ("Back  Alt+Left", ClassicAction::Back),
                        ("Forward  Alt+Right", ClassicAction::Forward),
                        ("Up One Level", ClassicAction::Up),
                        ("Refresh  Ctrl+R", ClassicAction::Refresh),
                        ("Network Neighborhood", ClassicAction::Network),
                    ] {
                        if ui
                            .add_enabled(
                                self.classic98_context().enabled(action),
                                egui::Button::new(label),
                            )
                            .clicked()
                        {
                            self.classic98_command(action);
                            ui.close();
                        }
                    }
                    if ui.button("Home").clicked() {
                        self.navigate(config::home());
                        ui.close();
                    }
                });
                ui.menu_button(egui::RichText::new("Favorites").color(menu_text), |ui| {
                    ui.set_min_width(175.0);
                    if ui
                        .add_enabled(
                            self.current().remote_uri.is_none(),
                            egui::Button::new("Add current folder"),
                        )
                        .clicked()
                    {
                        self.toggle_bookmark();
                        ui.close();
                    }
                    ui.separator();
                    for path in self.config.bookmarks.clone() {
                        if ui
                            .button(path.file_name().unwrap_or_default().to_string_lossy())
                            .clicked()
                        {
                            self.navigate(path);
                            ui.close();
                        }
                    }
                });
                ui.menu_button(egui::RichText::new("Tools").color(menu_text), |ui| {
                    ui.set_min_width(205.0);
                    if ui
                        .button(if self.classic98_advanced_open {
                            "Hide advanced tools"
                        } else {
                            "Show advanced tools"
                        })
                        .clicked()
                    {
                        self.classic98_advanced_open = !self.classic98_advanced_open;
                        ui.close();
                    }
                    if ui.button("Connect to server…").clicked() {
                        self.open_network_login(String::new());
                        ui.close();
                    }
                    if ui.button("Transfers & history…").clicked() {
                        self.show_operations = true;
                        ui.close();
                    }
                });
                ui.menu_button(egui::RichText::new("Help").color(menu_text), |ui| {
                    ui.set_min_width(280.0);
                    ui.strong("RiceField · Classic Explorer");
                    ui.label("A Windows 98-era inspired Linux file manager.");
                    ui.small("No Microsoft assets or bundled Windows applications.");
                    ui.label("Ctrl+N folder · F2 rename · F3 split · Ctrl+F search");
                    ui.separator();
                    if ui.button("Keyboard shortcuts  F1").clicked() {
                        self.dialog = Some(Dialog::Shortcuts {
                            filter: String::new(),
                        });
                        ui.close();
                    }
                });
            }
            if is_luna {
                ui.menu_button(egui::RichText::new("Favorites").color(menu_text), |ui| {
                    ui.set_min_width(175.0);
                    if ui.button("Add to Favorites").clicked() {
                        self.toggle_bookmark();
                        ui.close();
                    }
                    ui.separator();
                    for path in self.config.bookmarks.clone() {
                        let label = path.file_name().unwrap_or_default().to_string_lossy();
                        if ui.button(label).clicked() {
                            self.navigate(path);
                            ui.close();
                        }
                    }
                });
                ui.menu_button(egui::RichText::new("Tools").color(menu_text), |ui| {
                    ui.set_min_width(205.0);
                    let open = shell_components::luna_panel_open(
                        ui.ctx(),
                        shell_components::LunaPanel::Advanced,
                    );
                    if ui
                        .button(if open {
                            "Hide RiceField tools"
                        } else {
                            "Show RiceField tools"
                        })
                        .clicked()
                    {
                        shell_components::luna_toggle_panel(
                            ui.ctx(),
                            shell_components::LunaPanel::Advanced,
                        );
                        ui.close();
                    }
                    if ui.button("Discover network locations…").clicked() {
                        self.discovery_open = true;
                        if self.discovery_hosts.is_empty() {
                            self.start_discovery();
                        }
                        ui.close();
                    }
                    if ui.button("Transfers and history…").clicked() {
                        self.show_operations = true;
                        ui.close();
                    }
                });
                ui.menu_button(egui::RichText::new("Help").color(menu_text), |ui| {
                    ui.set_min_width(280.0);
                    ui.strong("RiceField · Luna");
                    ui.label("A Linux file manager with original XP-inspired visuals.");
                    ui.label("Keyboard shortcuts: Ctrl+N, Ctrl+T, F3, Ctrl+F.");
                    ui.separator();
                    if ui.button("Keyboard shortcuts  F1").clicked() {
                        self.dialog = Some(Dialog::Shortcuts {
                            filter: String::new(),
                        });
                        ui.close();
                    }
                });
            }
            if !is_classic && !is_luna {
                ui.menu_button(egui::RichText::new("Help").color(menu_text), |ui| {
                    ui.set_min_width(220.0);
                    if ui.button("Keyboard shortcuts  F1").clicked() {
                        self.dialog = Some(Dialog::Shortcuts {
                            filter: String::new(),
                        });
                        ui.close();
                    }
                });
            }
        });
        if self.theme.shell_kind() != ShellKind::Luna {
            ui.separator();
        }
    }

    fn command_bar(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        if theme.shell_kind() == ShellKind::Chromeos {
            if let Some(action) = chromeos::secondary_commands(ui, self.chromeos_context()) {
                self.chromeos_command(action);
            }
            return;
        }
        if theme.shell_kind() == ShellKind::Classic {
            if let Some(action) = classic98::secondary_commands(ui, self.classic98_context()) {
                self.classic98_command(action);
            }
            return;
        }
        if theme.shell_kind() == ShellKind::Finder {
            // Custom TOML compositions may still explicitly request this
            // optional secondary strip. The default Finder theme uses a
            // single consolidated navigation toolbar instead.
            if let Some(action) = finder::secondary_commands(ui, self.finder_context()) {
                self.finder_command(action);
            }
            return;
        }
        if theme.shell_kind() == ShellKind::Aqua {
            self.aqua_command_bar(ui, theme);
            return;
        }
        if theme.shell_kind() == ShellKind::Aero {
            self.aero_command_bar(ui);
            return;
        }
        if theme.shell_kind() == ShellKind::Ribbon {
            self.win10_command_bar(ui, theme);
            return;
        }
        let has_selection = !self.current().selected.is_empty();
        match shell_components::command_bar(ui, theme, has_selection) {
            Some(ToolbarAction::NewFolder) => self.file_command(FileCommand::NewFolder),
            Some(ToolbarAction::Copy) => self.file_command(FileCommand::Copy),
            Some(ToolbarAction::Cut) => self.file_command(FileCommand::Cut),
            Some(ToolbarAction::Paste) => self.file_command(FileCommand::Paste),
            Some(ToolbarAction::Rename) => self.file_command(FileCommand::Rename),
            Some(ToolbarAction::Trash) => self.file_command(FileCommand::Trash),
            Some(ToolbarAction::Properties) => self.file_command(FileCommand::Properties),
            Some(ToolbarAction::Bookmark) => self.toggle_bookmark(),
            Some(ToolbarAction::Refresh) => self.navigation_command(NavigationCommand::Refresh),
            None => {}
        }
    }

    fn aqua_command_bar(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let state = AquaContext {
            local: self.current().remote_uri.is_none(),
            selected: self.current().selected.len(),
            pinned: self.config.bookmarks.contains(&self.current().path),
            grid: self.config.view == "grid",
            split: self.split_pair.is_some(),
            advanced: self.aqua_advanced_open,
        };
        if let Some(action) = aqua::dock(ui, theme, state) {
            self.aqua_command(action);
        }
    }

    fn aqua_command(&mut self, action: AquaAction) {
        match action {
            AquaAction::NewFolder => self.file_command(FileCommand::NewFolder),
            AquaAction::Favorite => self.toggle_bookmark(),
            AquaAction::Copy => self.file_command(FileCommand::Copy),
            AquaAction::Cut => self.file_command(FileCommand::Cut),
            AquaAction::Paste => self.file_command(FileCommand::Paste),
            AquaAction::Rename => self.file_command(FileCommand::Rename),
            AquaAction::Trash => self.file_command(FileCommand::Trash),
            AquaAction::Preview => {
                if let Some(path) = self.selected_paths().first().cloned() {
                    if self.preview_path.as_ref() == Some(&path) {
                        self.preview_path = None;
                        self.preview_content = None;
                    } else {
                        self.open_preview(path);
                    }
                }
            }
            AquaAction::ToggleView => {
                self.config.view = if self.config.view == "grid" {
                    "list"
                } else {
                    "grid"
                }
                .into();
                self.dirty_config = true;
            }
            AquaAction::Split => self.navigation_command(NavigationCommand::Split),
            AquaAction::Tools => self.aqua_advanced_open = !self.aqua_advanced_open,
            AquaAction::Discover => {
                self.discovery_open = true;
                if self.discovery_hosts.is_empty() {
                    self.start_discovery();
                }
            }
            AquaAction::Refresh => self.navigation_command(NavigationCommand::Refresh),
            AquaAction::Transfers => self.show_operations = true,
        }
    }

    fn win10_command_bar(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let state = RibbonContext {
            local: self.current().remote_uri.is_none(),
            selected: self.current().selected.len(),
            has_items: !self.current().visible.is_empty(),
            show_sidebar: self.config.show_sidebar,
            show_hidden: self.config.show_hidden,
            split: self.split_pair.is_some(),
            preview: self.preview_path.is_some(),
            grid: self.config.view == "grid",
            advanced: self.win10_advanced_open,
            volume_busy: self.volume_busy,
        };
        let command = win10::ribbon(
            ui,
            theme,
            &mut self.win10_ribbon_page,
            &mut self.win10_ribbon_expanded,
            state,
        );
        if let Some(command) = command {
            self.win10_command(command, ui.ctx());
        }
    }

    fn win10_command(&mut self, command: RibbonAction, context: &egui::Context) {
        match command {
            RibbonAction::NewWindow => self.navigation_command(NavigationCommand::NewWindow),
            RibbonAction::NewTab => self.tab_command(TabCommand::New),
            RibbonAction::NewFolder => self.file_command(FileCommand::NewFolder),
            RibbonAction::NewFile => {
                self.dialog = Some(Dialog::Name {
                    mode: NameMode::File(self.current().path.clone()),
                    value: String::new(),
                });
            }
            RibbonAction::Cut => self.file_command(FileCommand::Cut),
            RibbonAction::Copy => self.file_command(FileCommand::Copy),
            RibbonAction::Paste => self.file_command(FileCommand::Paste),
            RibbonAction::CopyPath => self.copy_selected_paths(context),
            RibbonAction::Rename => self.file_command(FileCommand::Rename),
            RibbonAction::Trash => self.file_command(FileCommand::Trash),
            RibbonAction::Properties => self.file_command(FileCommand::Properties),
            RibbonAction::Favorite => self.toggle_bookmark(),
            RibbonAction::SelectAll => {
                let paths = self
                    .current()
                    .visible
                    .iter()
                    .map(|&index| self.current().entries[index].path.clone())
                    .collect();
                self.current_mut().selected = paths;
            }
            RibbonAction::SelectNone => self.current_mut().selected.clear(),
            RibbonAction::InvertSelection => {
                let chosen = self.current().selected.clone();
                let inverse = self
                    .current()
                    .visible
                    .iter()
                    .filter_map(|&index| self.current().entries.get(index))
                    .map(|entry| entry.path.clone())
                    .filter(|path| !chosen.contains(path))
                    .collect();
                self.current_mut().selected = inverse;
            }
            RibbonAction::Archive => self.open_archive_create(),
            RibbonAction::FindNetwork => {
                self.discovery_open = true;
                if self.discovery_hosts.is_empty() {
                    self.start_discovery();
                }
            }
            RibbonAction::ConnectNetwork => self.open_network_login(String::new()),
            RibbonAction::Transfers => self.show_operations = true,
            RibbonAction::Details | RibbonAction::LargeIcons => {
                self.config.view = if command == RibbonAction::Details {
                    "list"
                } else {
                    "grid"
                }
                .into();
                self.dirty_config = true;
            }
            RibbonAction::NavigationPane => {
                self.config.show_sidebar = !self.config.show_sidebar;
                self.dirty_config = true;
            }
            RibbonAction::PreviewPane => {
                if let Some(path) = self.selected_paths().first().cloned() {
                    if self.preview_path.as_ref() == Some(&path) {
                        self.preview_path = None;
                        self.preview_content = None;
                    } else {
                        self.open_preview(path);
                    }
                }
            }
            RibbonAction::SplitView => self.navigation_command(NavigationCommand::Split),
            RibbonAction::HiddenItems => self.navigation_command(NavigationCommand::Hidden),
            RibbonAction::MoreTools => self.win10_advanced_open = !self.win10_advanced_open,
            RibbonAction::Refresh => self.navigation_command(NavigationCommand::Refresh),
        }
    }

    fn tabs_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let mut action: Option<TabCommand> = None;
            for index in 0..self.tabs.len() {
                let tab = &self.tabs[index];
                let label = tab.remote_uri.as_ref().map_or_else(
                    || {
                        tab.path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "/".into())
                    },
                    |uri| {
                        uri.trim_end_matches('/')
                            .rsplit('/')
                            .next()
                            .unwrap_or("Network")
                            .to_owned()
                    },
                );
                let selected = self.active == index;
                let path_hint = tab
                    .remote_uri
                    .clone()
                    .unwrap_or_else(|| tab.path.display().to_string());
                let response = ui
                    .add(egui::Button::new(label).selected(selected))
                    .on_hover_text(format!("{path_hint}\nRight-click for tab actions"));
                if self.drop_targets_active && tab.remote_uri.is_none() {
                    self.drop_areas.push(DropArea {
                        tab_id: tab.id,
                        destination: tab.path.clone(),
                        rect: response.rect,
                        folder: true,
                    });
                }
                if response.middle_clicked() {
                    action = Some(TabCommand::Close(index));
                } else if response.clicked() {
                    action = Some(TabCommand::Activate(index));
                }
                response.context_menu(|ui| {
                    ui.set_min_width(220.0);
                    if ui.button("Duplicate tab").clicked() {
                        action = Some(TabCommand::Duplicate(index));
                        ui.close();
                    }
                    if ui
                        .add_enabled(index > 0, egui::Button::new("Move tab left"))
                        .clicked()
                    {
                        action = Some(TabCommand::Move {
                            index,
                            direction: -1,
                        });
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            index + 1 < self.tabs.len(),
                            egui::Button::new("Move tab right"),
                        )
                        .clicked()
                    {
                        action = Some(TabCommand::Move {
                            index,
                            direction: 1,
                        });
                        ui.close();
                    }
                    if ui.button("Close tab").clicked() {
                        action = Some(TabCommand::Close(index));
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            !self.closed_tabs.is_empty(),
                            egui::Button::new("Reopen closed tab (Ctrl+Shift+T)"),
                        )
                        .clicked()
                    {
                        action = Some(TabCommand::ReopenClosed);
                        ui.close();
                    }
                });
                if selected && ui.small_button("×").on_hover_text("Close tab").clicked() {
                    action = Some(TabCommand::Close(index));
                }
            }
            if ui
                .small_button("+")
                .on_hover_text("New tab (Ctrl+T)")
                .clicked()
            {
                action = Some(TabCommand::New);
            }
            if let Some(action) = action {
                self.tab_command(action);
            }
        });
    }

    fn navigation_bar(&mut self, ui: &mut egui::Ui) {
        if self.theme.shell_kind() == ShellKind::Chromeos {
            self.chromeos_navigation_bar(ui);
            return;
        }
        if self.theme.shell_kind() == ShellKind::Classic {
            self.classic98_navigation_bar(ui);
            return;
        }
        if self.theme.shell_kind() == ShellKind::Finder {
            self.finder_navigation_bar(ui);
            return;
        }
        if self.theme.shell_kind() == ShellKind::Aqua {
            self.aqua_navigation_bar(ui);
            return;
        }
        if self.theme.shell_kind() == ShellKind::Luna {
            self.luna_navigation_bar(ui);
            return;
        }
        if self.theme.shell_kind() == ShellKind::Aero {
            self.aero_navigation_bar(ui);
            return;
        }
        if self.theme.shell_kind() == ShellKind::Ribbon {
            self.win10_navigation_bar(ui);
            return;
        }
        if ui.available_width() < 800.0 {
            // Give address/search their own row on narrow windows. Neither
            // control may push the path field or Refresh off-screen.
            ui.vertical(|ui| {
                ui.horizontal(|ui| self.navigation_buttons(ui));
                ui.horizontal(|ui| self.navigation_address(ui, true));
                ui.horizontal(|ui| self.navigation_search(ui, true));
            });
        } else {
            ui.horizontal(|ui| {
                self.navigation_buttons(ui);
                self.navigation_address(ui, false);
                self.navigation_search(ui, false);
            });
        }
    }

    fn chromeos_navigation_bar(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme.clone();
        let title = self
            .current()
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "My files".into());
        if let Some(action) = chromeos::toolbar(ui, &theme, &title, self.chromeos_context()) {
            self.chromeos_command(action);
        }
        let narrow = ui.available_width() < 730.0;
        ui.horizontal(|ui| {
            let width = if narrow {
                ui.available_width().max(90.0)
            } else {
                (ui.available_width() - 265.0).max(130.0)
            };
            self.breadcrumb_bar(ui, width);
            if !narrow {
                self.navigation_search(ui, false);
            }
        });
        if narrow {
            ui.horizontal(|ui| self.navigation_search(ui, true));
        }
    }

    fn chromeos_context(&self) -> FilesContext {
        FilesContext {
            local: self.current().remote_uri.is_none(),
            selection: self.current().selected.len(),
            back: !self.current().back.is_empty(),
            forward: !self.current().forward.is_empty(),
            grid: self.config.view == "grid",
            split: self.split_pair.is_some(),
            sidebar: self.config.show_sidebar,
            hidden: self.config.show_hidden,
            pinned: self.config.bookmarks.contains(&self.current().path),
            tools: self.chromeos_advanced_open,
            volume_busy: self.volume_busy,
        }
    }

    fn chromeos_command(&mut self, action: FilesAction) {
        match action {
            FilesAction::Back => self.navigation_command(NavigationCommand::Back),
            FilesAction::Forward => self.navigation_command(NavigationCommand::Forward),
            FilesAction::Parent => self.navigation_command(NavigationCommand::Parent),
            FilesAction::Grid | FilesAction::List => {
                self.config.view = if action == FilesAction::Grid {
                    "grid"
                } else {
                    "list"
                }
                .into();
                self.dirty_config = true;
            }
            FilesAction::NewFolder => self.file_command(FileCommand::NewFolder),
            FilesAction::Refresh => self.navigation_command(NavigationCommand::Refresh),
            FilesAction::Copy => self.file_command(FileCommand::Copy),
            FilesAction::Cut => self.file_command(FileCommand::Cut),
            FilesAction::Paste => self.file_command(FileCommand::Paste),
            FilesAction::Rename => self.file_command(FileCommand::Rename),
            FilesAction::Trash => self.file_command(FileCommand::Trash),
            FilesAction::Info => self.file_command(FileCommand::Properties),
            FilesAction::Preview => {
                if self.preview_quick_look {
                    self.preview_quick_look = false;
                    self.preview_path = None;
                    self.preview_content = None;
                } else if let Some(path) = self.selected_paths().first().cloned() {
                    self.preview_quick_look = true;
                    self.open_preview(path);
                }
            }
            FilesAction::Pin => self.toggle_bookmark(),
            FilesAction::Split => self.navigation_command(NavigationCommand::Split),
            FilesAction::Sidebar => {
                self.config.show_sidebar = !self.config.show_sidebar;
                self.dirty_config = true;
            }
            FilesAction::Hidden => self.navigation_command(NavigationCommand::Hidden),
            FilesAction::Network => {
                self.discovery_open = true;
                if self.discovery_hosts.is_empty() {
                    self.start_discovery();
                }
            }
            FilesAction::Connect => self.open_network_login(String::new()),
            FilesAction::Transfers => self.show_operations = true,
            FilesAction::Tools => self.chromeos_advanced_open = !self.chromeos_advanced_open,
        }
    }

    fn classic98_navigation_bar(&mut self, ui: &mut egui::Ui) {
        if let Some(action) = classic98::toolbar(ui, self.classic98_context()) {
            self.classic98_command(action);
        }
        let narrow = ui.available_width() < 760.0;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Address").color(Color32::BLACK));
            let width = if narrow {
                (ui.available_width() - 65.0).max(90.0)
            } else {
                (ui.available_width() - 260.0).max(155.0)
            };
            let input = ui.add_sized(
                [width, 25.0],
                egui::TextEdit::singleline(&mut self.current_mut().address)
                    .hint_text("Enter a local folder or network location"),
            );
            if self.focus_address {
                ui.memory_mut(|memory| memory.request_focus(input.id));
                self.focus_address = false;
            }
            if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                let address = self.current().address.clone();
                self.navigate_address(address);
            }
            if ui.button("Go").clicked() {
                let address = self.current().address.clone();
                self.navigate_address(address);
            }
            if !narrow {
                self.navigation_search(ui, false);
            }
        });
        if narrow {
            ui.horizontal(|ui| self.navigation_search(ui, true));
        }
    }

    fn classic98_context(&self) -> ClassicContext {
        ClassicContext {
            local: self.current().remote_uri.is_none(),
            selection: self.current().selected.len(),
            back: !self.current().back.is_empty(),
            forward: !self.current().forward.is_empty(),
            grid: self.config.view == "grid",
            split: self.split_pair.is_some(),
            hidden: self.config.show_hidden,
            sidebar: self.config.show_sidebar,
            pinned: self.config.bookmarks.contains(&self.current().path),
            tools: self.classic98_advanced_open,
            volume_busy: self.volume_busy,
        }
    }

    fn classic98_command(&mut self, action: ClassicAction) {
        match action {
            ClassicAction::Back => self.navigation_command(NavigationCommand::Back),
            ClassicAction::Forward => self.navigation_command(NavigationCommand::Forward),
            ClassicAction::Up => self.navigation_command(NavigationCommand::Parent),
            ClassicAction::NewFolder => self.file_command(FileCommand::NewFolder),
            ClassicAction::Copy => self.file_command(FileCommand::Copy),
            ClassicAction::Cut => self.file_command(FileCommand::Cut),
            ClassicAction::Paste => self.file_command(FileCommand::Paste),
            ClassicAction::Rename => self.file_command(FileCommand::Rename),
            ClassicAction::Delete => self.file_command(FileCommand::Trash),
            ClassicAction::Info => self.file_command(FileCommand::Properties),
            ClassicAction::Grid | ClassicAction::List => {
                self.config.view = if action == ClassicAction::Grid {
                    "grid"
                } else {
                    "list"
                }
                .into();
                self.dirty_config = true;
            }
            ClassicAction::Preview => {
                if self.preview_quick_look {
                    self.preview_quick_look = false;
                    self.preview_path = None;
                    self.preview_content = None;
                } else if let Some(path) = self.selected_paths().first().cloned() {
                    self.preview_quick_look = true;
                    self.open_preview(path);
                }
            }
            ClassicAction::Favorites => self.toggle_bookmark(),
            ClassicAction::Split => self.navigation_command(NavigationCommand::Split),
            ClassicAction::Hidden => self.navigation_command(NavigationCommand::Hidden),
            ClassicAction::Sidebar => {
                self.config.show_sidebar = !self.config.show_sidebar;
                self.dirty_config = true;
            }
            ClassicAction::Refresh => self.navigation_command(NavigationCommand::Refresh),
            ClassicAction::Network => {
                self.discovery_open = true;
                if self.discovery_hosts.is_empty() {
                    self.start_discovery();
                }
            }
            ClassicAction::Connect => self.open_network_login(String::new()),
            ClassicAction::Transfers => self.show_operations = true,
            ClassicAction::Tools => self.classic98_advanced_open = !self.classic98_advanced_open,
        }
    }
    fn finder_navigation_bar(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme.clone();
        let title = self
            .current()
            .path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Computer".into());
        let state = self.finder_context();
        if let Some(action) = finder::toolbar(ui, &theme, &title, state) {
            self.finder_command(action);
        }
        let narrow = ui.available_width() < 730.0;
        ui.horizontal(|ui| {
            let width = if narrow {
                ui.available_width().max(90.0)
            } else {
                (ui.available_width() - 268.0).max(130.0)
            };
            self.breadcrumb_bar(ui, width);
            if !narrow {
                self.navigation_search(ui, false);
            }
        });
        if narrow {
            ui.horizontal(|ui| self.navigation_search(ui, true));
        }
    }

    fn finder_context(&self) -> FinderContext {
        FinderContext {
            local: self.current().remote_uri.is_none(),
            selection: self.current().selected.len(),
            back: !self.current().back.is_empty(),
            forward: !self.current().forward.is_empty(),
            grid: self.config.view == "grid",
            split: self.split_pair.is_some(),
            sidebar: self.config.show_sidebar,
            hidden: self.config.show_hidden,
            pinned: self.config.bookmarks.contains(&self.current().path),
            tools: self.finder_advanced_open,
            volume_busy: self.volume_busy,
        }
    }

    fn finder_command(&mut self, action: FinderAction) {
        match action {
            FinderAction::Back => self.navigation_command(NavigationCommand::Back),
            FinderAction::Forward => self.navigation_command(NavigationCommand::Forward),
            FinderAction::Up => self.navigation_command(NavigationCommand::Parent),
            FinderAction::Grid | FinderAction::List => {
                self.config.view = if action == FinderAction::Grid {
                    "grid"
                } else {
                    "list"
                }
                .into();
                self.dirty_config = true;
            }
            FinderAction::QuickLook => {
                if self.preview_quick_look {
                    self.preview_quick_look = false;
                    self.preview_path = None;
                    self.preview_content = None;
                } else if let Some(path) = self.selected_paths().first().cloned() {
                    self.preview_quick_look = true;
                    self.open_preview(path);
                }
            }
            FinderAction::NewFolder => self.file_command(FileCommand::NewFolder),
            FinderAction::Copy => self.file_command(FileCommand::Copy),
            FinderAction::Cut => self.file_command(FileCommand::Cut),
            FinderAction::Paste => self.file_command(FileCommand::Paste),
            FinderAction::Rename => self.file_command(FileCommand::Rename),
            FinderAction::Trash => self.file_command(FileCommand::Trash),
            FinderAction::Info => self.file_command(FileCommand::Properties),
            FinderAction::Pin => self.toggle_bookmark(),
            FinderAction::Split => self.navigation_command(NavigationCommand::Split),
            FinderAction::Sidebar => {
                self.config.show_sidebar = !self.config.show_sidebar;
                self.dirty_config = true;
            }
            FinderAction::Hidden => self.navigation_command(NavigationCommand::Hidden),
            FinderAction::Network => {
                self.discovery_open = true;
                if self.discovery_hosts.is_empty() {
                    self.start_discovery();
                }
            }
            FinderAction::Connect => self.open_network_login(String::new()),
            FinderAction::Refresh => self.navigation_command(NavigationCommand::Refresh),
            FinderAction::Tools => self.finder_advanced_open = !self.finder_advanced_open,
            FinderAction::Transfers => self.show_operations = true,
        }
    }

    fn aqua_navigation_bar(&mut self, ui: &mut egui::Ui) {
        let label = self
            .current()
            .path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "My spaces".to_owned());
        aqua::masthead(ui, &self.theme, &label, self.current().remote_uri.is_some());
        let theme = self.theme.clone();
        let narrow = ui.available_width() < 810.0;
        ui.horizontal(|ui| {
            if aqua::nav_button(
                ui,
                &theme,
                "<",
                "Back (Alt+Left)",
                !self.current().back.is_empty(),
            ) {
                self.history(true);
            }
            if aqua::nav_button(
                ui,
                &theme,
                ">",
                "Forward (Alt+Right)",
                !self.current().forward.is_empty(),
            ) {
                self.history(false);
            }
            if aqua::nav_button(ui, &theme, "Up", "Parent folder (Alt+Up)", true) {
                self.parent();
            }
            let width = if narrow {
                ui.available_width().max(90.0)
            } else {
                (ui.available_width() - 265.0).max(120.0)
            };
            self.breadcrumb_bar(ui, width);
            if !narrow {
                self.navigation_search(ui, false);
            }
        });
        if narrow {
            ui.horizontal(|ui| self.navigation_search(ui, true));
        }
    }

    fn win10_navigation_bar(&mut self, ui: &mut egui::Ui) {
        let narrow = ui.available_width() < 760.0;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.current().back.is_empty(), egui::Button::new("<"))
                .on_hover_text("Back (Alt+Left)")
                .clicked()
            {
                self.history(true);
            }
            if ui
                .add_enabled(!self.current().forward.is_empty(), egui::Button::new(">"))
                .on_hover_text("Forward (Alt+Right)")
                .clicked()
            {
                self.history(false);
            }
            if ui
                .small_button("Up")
                .on_hover_text("Parent folder (Alt+Up)")
                .clicked()
            {
                self.parent();
            }
            let width = if narrow {
                ui.available_width().max(90.0)
            } else {
                (ui.available_width() - 270.0).max(120.0)
            };
            self.breadcrumb_bar(ui, width);
            if !narrow {
                self.navigation_search(ui, false);
            }
        });
        if narrow {
            ui.horizontal(|ui| self.navigation_search(ui, true));
        }
    }

    fn aero_navigation_bar(&mut self, ui: &mut egui::Ui) {
        let narrow = ui.available_width() < 760.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (is_back, enabled, tip) in [
                (true, !self.current().back.is_empty(), "Back (Alt+Left)"),
                (
                    false,
                    !self.current().forward.is_empty(),
                    "Forward (Alt+Right)",
                ),
            ] {
                let (rect, response) = ui
                    .add_enabled_ui(enabled, |ui| {
                        ui.allocate_exact_size(Vec2::splat(27.0), egui::Sense::click())
                    })
                    .inner;
                let p = ui.painter();
                let c = rect.center();
                let alpha = if enabled { 1.0 } else { 0.38 };
                let base = if response.hovered() && enabled {
                    Color32::from_rgb(46, 138, 232)
                } else {
                    Color32::from_rgb(35, 114, 206)
                };
                p.circle_filled(c, 12.0, base.gamma_multiply(alpha));
                // Authentic Windows 7 Aero top glass specular crescent.
                p.circle_filled(
                    c + Vec2::new(0.0, -4.5),
                    7.5,
                    Color32::from_rgba_unmultiplied(214, 240, 255, (115.0 * alpha) as u8),
                );
                p.circle_stroke(
                    c,
                    12.0,
                    egui::Stroke::new(1.1, Color32::from_rgb(24, 78, 148).gamma_multiply(alpha)),
                );
                let d = if is_back { -1.0 } else { 1.0 };
                let arrow_ink = Color32::WHITE.gamma_multiply(alpha);
                p.add(egui::Shape::convex_polygon(
                    vec![
                        c + Vec2::new(6.0 * d, 0.0),
                        c + Vec2::new(-d, -5.5),
                        c + Vec2::new(-d, 5.5),
                    ],
                    arrow_ink,
                    egui::Stroke::NONE,
                ));
                p.rect_filled(
                    Rect::from_center_size(c + Vec2::new(-3.5 * d, 0.0), Vec2::new(5.5, 4.2)),
                    0,
                    arrow_ink,
                );
                if response.on_hover_text(tip).clicked() {
                    self.history(is_back);
                }
            }
            if ui
                .small_button("Up")
                .on_hover_text("Parent folder (Alt+Up)")
                .clicked()
            {
                self.parent();
            }
            let width = if narrow {
                ui.available_width().max(100.0)
            } else {
                (ui.available_width() - 260.0).max(120.0)
            };
            self.breadcrumb_bar(ui, width);
            if !narrow {
                self.navigation_search(ui, false);
            }
        });
        if narrow {
            ui.horizontal(|ui| self.navigation_search(ui, true));
        }
    }

    fn breadcrumb_bar(&mut self, ui: &mut egui::Ui, width: f32) {
        if self.focus_address {
            self.breadcrumb_edit_address = true;
        }
        let remote = self.current().remote_uri.is_some();
        let win10 = self.theme.shell_kind() == ShellKind::Ribbon;
        let aqua = self.theme.shell_kind() == ShellKind::Aqua;
        let finder_shell = matches!(
            self.theme.shell_kind(),
            ShellKind::Finder | ShellKind::Chromeos
        );
        egui::Frame::new()
            .fill(Color32::WHITE)
            .stroke(egui::Stroke::new(
                1.0,
                if win10 || aqua || finder_shell {
                    self.theme.palette.border()
                } else {
                    Color32::from_rgb(121, 161, 188)
                },
            ))
            .corner_radius(if win10 {
                0
            } else if aqua {
                11
            } else if finder_shell {
                8
            } else {
                2
            })
            .inner_margin(egui::Margin::symmetric(4, 2))
            .show(ui, |ui| {
                ui.set_width((width - 10.0).max(90.0));
                ui.set_min_height(24.0);
                if self.breadcrumb_edit_address || remote {
                    let edit = ui.add_sized(
                        [(width - 17.0).max(78.0), 23.0],
                        egui::TextEdit::singleline(&mut self.current_mut().address)
                            .frame(egui::Frame::NONE)
                            .hint_text("Address (Ctrl+L)"),
                    );
                    if self.focus_address {
                        ui.memory_mut(|memory| memory.request_focus(edit.id));
                        self.focus_address = false;
                    }
                    let enter = ui.input(|input| input.key_pressed(Key::Enter));
                    let escape = ui.input(|input| input.key_pressed(Key::Escape));
                    if edit.lost_focus() || escape {
                        if enter && !escape {
                            let address = self.current().address.clone();
                            self.navigate_address(address);
                        } else {
                            // Editing the address is not navigation until Enter.
                            let address = self
                                .current()
                                .remote_uri
                                .clone()
                                .unwrap_or_else(|| self.current().path.display().to_string());
                            self.current_mut().address = address;
                        }
                        self.breadcrumb_edit_address = false;
                    }
                } else {
                    let crumbs = crate::aero::breadcrumbs(&self.current().path, &config::home());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        ui.allocate_ui_with_layout(
                            egui::vec2((width - 52.0).max(48.0), 23.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                egui::ScrollArea::horizontal()
                                    .id_salt(("address-crumbs", self.theme.id.as_str()))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 1.0;
                                            let crumb_color = if win10 || finder_shell {
                                                Color32::from_rgb(48, 48, 48)
                                            } else {
                                                Color32::from_rgb(39, 71, 98)
                                            };
                                            let show_hidden = self.config.show_hidden;
                                            let mut nav_target = None;
                                            let mut tab_target = None;
                                            for crumb in crumbs {
                                                let response = ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new(&crumb.label)
                                                                .size(12.0)
                                                                .color(crumb_color),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text(
                                                        crumb.path.display().to_string(),
                                                    );
                                                if self.drop_targets_active {
                                                    self.drop_areas.push(DropArea {
                                                        tab_id: self.current().id,
                                                        destination: crumb.path.clone(),
                                                        rect: response.rect,
                                                        folder: true,
                                                    });
                                                }
                                                if response.middle_clicked() {
                                                    tab_target = Some(crumb.path.clone());
                                                } else if response.clicked() {
                                                    nav_target = Some(crumb.path.clone());
                                                }
                                                ui.push_id(&crumb.path, |ui| {
                                                    ui.scope(|ui| {
                                                        ui.style_mut().spacing.button_padding =
                                                            egui::vec2(2.0, 1.0);
                                                        ui.visuals_mut()
                                                            .widgets
                                                            .inactive
                                                            .weak_bg_fill = Color32::TRANSPARENT;
                                                        ui.menu_button(
                                                            egui::RichText::new("›")
                                                                .size(12.0)
                                                                .color(crumb_color),
                                                            |ui| {
                                                                ui.set_min_width(170.0);
                                                                let subfolders =
                                                                    immediate_subfolders(
                                                                        &crumb.path,
                                                                        show_hidden,
                                                                    );
                                                                if subfolders.is_empty() {
                                                                    ui.weak("(no subfolders)");
                                                                } else {
                                                                    egui::ScrollArea::vertical()
                                                                        .max_height(320.0)
                                                                        .show(ui, |ui| {
                                                                            for (name, path) in
                                                                                subfolders
                                                                            {
                                                                                let item = ui
                                                                                    .button(&name);
                                                                                if item
                                                                                    .middle_clicked(
                                                                                    )
                                                                                {
                                                                                    tab_target =
                                                                                        Some(path);
                                                                                    ui.close();
                                                                                } else if item
                                                                                    .clicked()
                                                                                {
                                                                                    nav_target =
                                                                                        Some(path);
                                                                                    ui.close();
                                                                                }
                                                                            }
                                                                        });
                                                                }
                                                            },
                                                        );
                                                    });
                                                });
                                            }
                                            if let Some(path) = tab_target {
                                                self.new_tab(path);
                                            } else if let Some(path) = nav_target {
                                                self.navigate(path);
                                            }
                                        });
                                    });
                            },
                        );
                        if ui
                            .small_button("...")
                            .on_hover_text("Type a path (Ctrl+L)")
                            .clicked()
                        {
                            self.breadcrumb_edit_address = true;
                            self.focus_address = true;
                        }
                    });
                }
            });
    }

    fn aero_command_bar(&mut self, ui: &mut egui::Ui) {
        let local = self.current().remote_uri.is_none();
        let has_selection = local && !self.current().selected.is_empty();
        egui::Frame::new()
            .fill(Color32::from_rgb(236, 245, 253))
            .stroke(egui::Stroke::new(1.0, Color32::from_rgb(180, 204, 230)))
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                let r = ui.max_rect();
                let mid = r.top() + r.height() * 0.5;
                ui.painter().rect_filled(
                    Rect::from_min_max(Pos2::new(r.left(), mid), r.right_bottom()),
                    0,
                    Color32::from_rgb(218, 234, 250),
                );
                ui.painter().line_segment(
                    [
                        r.left_top() + Vec2::new(0.0, 1.0),
                        r.right_top() + Vec2::new(0.0, 1.0),
                    ],
                    egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 210)),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    ui.menu_button("Organize", |ui| {
                        ui.set_min_width(195.0);
                        if ui
                            .add_enabled(local, egui::Button::new("New folder  Ctrl+N"))
                            .clicked()
                        {
                            self.file_command(FileCommand::NewFolder);
                            ui.close();
                        }
                        ui.separator();
                        for (label, enabled, command) in [
                            ("Cut  Ctrl+X", has_selection, FileCommand::Cut),
                            ("Copy  Ctrl+C", has_selection, FileCommand::Copy),
                            ("Paste  Ctrl+V", local, FileCommand::Paste),
                            ("Rename  F2", has_selection, FileCommand::Rename),
                            ("Move to Trash  Delete", has_selection, FileCommand::Trash),
                            (
                                "Properties  Alt+Enter",
                                has_selection,
                                FileCommand::Properties,
                            ),
                        ] {
                            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                                self.file_command(command);
                                ui.close();
                            }
                        }
                    });
                    if ui
                        .add_enabled(has_selection, egui::Button::new("Open"))
                        .clicked()
                        && let Some(entry) = self
                            .current()
                            .entries
                            .iter()
                            .find(|entry| self.current().selected.contains(&entry.path))
                            .cloned()
                    {
                        self.activate(&entry);
                    }
                    ui.menu_button("Share", |ui| {
                        ui.set_min_width(175.0);
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Copy file path"))
                            .on_hover_text("Copy the selected Linux path for sharing")
                            .clicked()
                        {
                            self.copy_selected_paths(ui.ctx());
                            ui.close();
                        }
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Compress selected…"))
                            .on_hover_text(
                                "Create a local archive without overwriting existing files",
                            )
                            .clicked()
                        {
                            self.open_archive_create();
                            ui.close();
                        }
                    });
                    if ui
                        .add_enabled(local, egui::Button::new("New folder"))
                        .clicked()
                    {
                        self.file_command(FileCommand::NewFolder);
                    }
                    if ui
                        .add_enabled(local, egui::Button::new("Add to favorites"))
                        .clicked()
                    {
                        self.toggle_bookmark();
                    }
                    ui.separator();
                    ui.menu_button("Views", |ui| {
                        ui.set_min_width(185.0);
                        for (title, view) in [
                            ("Details", "list"),
                            ("Large icons", "grid"),
                            ("Compact list", "compact"),
                        ] {
                            if ui
                                .selectable_label(self.config.view == view, title)
                                .clicked()
                            {
                                self.config.view = view.into();
                                self.dirty_config = true;
                                self.save_current_folder_view();
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui
                            .checkbox(&mut self.config.show_sidebar, "Navigation pane")
                            .changed()
                        {
                            self.dirty_config = true;
                        }
                        if ui.button("Toggle split view  F3").clicked() {
                            self.toggle_split_view();
                            ui.close();
                        }
                    });
                    if ui
                        .add_enabled(has_selection, egui::Button::new(i18n::tr("Preview pane")))
                        .clicked()
                        && let Some(path) = self.selected_paths().first().cloned()
                    {
                        if self.preview_path.as_ref() == Some(&path) {
                            self.preview_path = None;
                            self.preview_content = None;
                        } else {
                            self.open_preview(path);
                        }
                    }
                    if ui
                        .button(if self.aero_advanced_open {
                            "Hide tools"
                        } else {
                            "More tools"
                        })
                        .on_hover_text(
                            "Archives, filters, saved searches, session and theme settings",
                        )
                        .clicked()
                    {
                        self.aero_advanced_open = !self.aero_advanced_open;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button("?")
                            .on_hover_text("Keyboard shortcuts (F1)")
                            .clicked()
                        {
                            self.dialog = Some(Dialog::Shortcuts {
                                filter: String::new(),
                            });
                        }
                    });
                });
            });
    }

    fn luna_navigation_bar(&mut self, ui: &mut egui::Ui) {
        use shell_components::{LunaPanel as Panel, luna_panel_open};
        if ui.available_width() < 560.0 {
            // Two complete rows; never leave half a toolbar icon beyond the
            // narrow edge when egui's horizontal wrap meets a nested menu.
            ui.horizontal(|ui| self.luna_history_buttons(ui));
            ui.horizontal(|ui| self.luna_search_and_view_buttons(ui));
        } else {
            ui.horizontal(|ui| {
                self.luna_history_buttons(ui);
                ui.separator();
                self.luna_search_and_view_buttons(ui);
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Address").size(12.0));
            let width = (ui.available_width() - 51.0).max(90.0);
            let address = ui.add_sized(
                [width, 24.0],
                egui::TextEdit::singleline(&mut self.current_mut().address)
                    .hint_text("Location (Ctrl+L)"),
            );
            if self.focus_address {
                ui.memory_mut(|memory| memory.request_focus(address.id));
                self.focus_address = false;
            }
            if (address.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)))
                || ui
                    .button(egui::RichText::new("Go").color(Color32::from_rgb(29, 113, 36)))
                    .clicked()
            {
                let value = self.current().address.clone();
                self.navigate_address(value);
            }
        });
        if luna_panel_open(ui.ctx(), Panel::Search) {
            ui.horizontal_wrapped(|ui| {
                ui.label("Search");
                self.navigation_search(ui, ui.available_width() < 800.0);
            });
        }
    }

    fn luna_history_buttons(&mut self, ui: &mut egui::Ui) {
        use shell_components::{LunaToolbarIcon as Icon, luna_toolbar_button};
        ui.spacing_mut().item_spacing.x = 2.0;
        if luna_toolbar_button(ui, "Back", Icon::Back, !self.current().back.is_empty()) {
            self.history(true);
        }
        if luna_toolbar_button(
            ui,
            "Forward",
            Icon::Forward,
            !self.current().forward.is_empty(),
        ) {
            self.history(false);
        }
        if luna_toolbar_button(ui, "Up", Icon::Up, true) {
            self.parent();
        }
    }

    fn luna_search_and_view_buttons(&mut self, ui: &mut egui::Ui) {
        use shell_components::{
            LunaPanel as Panel, LunaToolbarIcon as Icon, luna_panel_open, luna_toggle_panel,
            luna_toolbar_button,
        };
        ui.spacing_mut().item_spacing.x = 2.0;
        if luna_toolbar_button(ui, "Search", Icon::Search, true) {
            luna_toggle_panel(ui.ctx(), Panel::Search);
            self.focus_search = luna_panel_open(ui.ctx(), Panel::Search);
        }
        if luna_toolbar_button(ui, "Folders", Icon::Folders, true) {
            luna_toggle_panel(ui.ctx(), Panel::FolderTree);
            self.config.show_sidebar = true;
            self.dirty_config = true;
        }
        ui.separator();
        ui.menu_button("Views", |ui| {
            ui.set_min_width(130.0);
            for (label, view) in [("Icons", "grid"), ("Details", "list")] {
                if ui
                    .selectable_label(self.config.view == view, label)
                    .clicked()
                {
                    self.config.view = view.to_owned();
                    self.dirty_config = true;
                    ui.close();
                }
            }
        });
        if ui
            .small_button(i18n::tr("Refresh"))
            .on_hover_text("Refresh (Ctrl+R)")
            .clicked()
        {
            self.scan(self.active);
        }
    }

    fn navigation_buttons(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(!self.current().back.is_empty(), egui::Button::new("<"))
            .on_hover_text("Back (Alt+Left)")
            .clicked()
        {
            self.history(true);
        }
        if ui
            .add_enabled(!self.current().forward.is_empty(), egui::Button::new(">"))
            .on_hover_text("Forward (Alt+Right)")
            .clicked()
        {
            self.history(false);
        }
        if ui
            .button("Up")
            .on_hover_text("Parent folder (Alt+Up)")
            .clicked()
        {
            self.parent();
        }
        if ui.button("Home").on_hover_text("Home").clicked() {
            self.navigate(config::home());
        }
    }

    fn navigation_address(&mut self, ui: &mut egui::Ui, compact: bool) {
        let address_width = if compact {
            (ui.available_width() - 92.0).max(90.0)
        } else {
            (ui.available_width() - 380.0).max(90.0)
        };
        let address = ui.add_sized(
            [address_width, 28.0],
            egui::TextEdit::singleline(&mut self.current_mut().address)
                .hint_text("Folder path (Ctrl+L)"),
        );
        if self.focus_address {
            ui.memory_mut(|memory| memory.request_focus(address.id));
            self.focus_address = false;
        }
        if address.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
            let value = self.current().address.clone();
            self.navigate_address(value);
        }
        if ui
            .button("Reload")
            .on_hover_text("Refresh (Ctrl+R)")
            .clicked()
        {
            self.scan(self.active);
        }
    }

    fn navigation_search(&mut self, ui: &mut egui::Ui, compact: bool) {
        let aero = matches!(
            self.theme.shell_kind(),
            ShellKind::Aero
                | ShellKind::Ribbon
                | ShellKind::Aqua
                | ShellKind::Finder
                | ShellKind::Chromeos
                | ShellKind::Classic
        );
        let search_width = if aero {
            if compact {
                (ui.available_width() - 112.0).max(90.0)
            } else {
                158.0
            }
        } else if compact {
            (ui.available_width() - 220.0).max(80.0)
        } else if ui.available_width() < 300.0 {
            90.0
        } else {
            170.0
        };
        let search = ui.add_enabled(
            true,
            egui::TextEdit::singleline(&mut self.current_mut().query)
                .desired_width(search_width)
                .hint_text(if aero {
                    "Search this folder"
                } else {
                    "Search here… (Ctrl+F)"
                }),
        );
        if self.focus_search {
            ui.memory_mut(|memory| memory.request_focus(search.id));
            self.focus_search = false;
        }
        if search.changed() {
            self.query_changed();
        }
        if !self.current().query.is_empty()
            && ui.small_button("×").on_hover_text("Clear search").clicked()
        {
            self.clear_query();
            ui.memory_mut(|memory| memory.request_focus(search.id));
        }
        if aero {
            ui.menu_button("Options", |ui| {
                ui.set_min_width(135.0);
                self.search_scope_buttons(ui);
            });
        } else {
            self.search_scope_buttons(ui);
        }
    }

    /// Start or postpone the search after the text changed.
    fn query_changed(&mut self) {
        let tab = self.current_mut();
        tab.selected.clear();
        if tab.remote_uri.is_some() || tab.recursive_search || tab.content_search {
            tab.cancel_scan();
            tab.search_pending = Some(Instant::now());
        } else if tab.entries.len() >= BACKGROUND_VIEW_THRESHOLD {
            // Coalesce rapid keystrokes before starting an expensive sort.
            tab.cancel_view();
            tab.visible.clear();
            tab.search_pending = Some(Instant::now());
        } else {
            self.rebuild_visible(self.active);
        }
    }

    fn clear_query(&mut self) {
        let tab = self.current_mut();
        tab.query.clear();
        tab.search_pending = None;
        tab.cancel_view();
        tab.selected.clear();
        if tab.remote_uri.is_some() || tab.recursive_search || tab.content_search {
            self.scan(self.active);
        } else {
            self.rebuild_visible(self.active);
        }
    }

    fn search_scope_buttons(&mut self, ui: &mut egui::Ui) {
        let remote = self.current().remote_uri.is_some();
        if ui
            .add_enabled(
                true,
                egui::Button::new("Subfolders").selected(self.current().recursive_search),
            )
            .on_hover_text(
                "Search the current folder and its subfolders (same filesystem for content search)",
            )
            .clicked()
        {
            let next = !self.current().recursive_search;
            self.current_mut().recursive_search = next;
            self.current_mut().search_pending = None;
            self.scan(self.active);
        }
        if ui
            .add_enabled(
                !remote,
                egui::Button::new("Contents").selected(self.current().content_search),
            )
            .on_hover_text(if remote { "Network content search is disabled; filenames are read-only" } else { "Also search local UTF-8 file contents (up to 2 MiB/file, 4,096 files, 64 MiB/12 s total); no background index" })
            .clicked()
        {
            let next = !self.current().content_search;
            self.current_mut().content_search = next;
            self.current_mut().search_pending = None;
            self.scan(self.active);
        }
    }

    /// One canonical Places interaction regardless of the selected rice.
    /// Renderers only draw the row; navigation and window spawning live here.
    fn place_response(&mut self, ui: &mut egui::Ui, response: egui::Response, path: PathBuf) {
        let new_tab_shortcut = response.middle_clicked()
            || (response.has_focus()
                && ui.input(|input| input.modifiers.shift && input.key_pressed(egui::Key::Enter)));
        let open_here = response.clicked()
            || (response.has_focus()
                && !new_tab_shortcut
                && ui.input(|input| {
                    input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
                }));
        response
            .on_hover_text(format!(
                "{}\nRight-click for Places actions · Middle-click / Shift+Enter: new tab",
                path.display()
            ))
            .context_menu(|ui| {
                ui.set_min_width(165.0);
                if ui.button("Open").clicked() {
                    self.navigate(path.clone());
                    ui.close();
                }
                if ui.button("Open in new tab").clicked() {
                    self.new_tab(path.clone());
                    ui.close();
                }
                if ui.button("Open in new window").clicked() {
                    self.spawn_window_for(path.clone());
                    ui.close();
                }
                ui.separator();
                if ui.button("Copy path").clicked() {
                    ui.ctx().copy_text(path.display().to_string());
                    ui.close();
                }
            });
        if new_tab_shortcut {
            self.new_tab(path);
        } else if open_here {
            self.navigate(path);
        }
    }

    fn sidebar_trash_row(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme.clone();
        let label = i18n::tr("Trash");
        let active = matches!(self.dialog, Some(Dialog::TrashBrowser { .. }));
        let response = match theme.shell_kind() {
            ShellKind::Chromeos => {
                chromeos::sidebar_response(ui, &theme, label, active, FilesNavIcon::Trash)
            }
            ShellKind::Classic => classic98::tree_link(ui, label, active, TreeIcon::Trash),
            ShellKind::Finder => {
                finder::sidebar_response(ui, &theme, label, active, FinderNavIcon::Trash)
            }
            ShellKind::Aqua => {
                aqua::sidebar_response(ui, &theme, label, active, aqua::AquaNavIcon::Trash)
            }
            ShellKind::Ribbon => shell_components::win10_sidebar_response(
                ui,
                &theme,
                label,
                active,
                shell_components::Win10NavIcon::Trash,
            ),
            ShellKind::Luna => shell_components::luna_link_response(
                ui,
                label,
                true,
                shell_components::LunaLinkIcon::Trash,
            ),
            ShellKind::Aero => shell_components::aero_sidebar_response(
                ui,
                label,
                active,
                shell_components::AeroNavIcon::Trash,
            ),
            ShellKind::Modern => {
                shell_components::modern_trash_sidebar_response(ui, &theme, label, active)
            }
        }
        .on_hover_text("Browse, restore, or empty desktop Trash");
        if response.clicked() {
            self.open_trash_browser();
        }
        response.context_menu(|ui| {
            ui.set_min_width(155.0);
            if ui.button(i18n::tr("Open Trash")).clicked() {
                self.open_trash_browser();
                ui.close();
            }
            if ui.button(i18n::tr("Empty Trash…")).clicked() {
                self.open_trash_browser();
                if let Some(Dialog::TrashBrowser { confirm_empty, .. }) = self.dialog.as_mut() {
                    *confirm_empty = true;
                }
                ui.close();
            }
        });
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        if !self.config.show_sidebar {
            return;
        }
        let theme = self.theme.clone();
        let sidebar_id = egui::IdSalt::new(("places", theme.id.as_str()));
        let panel = match theme.sidebar_position() {
            SidebarPosition::Left => egui::Panel::left(sidebar_id),
            SidebarPosition::Right => egui::Panel::right(sidebar_id),
        };
        panel
            .resizable(true)
            .default_size(
                theme
                    .sidebar_width()
                    .min((ui.available_width() * 0.36).max(126.0)),
            )
            .min_size(120.0)
            // `default_size` only affects the initial frame. Cap an already
            // open/resized sidebar as the application window shrinks, too.
            .max_size((ui.available_width() * 0.42).max(120.0))
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.sidebar())
                    .inner_margin(
                        if matches!(
                            theme.shell_kind(),
                            ShellKind::Ribbon
                                | ShellKind::Aqua
                                | ShellKind::Finder
                                | ShellKind::Chromeos
                                | ShellKind::Classic
                        ) {
                            egui::Margin::symmetric(5, 8)
                        } else {
                            egui::Margin::same(10)
                        },
                    ),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if theme.shell_kind() == ShellKind::Luna
                        && shell_components::luna_panel_open(
                            ui.ctx(),
                            shell_components::LunaPanel::FolderTree,
                        )
                    {
                        ui.label(
                            egui::RichText::new("Folders")
                                .strong()
                                .color(theme.palette.accent()),
                        );
                        ui.separator();
                        self.folder_tree_root(ui);
                        return;
                    }
                    let sections = theme.sidebar_sections();
                    for (index, section) in sections.into_iter().enumerate() {
                        if index > 0 {
                            if matches!(
                                theme.shell_kind(),
                                ShellKind::Luna
                                    | ShellKind::Aero
                                    | ShellKind::Ribbon
                                    | ShellKind::Aqua
                                    | ShellKind::Finder
                                    | ShellKind::Chromeos
                            ) {
                                ui.add_space(9.0);
                            } else {
                                ui.add_space(14.0);
                                ui.separator();
                            }
                        }
                        let mut render_section = |ui: &mut egui::Ui| match section {
                            SidebarSection::Tasks => self.sidebar_tasks(ui),
                            SidebarSection::Places => {
                                if theme.shell_kind() == ShellKind::Chromeos {
                                    let home = config::home();
                                    let response = chromeos::sidebar_response(
                                        ui,
                                        &theme,
                                        "My files",
                                        self.current().path == home,
                                        FilesNavIcon::Home,
                                    );
                                    self.place_response(ui, response, home.clone());
                                    for (name, icon) in [
                                        ("Downloads", FilesNavIcon::Download),
                                        ("Documents", FilesNavIcon::Folder),
                                        ("Pictures", FilesNavIcon::Image),
                                        ("Music", FilesNavIcon::Music),
                                        ("Videos", FilesNavIcon::Video),
                                        ("Desktop", FilesNavIcon::Folder),
                                    ] {
                                        let path = home.join(name);
                                        if self
                                            .places
                                            .iter()
                                            .any(|(_, available)| available == &path)
                                        {
                                            let response = chromeos::sidebar_response(
                                                ui,
                                                &theme,
                                                name,
                                                self.current().path == path,
                                                icon,
                                            );
                                            self.place_response(ui, response, path);
                                        }
                                    }
                                    self.sidebar_trash_row(ui);
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Classic {
                                    for (label, path) in self.places.clone() {
                                        let icon = if path == Path::new("/") {
                                            TreeIcon::Disk
                                        } else if path == config::home() {
                                            TreeIcon::Home
                                        } else {
                                            TreeIcon::Folder
                                        };
                                        let response = classic98::tree_link(
                                            ui,
                                            label,
                                            self.current().path == path,
                                            icon,
                                        );
                                        self.place_response(ui, response, path);
                                    }
                                    self.sidebar_trash_row(ui);
                                    ui.collapsing("Browse folders", |ui| self.folder_tree_root(ui));
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Finder {
                                    for (name, path) in self.places.clone() {
                                        let icon = match name {
                                            "Downloads" => FinderNavIcon::Downloads,
                                            "Pictures" => FinderNavIcon::Pictures,
                                            "Music" => FinderNavIcon::Music,
                                            _ if path == Path::new("/") => FinderNavIcon::Computer,
                                            _ => FinderNavIcon::Home,
                                        };
                                        let response = finder::sidebar_response(
                                            ui,
                                            &theme,
                                            name,
                                            self.current().path == path,
                                            icon,
                                        );
                                        self.place_response(ui, response, path);
                                    }
                                    self.sidebar_trash_row(ui);
                                    ui.collapsing("Folder tree", |ui| self.folder_tree_root(ui));
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Aqua {
                                    for (name, path) in self.places.clone() {
                                        let label = if path == Path::new("/") {
                                            "Filesystem"
                                        } else {
                                            name
                                        };
                                        let icon = if path == Path::new("/") {
                                            aqua::AquaNavIcon::Computer
                                        } else if path == config::home() {
                                            aqua::AquaNavIcon::Home
                                        } else {
                                            aqua::AquaNavIcon::Folder
                                        };
                                        let response = aqua::sidebar_response(
                                            ui,
                                            &theme,
                                            label,
                                            self.current().path == path,
                                            icon,
                                        );
                                        self.place_response(ui, response, path);
                                    }
                                    self.sidebar_trash_row(ui);
                                    ui.add_space(5.0);
                                    ui.collapsing("Browse folders", |ui| self.folder_tree_root(ui));
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Ribbon {
                                    for (name, path) in self.places.clone() {
                                        let label = if path == Path::new("/") {
                                            "Linux filesystem"
                                        } else {
                                            name
                                        };
                                        let response = shell_components::win10_sidebar_response(
                                            ui,
                                            &theme,
                                            label,
                                            self.current().path == path,
                                            if path == Path::new("/") {
                                                shell_components::Win10NavIcon::Computer
                                            } else {
                                                shell_components::Win10NavIcon::Folder
                                            },
                                        );
                                        self.place_response(ui, response, path);
                                    }
                                    self.sidebar_trash_row(ui);
                                    ui.collapsing("Folders", |ui| self.folder_tree_root(ui));
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Luna {
                                    use shell_components::{LunaLinkIcon as Icon, luna_link};
                                    for (label, path) in self.places.clone() {
                                        let title = if path == Path::new("/") {
                                            "My Computer"
                                        } else {
                                            label
                                        };
                                        let response = shell_components::luna_link_response(
                                            ui,
                                            title,
                                            true,
                                            if path == Path::new("/") {
                                                Icon::Computer
                                            } else {
                                                Icon::Folder
                                            },
                                        );
                                        self.place_response(ui, response, path);
                                    }
                                    self.sidebar_trash_row(ui);
                                    if luna_link(ui, "Network Places", true, Icon::Computer) {
                                        self.discovery_open = true;
                                        if self.discovery_hosts.is_empty() {
                                            self.start_discovery();
                                        }
                                    }
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Aero {
                                    let home = config::home();
                                    for (index, (name, path)) in
                                        self.places.clone().into_iter().enumerate()
                                    {
                                        let icon = if index == 0
                                            || (path == home && path != Path::new("/"))
                                        {
                                            shell_components::AeroNavIcon::Home
                                        } else if path == Path::new("/") {
                                            shell_components::AeroNavIcon::Computer
                                        } else if matches!(
                                            name,
                                            "Documents" | "Pictures" | "Music" | "Videos"
                                        ) {
                                            shell_components::AeroNavIcon::Library
                                        } else {
                                            shell_components::AeroNavIcon::Folder
                                        };
                                        let response = shell_components::aero_sidebar_response(
                                            ui,
                                            name,
                                            self.current().path == path,
                                            icon,
                                        );
                                        self.place_response(ui, response, path);
                                    }
                                    self.sidebar_trash_row(ui);
                                    // The folder tree stays available for directories that
                                    // are not one of the conventional user libraries.
                                    ui.add_space(4.0);
                                    ui.collapsing(i18n::tr("Folders"), |ui| {
                                        self.folder_tree_root(ui)
                                    });
                                    return;
                                }
                                ui.add_space(8.0);
                                for (label, path) in self.places.clone() {
                                    let response = ui.add_sized(
                                        [ui.available_width(), 29.0],
                                        egui::Button::new(label)
                                            .selected(self.current().path == path),
                                    );
                                    self.place_response(ui, response, path);
                                }
                                self.sidebar_trash_row(ui);
                                ui.collapsing("Folder tree", |ui| self.folder_tree_root(ui));
                            }
                            SidebarSection::Favorites => {
                                if theme.shell_kind() == ShellKind::Chromeos {
                                    for path in self.config.bookmarks.clone() {
                                        ui.set_opacity(self.place_opacity(&path));
                                        let label =
                                            path.file_name().unwrap_or_default().to_string_lossy();
                                        if chromeos::sidebar_link(
                                            ui,
                                            &theme,
                                            &shorten(&label, 22),
                                            self.current().path == path,
                                            FilesNavIcon::Shortcut,
                                        ) {
                                            self.navigate(path);
                                        }
                                    }
                                    ui.set_opacity(1.0);
                                    if self.current().remote_uri.is_none()
                                        && ui
                                            .small_button(
                                                if self
                                                    .config
                                                    .bookmarks
                                                    .contains(&self.current().path)
                                                {
                                                    "− Remove shortcut"
                                                } else {
                                                    "+ Add shortcut"
                                                },
                                            )
                                            .clicked()
                                    {
                                        self.toggle_bookmark();
                                    }
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Classic {
                                    for path in self.config.bookmarks.clone() {
                                        ui.set_opacity(self.place_opacity(&path));
                                        let label =
                                            path.file_name().unwrap_or_default().to_string_lossy();
                                        let response = classic98::tree_link(
                                            ui,
                                            &shorten(&label, 23),
                                            self.current().path == path,
                                            TreeIcon::Favorite,
                                        );
                                        if classic98::activated(ui, &response) {
                                            self.navigate(path);
                                        }
                                    }
                                    ui.set_opacity(1.0);
                                    if self.current().remote_uri.is_none()
                                        && ui.small_button("Add to Favorites").clicked()
                                    {
                                        self.toggle_bookmark();
                                    }
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Finder {
                                    let home = config::home();
                                    for path in self.config.bookmarks.clone() {
                                        ui.set_opacity(self.place_opacity(&path));
                                        if path == home {
                                            continue;
                                        }
                                        let name = path
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .into_owned();
                                        if finder::sidebar_link(
                                            ui,
                                            &theme,
                                            &shorten(&name, 22),
                                            self.current().path == path,
                                            FinderNavIcon::Favorite,
                                        ) {
                                            self.navigate(path);
                                        }
                                    }
                                    ui.set_opacity(1.0);
                                    if self.current().remote_uri.is_none()
                                        && ui
                                            .small_button(
                                                if self
                                                    .config
                                                    .bookmarks
                                                    .contains(&self.current().path)
                                                {
                                                    "Remove from Favorites"
                                                } else {
                                                    "+ Add to Favorites"
                                                },
                                            )
                                            .clicked()
                                    {
                                        self.toggle_bookmark();
                                    }
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Aqua {
                                    for path in self.config.bookmarks.clone() {
                                        ui.set_opacity(self.place_opacity(&path));
                                        let label = path
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .into_owned();
                                        if aqua::sidebar_link(
                                            ui,
                                            &theme,
                                            &label,
                                            self.current().path == path,
                                            aqua::AquaNavIcon::Favorite,
                                        ) {
                                            self.navigate(path);
                                        }
                                    }
                                    ui.set_opacity(1.0);
                                    let pinned =
                                        self.config.bookmarks.contains(&self.current().path);
                                    if ui
                                        .small_button(if pinned {
                                            "Unpin this place"
                                        } else {
                                            "+ Pin this place"
                                        })
                                        .clicked()
                                    {
                                        self.toggle_bookmark();
                                    }
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Ribbon {
                                    for path in self.config.bookmarks.clone() {
                                        ui.set_opacity(self.place_opacity(&path));
                                        let label = path
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .into_owned();
                                        if shell_components::win10_sidebar_link(
                                            ui,
                                            &theme,
                                            &label,
                                            self.current().path == path,
                                            shell_components::Win10NavIcon::QuickAccess,
                                        ) {
                                            self.navigate(path);
                                        }
                                    }
                                    ui.set_opacity(1.0);
                                    if ui.small_button("Pin current folder").clicked() {
                                        self.toggle_bookmark();
                                    }
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Luna {
                                    use shell_components::{LunaLinkIcon as Icon, luna_link};
                                    let selected = self.selected_paths();
                                    if let Some(path) = selected.first() {
                                        ui.label(
                                            egui::RichText::new(
                                                path.file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy(),
                                            )
                                            .small()
                                            .strong(),
                                        );
                                        ui.small("Selected item");
                                    } else {
                                        let count = self.current().visible.len();
                                        ui.small(format!("{count} items in this folder"));
                                    }
                                    if luna_link(
                                        ui,
                                        "Add folder to favorites",
                                        true,
                                        Icon::Bookmark,
                                    ) {
                                        self.toggle_bookmark();
                                    }
                                    for path in self.config.bookmarks.clone() {
                                        ui.set_opacity(self.place_opacity(&path));
                                        let label =
                                            path.file_name().unwrap_or_default().to_string_lossy();
                                        if luna_link(ui, &label, true, Icon::Folder) {
                                            self.navigate(path);
                                        }
                                    }
                                    ui.set_opacity(1.0);
                                    return;
                                }
                                if theme.shell_kind() == ShellKind::Aero {
                                    for path in self.config.bookmarks.clone() {
                                        ui.set_opacity(self.place_opacity(&path));
                                        let label = path
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .into_owned();
                                        if shell_components::aero_sidebar_link(
                                            ui,
                                            &label,
                                            self.current().path == path,
                                            shell_components::AeroNavIcon::Favorite,
                                        ) {
                                            self.navigate(path);
                                        }
                                    }
                                    ui.set_opacity(1.0);
                                    if ui.small_button("Add current folder").clicked() {
                                        self.toggle_bookmark();
                                    }
                                    return;
                                }
                                for path in self.config.bookmarks.clone() {
                                    ui.set_opacity(self.place_opacity(&path));
                                    let label =
                                        path.file_name().unwrap_or_default().to_string_lossy();
                                    if ui
                                        .add_sized(
                                            [ui.available_width(), 29.0],
                                            egui::Button::new(format!("Favorite: {label}"))
                                                .selected(self.current().path == path),
                                        )
                                        .clicked()
                                    {
                                        self.navigate(path);
                                    }
                                }
                                ui.set_opacity(1.0);
                                if ui.small_button("+  Bookmark current folder").clicked() {
                                    self.toggle_bookmark();
                                }
                            }
                            SidebarSection::Volumes => {
                                let luna = theme.shell_kind() == ShellKind::Luna;
                                let aero = theme.shell_kind() == ShellKind::Aero;
                                let ribbon = theme.shell_kind() == ShellKind::Ribbon;
                                let aqua_shell = theme.shell_kind() == ShellKind::Aqua;
                                let finder_shell = theme.shell_kind() == ShellKind::Finder;
                                let chromeos_shell = theme.shell_kind() == ShellKind::Chromeos;
                                let classic_shell = theme.shell_kind() == ShellKind::Classic;
                                let connect = if chromeos_shell {
                                    !self.volume_busy
                                        && chromeos::sidebar_link(
                                            ui,
                                            &theme,
                                            "Connect to NAS",
                                            false,
                                            FilesNavIcon::Network,
                                        )
                                } else if classic_shell {
                                    let response = classic98::tree_link(
                                        ui,
                                        "Connect to NAS",
                                        false,
                                        TreeIcon::Network,
                                    );
                                    !self.volume_busy && classic98::activated(ui, &response)
                                } else if finder_shell {
                                    !self.volume_busy
                                        && finder::sidebar_link(
                                            ui,
                                            &theme,
                                            "Connect to server",
                                            false,
                                            FinderNavIcon::Network,
                                        )
                                } else if aqua_shell {
                                    !self.volume_busy
                                        && aqua::sidebar_link(
                                            ui,
                                            &theme,
                                            "Connect to NAS",
                                            false,
                                            aqua::AquaNavIcon::Network,
                                        )
                                } else if ribbon {
                                    !self.volume_busy
                                        && shell_components::win10_sidebar_link(
                                            ui,
                                            &theme,
                                            "Connect to NAS",
                                            false,
                                            shell_components::Win10NavIcon::Network,
                                        )
                                } else if aero {
                                    shell_components::aero_sidebar_link(
                                        ui,
                                        "Connect to NAS…",
                                        false,
                                        shell_components::AeroNavIcon::Network,
                                    )
                                } else if luna {
                                    shell_components::luna_link(
                                        ui,
                                        "Connect to network",
                                        !self.volume_busy,
                                        shell_components::LunaLinkIcon::Drive,
                                    )
                                } else {
                                    ui.add_enabled(
                                        !self.volume_busy,
                                        egui::Button::new("+ Connect to NAS…"),
                                    )
                                    .clicked()
                                };
                                if connect {
                                    self.open_network_login(String::new());
                                }
                                if self.volume_busy {
                                    ui.small("Device operation in progress…");
                                }
                                let inactive_devices = self
                                    .device_volumes
                                    .iter()
                                    .filter(|device| device.mount_paths.is_empty())
                                    .cloned()
                                    .collect::<Vec<_>>();
                                if !inactive_devices.is_empty() {
                                    let count = inactive_devices.len();
                                    let label = format!("{} ({count})", i18n::tr("Other devices"));
                                    ui.collapsing(label, |ui| {
                                        for volume in inactive_devices {
                                            if !volume.mount_paths.is_empty() {
                                                continue;
                                            }
                                            let title = format!(
                                                "{}: {}",
                                                if volume.removable { "Removable" } else { "USB" },
                                                volume.label
                                            );
                                            let action_label = if volume.encrypted {
                                                if volume.unlocked {
                                                    format!("Lock {title}…")
                                                } else {
                                                    format!("Unlock {title}…")
                                                }
                                            } else {
                                                format!("Mount {title}")
                                            };
                                            let response = ui
                                                .add_enabled(
                                                    !self.volume_busy,
                                                    egui::Button::new(action_label),
                                                )
                                                .on_hover_text(format!(
                                                    "{} · UDisks2/Polkit removable-device operation",
                                                    volume.device
                                                ));
                                            if response.clicked() {
                                                if volume.encrypted {
                                                    if volume.unlocked {
                                                        self.volume_confirm =
                                                            Some(VolumeAction::LockEncrypted(
                                                                volume.object_path.clone(),
                                                            ));
                                                    } else {
                                                        volume::clear_password(
                                                            &mut self.volume_unlock_password,
                                                        );
                                                        self.volume_unlock_target = Some((
                                                            volume.object_path.clone(),
                                                            title.clone(),
                                                        ));
                                                    }
                                                } else {
                                                    self.start_volume_action(
                                                        VolumeAction::MountDevice(
                                                            volume.object_path.clone(),
                                                        ),
                                                        false,
                                                    );
                                                }
                                            }
                                            if volume.ejectable || volume.can_power_off {
                                                response.context_menu(|ui| {
                                                    if volume.ejectable
                                                        && ui
                                                            .add_enabled(
                                                                !self.volume_busy,
                                                                egui::Button::new("Eject drive…"),
                                                            )
                                                            .clicked()
                                                    {
                                                        self.volume_confirm =
                                                            Some(VolumeAction::EjectDrive(
                                                                volume.drive_path.clone(),
                                                            ));
                                                        ui.close();
                                                    }
                                                    if volume.can_power_off
                                                        && ui
                                                            .add_enabled(
                                                                !self.volume_busy,
                                                                egui::Button::new(
                                                                    "Safely power off USB drive…",
                                                                ),
                                                            )
                                                            .clicked()
                                                    {
                                                        self.volume_confirm =
                                                            Some(VolumeAction::PowerOffDrive(
                                                                volume.drive_path.clone(),
                                                            ));
                                                        ui.close();
                                                    }
                                                });
                                            }
                                        }
                                    });
                                }
                                let saved_networks = self.config.remote_favorites.clone();
                                if !saved_networks.is_empty() {
                                    let count = saved_networks.len();
                                    let label = format!("{} ({count})", i18n::tr("Saved network connections"));
                                    ui.collapsing(label, |ui| {
                                        for uri in saved_networks {
                                            if !matches!(
                                                Location::parse(uri.clone().into()),
                                                Ok(Location::Remote(_))
                                            ) {
                                                continue;
                                            }
                                            let display = network_favorite_label(&uri);
                                            let remote_clicked = if chromeos_shell {
                                                chromeos::sidebar_link(
                                                    ui,
                                                    &theme,
                                                    &shorten(&display, 24),
                                                    false,
                                                    FilesNavIcon::Network,
                                                )
                                            } else if classic_shell {
                                                let response = classic98::tree_link(
                                                    ui,
                                                    &shorten(&display, 25),
                                                    false,
                                                    TreeIcon::Network,
                                                );
                                                classic98::activated(ui, &response)
                                            } else if finder_shell {
                                                finder::sidebar_link(
                                                    ui,
                                                    &theme,
                                                    &shorten(&display, 24),
                                                    false,
                                                    FinderNavIcon::Network,
                                                )
                                            } else if aqua_shell {
                                                aqua::sidebar_link(
                                                    ui,
                                                    &theme,
                                                    &shorten(&display, 24),
                                                    false,
                                                    aqua::AquaNavIcon::Network,
                                                )
                                            } else if aero {
                                                shell_components::aero_sidebar_response(
                                                    ui,
                                                    &shorten(&display, 24),
                                                    false,
                                                    shell_components::AeroNavIcon::Network,
                                                )
                                                .on_hover_text(&uri)
                                                .clicked()
                                            } else {
                                                ui.button(format!("NAS: {}", shorten(&display, 27)))
                                                    .on_hover_text(&uri)
                                                    .clicked()
                                            };
                                            if remote_clicked {
                                                self.navigate_remote(uri);
                                            }
                                        }
                                    });
                                }
                                for volume in self.volumes.clone() {
                                    let path = volume.path;
                                    ui.set_opacity(self.place_opacity(&path));
                                    // Root remains in Places; avoid a duplicate device row.
                                    if path == Path::new("/") {
                                        continue;
                                    }
                                    let device = self
                                        .device_volumes
                                        .iter()
                                        .find(|device| {
                                            device
                                                .mount_paths
                                                .iter()
                                                .any(|mounted| mounted == &path)
                                        })
                                        .cloned();
                                    let label = if path == Path::new("/") {
                                        "System disk".to_owned()
                                    } else {
                                        format!(
                                            "{}: {}",
                                            if volume.network { "Network" } else { "Volume" },
                                            path.file_name().unwrap_or_default().to_string_lossy()
                                        )
                                    };
                                    let response = if chromeos_shell {
                                        chromeos::sidebar_response(
                                            ui,
                                            &theme,
                                            &label,
                                            self.current().path == path,
                                            if volume.network {
                                                FilesNavIcon::Network
                                            } else {
                                                FilesNavIcon::Drive
                                            },
                                        )
                                    } else if classic_shell {
                                        classic98::tree_link(
                                            ui,
                                            &label,
                                            self.current().path == path,
                                            if volume.network {
                                                TreeIcon::Network
                                            } else {
                                                TreeIcon::Disk
                                            },
                                        )
                                    } else if finder_shell {
                                        finder::sidebar_response(
                                            ui,
                                            &theme,
                                            &label,
                                            self.current().path == path,
                                            if path == Path::new("/") {
                                                FinderNavIcon::Computer
                                            } else if volume.network {
                                                FinderNavIcon::Network
                                            } else {
                                                FinderNavIcon::Folder
                                            },
                                        )
                                    } else if aqua_shell {
                                        aqua::sidebar_response(
                                            ui,
                                            &theme,
                                            &label,
                                            self.current().path == path,
                                            if path == Path::new("/") {
                                                aqua::AquaNavIcon::Computer
                                            } else if volume.network {
                                                aqua::AquaNavIcon::Network
                                            } else {
                                                aqua::AquaNavIcon::Folder
                                            },
                                        )
                                    } else if ribbon {
                                        shell_components::win10_sidebar_response(
                                            ui,
                                            &theme,
                                            &label,
                                            self.current().path == path,
                                            if path == Path::new("/") {
                                                shell_components::Win10NavIcon::Computer
                                            } else if volume.network {
                                                shell_components::Win10NavIcon::Network
                                            } else {
                                                shell_components::Win10NavIcon::Folder
                                            },
                                        )
                                    } else if aero {
                                        shell_components::aero_sidebar_response(
                                            ui,
                                            &label,
                                            self.current().path == path,
                                            if volume.network {
                                                shell_components::AeroNavIcon::Network
                                            } else {
                                                shell_components::AeroNavIcon::Computer
                                            },
                                        )
                                    } else {
                                        ui.add_sized(
                                            [ui.available_width(), 29.0],
                                            egui::Button::new(label)
                                                .selected(self.current().path == path),
                                        )
                                    }
                                    .on_hover_text(format!(
                                        "{}\nRight-click for mount actions",
                                        path.display()
                                    ));
                                    if !volume.network
                                        && let Some(&ratio) = self.volume_usage.get(&path)
                                    {
                                        shell_components::paint_volume_usage_bar(
                                            ui.painter(),
                                            response.rect,
                                            ratio,
                                            &theme,
                                        );
                                    }
                                    if path != Path::new("/") {
                                        response.context_menu(|ui| {
                                            if ui
                                                .add_enabled(
                                                    !self.volume_busy,
                                                    egui::Button::new("Unmount safely…"),
                                                )
                                                .clicked()
                                            {
                                                self.volume_confirm =
                                                    Some(device.as_ref().map_or_else(
                                                        || VolumeAction::Unmount(path.clone()),
                                                        |device| VolumeAction::UnmountDevice {
                                                            object_path: device.object_path.clone(),
                                                            mount_point: path.clone(),
                                                        },
                                                    ));
                                                ui.close();
                                            }
                                            if ui
                                                .add_enabled(
                                                    !self.volume_busy,
                                                    egui::Button::new("Eject…"),
                                                )
                                                .clicked()
                                            {
                                                self.volume_confirm = Some(
                                                    device
                                                        .as_ref()
                                                        .filter(|device| device.ejectable)
                                                        .map_or_else(
                                                            || VolumeAction::Eject(path.clone()),
                                                            |device| {
                                                                VolumeAction::EjectDrive(
                                                                    device.drive_path.clone(),
                                                                )
                                                            },
                                                        ),
                                                );
                                                ui.close();
                                            }
                                        });
                                    }
                                    let activated = if chromeos_shell {
                                        chromeos::activated(ui, &response)
                                    } else if classic_shell {
                                        classic98::activated(ui, &response)
                                    } else if finder_shell {
                                        finder::sidebar_activated(ui, &response)
                                    } else if aqua_shell {
                                        aqua::sidebar_activated(ui, &response)
                                    } else if ribbon {
                                        shell_components::win10_sidebar_activated(ui, &response)
                                    } else {
                                        response.clicked()
                                    };
                                    if activated {
                                        self.navigate(path);
                                    }
                                }
                                ui.set_opacity(1.0);
                            }
                        };
                        shell_components::sidebar_section(
                            ui,
                            &theme,
                            index,
                            section,
                            &mut render_section,
                        );
                    }
                });
            });
    }

    fn folder_tree_root(&mut self, ui: &mut egui::Ui) {
        let home = config::home();
        self.folder_tree_entry(ui, home, 0);
        self.folder_tree_entry(ui, PathBuf::from("/"), 0);
    }

    fn folder_tree_entry(&mut self, ui: &mut egui::Ui, path: PathBuf, depth: usize) {
        if depth > 8 {
            return;
        }
        let expanded = self.tree_expanded.contains(&path);
        let title = if path == Path::new("/") {
            "Filesystem".to_owned()
        } else if depth == 0 {
            "Home".to_owned()
        } else {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 9.0);
            if ui
                // Linux's bundled egui font cannot render the Unicode tree
                // triangles consistently on the older Mint/Xfce targets.
                // Classic +/- affordances are period-correct for Win98 and
                // remain legible and keyboard-operable in every rice.
                .add(
                    egui::Button::new(if expanded { "-" } else { "+" }).min_size(Vec2::splat(24.0)),
                )
                .on_hover_text(if expanded {
                    "Collapse folder"
                } else {
                    "Expand folder"
                })
                .clicked()
            {
                if expanded {
                    self.tree_expanded.remove(&path);
                } else {
                    self.tree_expanded.insert(path.clone());
                    self.folder_tree.request(path.clone(), false);
                }
            }
            let label = ui
                .add(egui::Button::new(shorten(&title, 22)).selected(self.current().path == path));
            let label = label.on_hover_text(path.display().to_string());
            if self.drop_targets_active {
                self.drop_areas.push(DropArea {
                    tab_id: self.current().id,
                    destination: path.clone(),
                    rect: label.rect,
                    folder: true,
                });
            }
            if label.clicked() {
                self.navigate(path.clone());
            }
        });
        if !self.tree_expanded.contains(&path) {
            return;
        }
        match self.folder_tree.get(&path).cloned() {
            Some(Ok(children)) => {
                for child in children {
                    self.folder_tree_entry(ui, child, depth + 1);
                }
            }
            Some(Err(error)) => {
                ui.small(format!("Cannot list: {}", shorten(&error, 60)));
                if ui.small_button("Retry folder").clicked() {
                    self.folder_tree.request(path, true);
                }
            }
            None if self.folder_tree.is_pending(&path) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.small("Loading folders…");
                });
            }
            None => self.folder_tree.request(path, false),
        }
    }

    fn sidebar_tasks(&mut self, ui: &mut egui::Ui) {
        if self.current().remote_uri.is_some() {
            ui.label("Network folder (read-only)");
            return;
        }
        let selection = self.current().selected.len();
        if self.theme.shell_kind() == ShellKind::Luna {
            use shell_components::{LunaLinkIcon as Icon, luna_link};
            if luna_link(ui, "Make a new folder", true, Icon::Folder) {
                self.file_command(FileCommand::NewFolder);
            }
            if luna_link(ui, "Copy selected items", selection > 0, Icon::File) {
                self.file_command(FileCommand::Copy);
            }
            if luna_link(ui, "Move selected items", selection > 0, Icon::Folder) {
                self.file_command(FileCommand::Cut);
            }
            if luna_link(ui, "Paste items here", true, Icon::Folder) {
                self.file_command(FileCommand::Paste);
            }
            if luna_link(ui, "Rename this item", selection > 0, Icon::File) {
                self.file_command(FileCommand::Rename);
            }
            if luna_link(ui, "Move to Trash", selection > 0, Icon::Trash) {
                self.file_command(FileCommand::Trash);
            }
            if luna_link(ui, "View properties", selection == 1, Icon::File) {
                self.file_command(FileCommand::Properties);
            }
            return;
        }
        ui.add_space(8.0);
        if ui.button("New folder").clicked() {
            self.file_command(FileCommand::NewFolder);
        }
        if ui
            .add_enabled(selection > 0, egui::Button::new("Copy selected"))
            .clicked()
        {
            self.file_command(FileCommand::Copy);
        }
        if ui
            .add_enabled(selection > 0, egui::Button::new("Cut selected"))
            .clicked()
        {
            self.file_command(FileCommand::Cut);
        }
        if ui.button("Paste here").clicked() {
            self.file_command(FileCommand::Paste);
        }
        if ui
            .add_enabled(selection > 0, egui::Button::new("Rename"))
            .clicked()
        {
            self.file_command(FileCommand::Rename);
        }
        if ui
            .add_enabled(selection > 0, egui::Button::new(i18n::tr("Move to Trash")))
            .clicked()
        {
            self.file_command(FileCommand::Trash);
        }
        if ui
            .add_enabled(selection == 1, egui::Button::new(i18n::tr("Properties")))
            .clicked()
        {
            self.file_command(FileCommand::Properties);
        }
    }

    fn preview_panel(&mut self, ui: &mut egui::Ui) {
        if self.preview_quick_look {
            return;
        }
        let Some(path) = self.preview_path.clone() else {
            return;
        };
        let theme = self.theme.clone();
        let preview_id = egui::IdSalt::new(("preview", theme.id.as_str()));
        let panel = match theme.preview_position() {
            SidebarPosition::Left => egui::Panel::left(preview_id),
            SidebarPosition::Right => egui::Panel::right(preview_id),
        };
        panel
            .resizable(true)
            .default_size(theme.preview_width())
            .min_size(210.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(shorten(
                        &path.file_name().unwrap_or_default().to_string_lossy(),
                        27,
                    ));
                    if ui
                        .small_button("×")
                        .on_hover_text("Close preview")
                        .clicked()
                    {
                        self.preview_path = None;
                        self.preview_content = None;
                    }
                });
                ui.separator();
                if self.preview_loading {
                    ui.add(egui::Spinner::new());
                    ui.label("Loading preview…");
                } else if let Some(content) = &self.preview_content {
                    Self::preview_body(ui, content);
                }
                ui.separator();
                if ui.button(i18n::tr("Properties")).clicked() {
                    self.open_properties(path.clone());
                }
                if ui.button("Open").clicked() {
                    if self
                        .current()
                        .entries
                        .iter()
                        .any(|entry| entry.path == path && entry.is_dir)
                    {
                        self.navigate(path.clone());
                        self.preview_path = None;
                    } else {
                        launch::open_default(
                            path.clone(),
                            path.file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                            self.launch_sender.clone(),
                        );
                    }
                }
                if ui
                    .add_enabled(
                        self.current()
                            .entries
                            .iter()
                            .any(|entry| entry.path == path && !entry.is_dir),
                        egui::Button::new("Open With…"),
                    )
                    .clicked()
                {
                    self.choose_open_with_path(path.clone());
                }
            });
    }

    fn preview_body(ui: &mut egui::Ui, content: &PreviewContent) {
        match content {
            PreviewContent::Image(texture) => {
                let size = texture.size_vec2();
                let scale = ((ui.available_width() - 8.0) / size.x)
                    .min((ui.available_height() - 12.0) / size.y)
                    .clamp(0.1, 1.0);
                ui.add(egui::Image::new((texture.id(), size)).fit_to_exact_size(size * scale));
            }
            PreviewContent::Text(contents) => {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(egui::RichText::new(contents).monospace());
                });
            }
            PreviewContent::Info(contents) => {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(contents);
                });
            }
        }
    }

    fn quick_look_window(&mut self, context: &egui::Context) {
        if !self.preview_quick_look {
            return;
        }
        let Some(path) = self.preview_path.clone() else {
            self.preview_quick_look = false;
            return;
        };
        let mut open = true;
        egui::Window::new(format!(
            "Quick Look · {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ))
        .open(&mut open)
        .default_size([700.0, 500.0])
        .min_size([280.0, 170.0])
        .resizable(true)
        .show(context, |ui| {
            if self.preview_loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading preview…");
                });
            } else if let Some(content) = &self.preview_content {
                Self::preview_body(ui, content);
            }
            ui.separator();
            ui.label(egui::RichText::new("Space or Esc to close · read-only preview").small());
        });
        if !open {
            self.preview_quick_look = false;
            self.preview_path = None;
            self.preview_content = None;
        }
    }

    fn main_panel(&mut self, ui: &mut egui::Ui) {
        if self.discovery_open
            && let Some(page) = network_page::style(self.theme.shell_kind())
        {
            self.network_page(ui, &page);
            return;
        }
        if self.current().remote_uri.is_some() {
            self.remote_panel(ui);
            return;
        }
        let theme = self.theme.clone();
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.panel())
                    .inner_margin(egui::Margin::same(if matches!(theme.shell_kind(), ShellKind::Luna | ShellKind::Aero | ShellKind::Ribbon | ShellKind::Aqua | ShellKind::Finder | ShellKind::Chromeos | ShellKind::Classic) { 5 } else { 14 })),
            )
            .show(ui, |ui| {
                // The XP shell starts with the folder view, not two rows of
                // modern commands. Advanced tools remain available via Tools
                // -> Show RiceField tools, without losing any functionality.
                let show_toolbox = if let Some(open) = self.native_toolbox() {
                    open
                } else if theme.shell_kind() == ShellKind::Chromeos {
                    self.chromeos_advanced_open
                } else if theme.shell_kind() == ShellKind::Classic {
                    self.classic98_advanced_open
                } else if theme.shell_kind() == ShellKind::Finder {
                    self.finder_advanced_open
                } else if theme.shell_kind() == ShellKind::Aqua {
                    self.aqua_advanced_open
                } else if theme.shell_kind() == ShellKind::Ribbon {
                    self.win10_advanced_open
                } else if theme.shell_kind() == ShellKind::Aero {
                    self.aero_advanced_open
                } else {
                    theme.shell_kind() != ShellKind::Luna
                    || shell_components::luna_panel_open(
                        ui.ctx(),
                        shell_components::LunaPanel::Advanced,
                    )
                };
                if show_toolbox {
                ui.horizontal_wrapped(|ui| {
                    let title = self
                        .current()
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Computer".into());
                    ui.label(egui::RichText::new(title).size(20.0).strong());
                    ui.add_space(8.0);
                    let count = self.current().visible.len();
                    ui.label(
                        egui::RichText::new(format!("{count} items")).color(theme.palette.muted()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("Preview")
                            .on_hover_text("Preview selected item (Space)")
                            .clicked()
                            && let Some(path) = self.selected_paths().first()
                        {
                            self.open_preview(path.clone());
                        }
                        if ui
                            .add(egui::Button::new("Split").selected(self.split_indices().is_some()))
                            .on_hover_text("Toggle two-folder split view (F3)")
                            .clicked()
                        {
                            self.toggle_split_view();
                        }
                        if ui
                            .small_button("Places")
                            .on_hover_text("Toggle sidebar")
                            .clicked()
                        {
                            self.config.show_sidebar = !self.config.show_sidebar;
                            self.dirty_config = true;
                        }
                        if ui
                            .add(egui::Button::new("Grid").selected(self.config.view == "grid"))
                            .on_hover_text("Icon view")
                            .clicked()
                        {
                            self.config.view = "grid".into();
                            self.dirty_config = true;
                        }
                        if ui
                            .add(egui::Button::new("List").selected(self.config.view == "list"))
                            .on_hover_text("List view")
                            .clicked()
                        {
                            self.config.view = "list".into();
                            self.dirty_config = true;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.menu_button("New", |ui| {
                        ui.set_min_width(175.0);
                        if ui.button("New folder  Ctrl+N").clicked() {
                            self.dialog = Some(Dialog::Name {
                                mode: NameMode::Folder(self.current().path.clone()),
                                value: String::new(),
                            });
                            ui.close();
                        }
                        if ui.button("Empty file").clicked() {
                            self.dialog = Some(Dialog::Name {
                                mode: NameMode::File(self.current().path.clone()),
                                value: String::new(),
                            });
                            ui.close();
                        }
                    });
                    ui.menu_button("Actions", |ui| {
                        ui.set_min_width(245.0);
                        let has_selection = !self.current().selected.is_empty();
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Copy  Ctrl+C"))
                            .clicked()
                        {
                            self.copy_selection(false);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                has_selection,
                                egui::Button::new("Copy path  Ctrl+Shift+C"),
                            )
                            .clicked()
                        {
                            self.copy_selected_paths(ui.ctx());
                            ui.close();
                        }
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Cut  Ctrl+X"))
                            .clicked()
                        {
                            self.copy_selection(true);
                            ui.close();
                        }
                        if ui.button("Paste  Ctrl+V").clicked() {
                            self.paste();
                            ui.close();
                        }
                        if ui.button("Paste with options…").clicked() {
                            self.paste_with_options();
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Rename  F2"))
                            .clicked()
                        {
                            self.rename_selected();
                            ui.close();
                        }
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Duplicate  Ctrl+D"))
                            .clicked()
                        {
                            self.run_action(Action::Copy {
                                sources: self.selected_paths(),
                                destination: self.current().path.clone(),
                                conflict: ConflictPolicy::KeepBoth,
                            });
                            ui.close();
                        }
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Move to Trash  Delete"))
                            .clicked()
                        {
                            self.ask_trash();
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                has_selection,
                                egui::Button::new("Delete permanently…  Shift+Delete"),
                            )
                            .clicked()
                        {
                            self.ask_delete();
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Select all  Ctrl+A").clicked() {
                            let selected: std::collections::BTreeSet<_> = self
                                .current()
                                .visible
                                .iter()
                                .map(|&index| self.current().entries[index].path.clone())
                                .collect();
                            self.current_mut().selected = selected;
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.current().selected.len() == 1,
                                egui::Button::new("Properties  Alt+Enter"),
                            )
                            .clicked()
                        {
                            if let Some(path) = self.selected_paths().first() {
                                self.open_properties(path.clone());
                            }
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.current().remote_uri.is_none()
                                    && self.current().selected.len() == 1,
                                egui::Button::new("Open With…"),
                            )
                            .clicked()
                        {
                            self.choose_open_with();
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.current().remote_uri.is_none(),
                                egui::Button::new("Invert selection  Ctrl+I"),
                            )
                            .clicked()
                        {
                            self.invert_selection();
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.current().remote_uri.is_none(),
                                egui::Button::new("Select by pattern…  Ctrl+S"),
                            )
                            .clicked()
                        {
                            self.dialog = Some(Dialog::SelectPattern {
                                pattern: "*".to_owned(),
                            });
                            ui.close();
                        }
                        ui.separator();
                        if ui.button(i18n::tr("Open Trash…")).clicked() {
                            self.open_trash_browser();
                            ui.close();
                        }
                        if ui
                            .button(i18n::tr("Configure Custom Actions…"))
                            .clicked()
                        {
                            self.open_custom_actions();
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.current().remote_uri.is_none()
                                    && self.current().visible.len() >= 2,
                                egui::Button::new("Find duplicate candidates in view…"),
                            )
                            .on_hover_text("Read-only SHA-256 comparison of visible local files; bounded and cancellable, never auto-deletes")
                            .clicked()
                        {
                            self.find_duplicates_in_view();
                            ui.close();
                        }
                    });
                    ui.menu_button("Archive", |ui| {
                        ui.set_min_width(225.0);
                        let local = self.current().remote_uri.is_none();
                        let paths = self.selected_paths();
                        let browsable =
                            local && paths.len() == 1 && archive::Format::is_archive(&paths[0]);
                        if ui
                            .add_enabled(browsable, egui::Button::new("Browse / extract archive…"))
                            .clicked()
                        {
                            self.open_archive_browse(paths[0].clone());
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                local && !paths.is_empty(),
                                egui::Button::new("Compress selected…"),
                            )
                            .clicked()
                        {
                            self.open_archive_create();
                            ui.close();
                        }
                        ui.small("Local archives only · bounded extraction · no overwrite");
                    });
                    ui.menu_button("Session", |ui| {
                        ui.set_min_width(280.0);
                        if ui.button("Open this folder in a new window  Ctrl+Shift+N").clicked() {
                            self.spawn_window();
                            ui.close();
                        }
                        if ui.button("Toggle split view  F3").clicked() {
                            self.toggle_split_view();
                            ui.close();
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label("View:");
                            for (id, label) in [
                                ("list", "List"),
                                ("compact", "Compact"),
                                ("grid", "Icons"),
                            ] {
                                if ui
                                    .selectable_label(self.config.view == id, label)
                                    .clicked()
                                {
                                    self.config.view = id.to_owned();
                                    self.save_current_folder_view();
                                    self.dirty_config = true;
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(format!(
                                "Zoom ({}%):",
                                (self.config.clamped_zoom() * 100.0).round() as u32
                            ));
                            if ui.small_button("-").clicked() {
                                self.adjust_zoom(-0.1);
                            }
                            if ui.small_button("100%").clicked() {
                                self.reset_zoom();
                            }
                            if ui.small_button("+").clicked() {
                                self.adjust_zoom(0.1);
                            }
                        });
                        if ui
                            .checkbox(
                                &mut self.config.single_click_open,
                                i18n::tr("Single-click to open items"),
                            )
                            .changed()
                        {
                            self.dirty_config = true;
                        }
                        if ui
                            .checkbox(
                                &mut self.config.remember_folder_view,
                                i18n::tr("Remember view & sort per folder"),
                            )
                            .changed()
                        {
                            if self.config.remember_folder_view {
                                self.save_current_folder_view();
                            } else {
                                self.config.folder_views.clear();
                            }
                            self.dirty_config = true;
                        }
                        ui.separator();
                        if ui
                            .checkbox(&mut self.config.restore_session, "Restore tabs on startup")
                            .changed()
                        {
                            self.remember_session();
                            self.dirty_config = true;
                        }
                        ui.small("Restores up to 32 tabs, bounded navigation and 16 closed tabs; no file operations.");
                        if ui
                            .add_enabled(
                                self.config.restore_session,
                                egui::Button::new("Save current tabs now"),
                            )
                            .clicked()
                        {
                            self.remember_session();
                            self.dirty_config = true;
                            self.status = Some(("Tab session saved".into(), false));
                            ui.close();
                        }
                    });
                    ui.separator();
                    ui.label(egui::RichText::new("Sort:").color(theme.palette.muted()));
                    let old_sort = self.config.sort_by.clone();
                    egui::ComboBox::from_id_salt("sort_by")
                        .selected_text(&self.config.sort_by)
                        .show_ui(ui, |ui| {
                            for option in ["name", "lexical", "type", "size", "modified"] {
                                ui.selectable_value(
                                    &mut self.config.sort_by,
                                    option.into(),
                                    option,
                                );
                            }
                        });
                    if old_sort != self.config.sort_by {
                        self.dirty_config = true;
                        for i in 0..self.tabs.len() {
                            self.rebuild_visible(i);
                        }
                    }
                    let active_filters = self.config.active_filter_count();
                    egui::containers::menu::MenuButton::new(
                        if active_filters == 0 {
                            "Filters".to_owned()
                        } else {
                            format!("Filters ({active_filters})")
                        },
                    )
                    .config(egui::containers::menu::MenuConfig::new().close_behavior(
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                    ))
                    .ui(ui, |ui| {
                            ui.set_min_width(245.0);
                            let old_filters = (
                                self.config.filter_kind.clone(),
                                self.config.filter_size.clone(),
                                self.config.filter_modified.clone(),
                                self.config.filter_name_glob.clone(),
                                self.config.filter_name_regex.clone(),
                                self.config.filter_min_size_mib,
                                self.config.filter_max_size_mib,
                                self.config.filter_newer_days,
                                self.config.filter_older_days,
                            );
                            ui.label("Type");
                            egui::ComboBox::from_id_salt("filter_kind")
                                .selected_text(
                                    file_view::FILTERS
                                        .iter()
                                        .find(|(key, _)| *key == self.config.filter_kind)
                                        .map_or("All items", |(_, label)| *label),
                                )
                                .show_ui(ui, |ui| {
                                    for &(key, label) in file_view::FILTERS {
                                        ui.selectable_value(
                                            &mut self.config.filter_kind,
                                            key.into(),
                                            label,
                                        );
                                    }
                                });
                            ui.label("Size · files only");
                            egui::ComboBox::from_id_salt("filter_size")
                                .selected_text(
                                    file_view::SIZE_FILTERS
                                        .iter()
                                        .find(|(key, _)| *key == self.config.filter_size)
                                        .map_or("Any size", |(_, label)| *label),
                                )
                                .show_ui(ui, |ui| {
                                    for &(key, label) in file_view::SIZE_FILTERS {
                                        ui.selectable_value(
                                            &mut self.config.filter_size,
                                            key.into(),
                                            label,
                                        );
                                    }
                                });
                            ui.label("Modified");
                            egui::ComboBox::from_id_salt("filter_modified")
                                .selected_text(
                                    file_view::MODIFIED_FILTERS
                                        .iter()
                                        .find(|(key, _)| *key == self.config.filter_modified)
                                        .map_or("Any date", |(_, label)| *label),
                                )
                                .show_ui(ui, |ui| {
                                    for &(key, label) in file_view::MODIFIED_FILTERS {
                                        ui.selectable_value(
                                            &mut self.config.filter_modified,
                                            key.into(),
                                            label,
                                        );
                                    }
                                });
                            ui.collapsing("Custom pattern and ranges", |ui| {
                                ui.label("Filename glob (* = any, ? = one character)");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.config.filter_name_glob)
                                        .char_limit(120)
                                        .desired_width(230.0)
                                        .hint_text("e.g. report-*.pdf"),
                                );
                                ui.label("Filename regex (optional, case insensitive)");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.config.filter_name_regex)
                                        .char_limit(120)
                                        .desired_width(230.0)
                                        .hint_text(r"e.g. ^report-\d+\.pdf$"),
                                );
                                if let Err(error) = file_view::filename_regex(&self.config.filter_name_regex) {
                                    ui.colored_label(ui.visuals().error_fg_color, error);
                                }
                                ui.horizontal(|ui| {
                                    let mut active = self.config.filter_min_size_mib.is_some();
                                    if ui.checkbox(&mut active, "Minimum MiB").changed() {
                                        self.config.filter_min_size_mib = active.then_some(0);
                                    }
                                    if let Some(limit) = self.config.filter_min_size_mib.as_mut() {
                                        ui.add(egui::DragValue::new(limit).range(0..=u64::MAX));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    let mut active = self.config.filter_max_size_mib.is_some();
                                    if ui.checkbox(&mut active, "Maximum MiB").changed() {
                                        self.config.filter_max_size_mib = active.then_some(100);
                                    }
                                    if let Some(limit) = self.config.filter_max_size_mib.as_mut() {
                                        ui.add(egui::DragValue::new(limit).range(0..=u64::MAX));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    let mut active = self.config.filter_newer_days.is_some();
                                    if ui.checkbox(&mut active, "Within past days").changed() {
                                        self.config.filter_newer_days = active.then_some(30);
                                    }
                                    if let Some(limit) = self.config.filter_newer_days.as_mut() {
                                        ui.add(egui::DragValue::new(limit).range(0..=365_000));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    let mut active = self.config.filter_older_days.is_some();
                                    if ui.checkbox(&mut active, "At least days old").changed() {
                                        self.config.filter_older_days = active.then_some(7);
                                    }
                                    if let Some(limit) = self.config.filter_older_days.as_mut() {
                                        ui.add(egui::DragValue::new(limit).range(0..=365_000));
                                    }
                                });
                                if self.config.filter_min_size_mib.zip(self.config.filter_max_size_mib)
                                    .is_some_and(|(min, max)| min > max)
                                    || self.config.filter_older_days.zip(self.config.filter_newer_days)
                                        .is_some_and(|(older, newer)| older > newer)
                                {
                                    ui.colored_label(egui::Color32::from_rgb(176, 72, 32), "Conflicting bounds: no files will match");
                                }
                            });
                            if active_filters > 0 && ui.button("Clear filters").clicked() {
                                self.config.clear_filters();
                            }
                            if old_filters != (
                                self.config.filter_kind.clone(),
                                self.config.filter_size.clone(),
                                self.config.filter_modified.clone(),
                                self.config.filter_name_glob.clone(),
                                self.config.filter_name_regex.clone(),
                                self.config.filter_min_size_mib,
                                self.config.filter_max_size_mib,
                                self.config.filter_newer_days,
                                self.config.filter_older_days,
                            ) {
                                self.dirty_config = true;
                                for index in 0..self.tabs.len() {
                                    self.rebuild_visible(index);
                                }
                            }
                        },
                    );
                    ui.menu_button("Saved searches", |ui| {
                        ui.set_min_width(240.0);
                        let current = self.current();
                        let can_save = current.remote_uri.is_none()
                            && !current.query.trim().is_empty()
                            && current.query.len() <= 120
                            && current.path.to_str().is_some();
                        if ui
                            .add_enabled(can_save, egui::Button::new("Save current local search"))
                            .on_hover_text("Explicitly save this folder, query and scope in your private local settings")
                            .clicked()
                        {
                            let tab = self.current();
                            let record = config::SavedSearch {
                                folder: tab.path.to_string_lossy().into_owned(),
                                query: tab.query.clone(),
                                subfolders: tab.recursive_search,
                                contents: tab.content_search,
                            };
                            if self.config.save_search(record) {
                                self.dirty_config = true;
                                self.status = Some(("Saved search to private preferences".into(), false));
                            } else {
                                self.status = Some(("Search is already saved or invalid".into(), false));
                            }
                            ui.close();
                        }
                        ui.separator();
                        let saved_searches = self.config.saved_searches();
                        if saved_searches.is_empty() {
                            ui.small("No saved searches yet");
                        }
                        for saved in saved_searches {
                            ui.horizontal(|ui| {
                                let label = format!(
                                    "{}  ·  {}{}",
                                    saved.query.chars().take(32).collect::<String>(),
                                    if saved.subfolders { "↳" } else { "·" },
                                    if saved.contents { " text" } else { " names" },
                                );
                                if ui
                                    .button(label)
                                    .on_hover_text(format!("{}\n{}", saved.query, saved.folder))
                                    .clicked()
                                {
                                    self.navigate(PathBuf::from(&saved.folder));
                                    let tab = self.current_mut();
                                    tab.query = saved.query.clone();
                                    tab.recursive_search = saved.subfolders;
                                    tab.content_search = saved.contents;
                                    self.scan(self.active);
                                    ui.close();
                                }
                                if ui.small_button(i18n::tr("Remove")).clicked() {
                                    self.config.saved_searches.retain(|entry| entry != &saved);
                                    self.dirty_config = true;
                                    ui.close();
                                }
                            });
                        }
                    });
                    if ui
                        .small_button(if self.config.descending {
                            "Desc"
                        } else {
                            "Asc"
                        })
                        .on_hover_text("Reverse sort")
                        .clicked()
                    {
                        self.config.descending = !self.config.descending;
                        self.dirty_config = true;
                        self.save_current_folder_view();
                        for i in 0..self.tabs.len() {
                            self.rebuild_visible(i);
                        }
                    }
                    ui.separator();
                    if ui
                        .add(egui::Button::new("Hidden").selected(self.config.show_hidden))
                        .on_hover_text("Toggle hidden files (Ctrl+H)")
                        .clicked()
                    {
                        self.toggle_hidden();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let name = self.theme.name.clone();
                        egui::ComboBox::from_id_salt("theme_selector")
                            .selected_text(name)
                            .show_ui(ui, |ui| {
                                for id in RELEASED_IDS {
                                    let profile = Theme::builtin(id).expect("bundled theme");
                                    if ui
                                        .selectable_label(self.theme.id == *id, profile.name)
                                        .clicked()
                                    {
                                        self.set_theme(ui.ctx(), id);
                                    }
                                }
                                ui.separator();
                                if ui.button("Customize theme…").clicked() {
                                    self.dialog = Some(Dialog::ThemeEditor(Box::new(ThemeEditor::new(
                                        &self.theme,
                                        self.theme_file.as_deref(),
                                    ))));
                                    ui.close();
                                }
                                if self.theme_file.is_some()
                                    && ui.button("Reload external TOML").clicked()
                                {
                                    self.reload_theme_file(ui.ctx(), true);
                                    ui.close();
                                }
                            });
                    });
                });
                ui.separator();
                }

                if let Some((left, right)) = self.split_indices() {
                    let pane_ids = [left, right];
                    ui.horizontal(|ui| {
                        let toggle = ui
                            .add(
                                egui::Button::new(i18n::tr("Compare panes"))
                                    .selected(self.split_compare),
                            )
                            .on_hover_text("Highlight files that exist only in one pane or differ in size (read-only)");
                        if toggle.clicked() {
                            self.split_compare = !self.split_compare;
                        }
                        if self.split_compare {
                            ui.small("Green: only in pane · Amber: size/type differs");
                        }
                    });
                    ui.columns(2, |columns| {
                        for (column, index) in columns.iter_mut().zip(pane_ids) {
                            let folder = self.tabs[index]
                                .path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "/".to_owned());
                            column.horizontal(|ui| {
                                if ui
                                    .add(egui::Button::new(if self.active == index {
                                        "Focused"
                                    } else {
                                        "Focus"
                                    }).selected(self.active == index))
                                    .on_hover_text("Make this folder the target for toolbar and keyboard actions")
                                    .clicked()
                                {
                                    self.tab_command(TabCommand::Activate(index));
                                }
                                ui.strong(shorten(&folder, 28));
                                if self.split_compare {
                                    let diff = self.pane_diff_map(index);
                                    let only = diff
                                        .values()
                                        .filter(|&&s| s == DiffStatus::OnlyHere)
                                        .count();
                                    let changed = diff
                                        .values()
                                        .filter(|&&s| s == DiffStatus::Different)
                                        .count();
                                    ui.small(format!("(+{only} / ≠{changed})"));
                                }
                            });
                            column.separator();
                            self.file_area(column, index);
                        }
                    });
                } else {
                    self.file_area(ui, self.active);
                }
            });
    }

    fn open_terminal_for(&mut self, folder: PathBuf) {
        self.status = Some(match launch_terminal_here(&folder) {
            Ok(program) => (format!("Opened {program} in {}", folder.display()), false),
            Err(error) => (format!("Cannot open terminal here: {error}"), true),
        });
    }

    /// The whitespace menu targets the pane that was clicked, not whichever
    /// tab happened to be active before the secondary click.
    fn blank_area_context_menu(&mut self, response: egui::Response, tab_index: usize) {
        if response.secondary_clicked() && self.active != tab_index {
            self.tab_command(TabCommand::Activate(tab_index));
        }
        if let Some(skin) = self.native_skin() {
            if response.secondary_clicked() {
                self.tabs[tab_index].selected.clear();
            }
            self.native_popup(&response, skin, |this, ui| this.native_blank_menu(ui, skin));
            return;
        }
        response.context_menu(|ui| {
            ui.set_min_width(205.0);
            let parent = self.tabs[tab_index].path.clone();
            if ui.button(i18n::tr("New folder")).clicked() {
                self.dialog = Some(Dialog::Name {
                    mode: NameMode::Folder(parent.clone()),
                    value: String::new(),
                });
                ui.close();
            }
            if ui.button(i18n::tr("New empty file")).clicked() {
                self.dialog = Some(Dialog::Name {
                    mode: NameMode::File(parent.clone()),
                    value: String::new(),
                });
                ui.close();
            }
            if !self.templates.is_empty() {
                let templates = self.templates.clone();
                ui.menu_button(i18n::tr("Create from template"), |ui| {
                    ui.set_min_width(165.0);
                    for (name, template_path) in templates {
                        if ui.button(&name).clicked() {
                            self.dialog = Some(Dialog::Name {
                                mode: NameMode::FromTemplate {
                                    parent: parent.clone(),
                                    template: template_path,
                                },
                                value: name,
                            });
                            ui.close();
                        }
                    }
                });
            }
            ui.separator();
            if ui.button("Paste  Ctrl+V").clicked() {
                self.paste();
                ui.close();
            }
            ui.separator();
            if ui.button("Open folder in new tab").clicked() {
                self.new_tab(parent.clone());
                ui.close();
            }
            if ui.button("Open folder in new window").clicked() {
                self.spawn_window_for(parent.clone());
                ui.close();
            }
            ui.separator();
            if ui.button("Open terminal here").clicked() {
                self.open_terminal_for(parent.clone());
                ui.close();
            }
            let bg_actions: Vec<CustomAction> = self
                .config
                .custom_actions
                .iter()
                .filter(|action| action.matches_background())
                .cloned()
                .collect();
            if !bg_actions.is_empty() {
                ui.separator();
                for custom in bg_actions {
                    let button = ui.button(&custom.name);
                    let response = if custom.description.is_empty() {
                        button
                    } else {
                        button.on_hover_text(&custom.description)
                    };
                    if response.clicked() {
                        self.status = Some(match custom.launch(&parent, &[]) {
                            Ok(()) => (format!("Started {}", custom.name), false),
                            Err(error) => (format!("Custom action failed: {error}"), true),
                        });
                        ui.close();
                    }
                }
            }
            if ui.button("Folder properties").clicked() {
                self.open_properties(parent);
                ui.close();
            }
        });
    }

    fn file_area(&mut self, ui: &mut egui::Ui, index: usize) {
        let theme = self.theme.clone();
        if self.drop_targets_active {
            self.drop_areas.push(DropArea {
                tab_id: self.tabs[index].id,
                destination: self.tabs[index].path.clone(),
                rect: ui.available_rect_before_wrap(),
                folder: false,
            });
        }
        if let Some(warning) = self.tabs[index].scan_warning.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(Color32::from_rgb(168, 101, 14), warning);
                if ui.button("Retry listing").clicked() {
                    self.scan(index);
                }
            });
        }
        if let Some(error) = self.tabs[index].error.as_ref() {
            ui.colored_label(
                Color32::from_rgb(177, 43, 37),
                format!("Cannot open folder: {error}"),
            );
            if ui.button("Retry").clicked() {
                self.scan(index);
            }
        } else if self.tabs[index].view_pending
            || (self.tabs[index].search_pending.is_some()
                && self.tabs[index].entries.len() >= BACKGROUND_VIEW_THRESHOLD)
        {
            ui.add(egui::Spinner::new());
            ui.label("Filtering and sorting folder…");
        } else if self.tabs[index].loading && self.tabs[index].entries.is_empty() {
            ui.add(egui::Spinner::new());
            ui.label("Loading folder…");
        } else if self.tabs[index].visible.is_empty() {
            // An empty folder has no file_listing() background to receive
            // secondary clicks. Register the same hit target for empty and
            // filtered-to-empty folders, without painting an overlay.
            let background = ui.interact(
                ui.available_rect_before_wrap(),
                ui.make_persistent_id(("file_selection_background", self.tabs[index].id)),
                egui::Sense::click(),
            );
            if let Some(skin) = self.native_skin() {
                let filtered =
                    !self.tabs[index].query.is_empty() || self.config.active_filter_count() > 0;
                self.native_empty(ui, skin, filtered);
                self.blank_area_context_menu(background, index);
                return;
            }
            ui.vertical_centered(|ui| {
                ui.add_space(64.0);
                let empty_text = if !self.tabs[index].query.is_empty()
                    || self.config.active_filter_count() > 0
                {
                    "No matching files"
                } else {
                    "This folder is empty"
                };
                ui.label(egui::RichText::new(empty_text).size(18.0));
                ui.label(
                    egui::RichText::new("Try another folder or clear the search.")
                        .color(theme.palette.muted()),
                );
                if self.config.active_filter_count() > 0 && ui.button("Clear filters").clicked() {
                    self.config.clear_filters();
                    self.dirty_config = true;
                    for tab in 0..self.tabs.len() {
                        self.rebuild_visible(tab);
                    }
                }
            });
            self.blank_area_context_menu(background, index);
        } else {
            self.file_listing(ui, index);
        }
    }

    fn remote_panel(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme.clone();
        let remote_write_safe = self.current().remote_uri.as_ref().is_some_and(|uri| {
            matches!(Location::parse(uri.clone().into()),
                Ok(Location::Remote(location)) if matches!(location.scheme,
                    crate::location::RemoteScheme::Dav | crate::location::RemoteScheme::Davs
                    | crate::location::RemoteScheme::Sftp | crate::location::RemoteScheme::Smb))
        });
        let title = match theme.shell_kind() {
            ShellKind::Classic => "Network Neighborhood",
            ShellKind::Luna => "My Network Places",
            ShellKind::Aero => "Network",
            ShellKind::Ribbon => "Network location",
            ShellKind::Aqua => "Connected world",
            ShellKind::Chromeos => "Network storage",
            ShellKind::Finder => "Shared",
            ShellKind::Modern => "Network files",
        };
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.panel())
                    .inner_margin(egui::Margin::same(14)),
            )
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(theme.palette.chrome())
                    .stroke(egui::Stroke::new(1.0, theme.palette.border()))
                    .corner_radius(theme.metrics.rounding)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.heading(title);
                            ui.label(
                                egui::RichText::new(if remote_write_safe {
                                    "READ-ONLY BROWSE · CONDITIONAL UPLOAD"
                                } else {
                                    "READ ONLY"
                                })
                                    .color(theme.palette.muted())
                                    .small(),
                            )
                        });
                        ui.label(
                            egui::RichText::new(
                                self.current().remote_uri.as_deref().unwrap_or_default(),
                            )
                            .monospace()
                            .color(theme.palette.text()),
                        );
                    });
                ui.add_space(5.0);
                let mut jump = None;
                let breadcrumbs = remote_breadcrumbs(
                    self.current().remote_uri.as_deref().unwrap_or_default(),
                );
                ui.horizontal_wrapped(|ui| {
                    for (index, (label, target)) in breadcrumbs.iter().enumerate() {
                        if index != 0 {
                            ui.label("›");
                        }
                        let active = index + 1 == breadcrumbs.len();
                        if ui
                            .add_enabled(!active, egui::Button::new(shorten(label, 24)))
                            .on_hover_text(target)
                            .clicked()
                        {
                            jump = Some(target.clone());
                        }
                    }
                });
                if let Some(uri) = jump {
                    self.navigate_remote(uri);
                    return;
                }
                if self.remote_download_busy {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        let mib = self.remote_download_bytes.load(Ordering::Relaxed) as f64
                            / (1024.0 * 1024.0);
                        ui.strong(format!("Downloading · {mib:.1} MiB received"));
                        ui.small("8 GiB maximum per transfer");
                        if ui.button("Cancel download").clicked() {
                            self.remote_download_cancel.store(true, Ordering::Relaxed);
                        }
                    });
                } else if !self.remote_download_queue.is_empty() {
                    ui.small(format!(
                        "{} downloads queued{} — expand Downloads & transfers to manage them",
                        self.remote_download_queue.len(),
                        if self.remote_download_queue_paused { " (paused)" } else { "" },
                    ));
                }
                if self.remote_upload_busy {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.strong("Verifying remote server and staging upload…");
                        if ui.button("Request cancellation").clicked() {
                            self.remote_upload_cancel.store(true, Ordering::Relaxed);
                        }
                        ui.small("An already-started publish cannot safely be cancelled.");
                    });
                }
                ui.collapsing(format!(
                    "Downloads & transfers{}",
                    if self.remote_download_queue.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", self.remote_download_queue.len())
                    }
                ), |ui| {
                ui.horizontal(|ui| {
                    ui.label("Download to:");
                    let edit = ui.add(egui::TextEdit::singleline(&mut self.remote_download_directory)
                        .desired_width((ui.available_width() - 20.0).max(160.0))
                        .hint_text("Absolute local directory"));
                    if edit.lost_focus()
                        && let Ok(directory) = remote_download::download_directory(&self.remote_download_directory)
                        && self.config.remote_download_directory.as_ref() != Some(&directory)
                    {
                        self.config.remote_download_directory = Some(directory);
                        self.dirty_config = true;
                    }
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.remote_staging_busy && !self.remote_download_busy,
                        egui::Button::new("Inspect interrupted downloads"))
                        .on_hover_text("Read-only scan for private staging folders left by an interrupted download")
                        .clicked() {
                        self.inspect_remote_staging();
                    }
                    if self.remote_staging_busy {
                        ui.spinner();
                        ui.small("Inspecting local download folder…");
                    }
                });
                let mut open_staging = None;
                if let Some((folder, result)) = &self.remote_staging_result
                    && folder.to_string_lossy() == self.remote_download_directory {
                    match result {
                        Ok(inspection) if inspection.directories.is_empty() => {
                            ui.small("No private RiceField download staging folders found.");
                        }
                        Ok(inspection) => {
                            ui.colored_label(Color32::YELLOW,
                                "Possible interrupted downloads (or downloads running in another RiceField instance). These are incomplete; nothing has been removed or resumed.");
                            egui::ScrollArea::vertical().max_height(155.0).show(ui, |ui| {
                                for path in &inspection.directories {
                                    ui.horizontal(|ui| {
                                        ui.small(path.file_name().unwrap_or_default().to_string_lossy());
                                        if ui.small_button("Inspect folder").clicked() {
                                            open_staging = Some(path.clone());
                                        }
                                    });
                                }
                            });
                            if inspection.truncated {
                                ui.small("More staging folders exist; only the first 64 are listed.");
                            }
                            ui.small("Inspect manually before deciding what to keep. RiceField never deletes crash remnants automatically.");
                        }
                        Err(error) => { ui.colored_label(Color32::YELLOW, format!("Cannot inspect downloads: {error}")); }
                    }
                }
                if let Some(path) = open_staging {
                    self.navigate(path);
                }
                if !self.remote_download_queue.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(format!("Waiting network downloads: {}", self.remote_download_queue.len()));
                        if self.remote_download_queue_paused {
                            ui.colored_label(Color32::YELLOW, "Queue paused");
                            if ui.button("Resume queue").clicked() {
                                self.remote_download_queue_paused = false;
                                self.start_next_remote_download();
                            }
                        } else if ui.button("Pause after current").clicked() {
                            self.remote_download_queue_paused = true;
                        }
                    });
                    let mut remove_index = None;
                    egui::ScrollArea::vertical().max_height(105.0).show(ui, |ui| {
                        for (index, job) in self.remote_download_queue.iter().enumerate() {
                            ui.horizontal_wrapped(|ui| {
                                ui.small(format!("{}. {}", index + 1, volume::display_remote_name(&job.encoded_name)));
                                if ui.small_button("Remove").clicked() {
                                    remove_index = Some(index);
                                }
                            });
                        }
                    });
                    if let Some(index) = remove_index {
                        self.remote_download_queue.remove(index);
                        if self.remote_download_queue.is_empty() {
                            self.remote_download_queue_paused = false;
                        }
                    }
                }
                });
                ui.horizontal(|ui| {
                    if ui.button("Parent").clicked() {
                        self.parent();
                    }
                    if ui.button("Refresh").clicked() {
                        self.scan(self.active);
                    }
                    if ui
                        .add_enabled(!self.volume_busy, egui::Button::new("Connect / Sign in"))
                        .clicked()
                    {
                        self.open_network_login(
                            self.current().remote_uri.clone().unwrap_or_default(),
                        );
                    }
                    let uri = self.current().remote_uri.clone().unwrap_or_default();
                    let saved = self.config.remote_favorites.contains(&uri);
                    if ui
                        .button(if saved {
                            "Remove favorite"
                        } else {
                            "Save favorite"
                        })
                        .clicked()
                    {
                        if saved {
                            self.config.remote_favorites.retain(|entry| entry != &uri);
                            self.dirty_config = true;
                        } else if uri.len() <= 2048 && self.config.remote_favorites.len() < 32 {
                            self.config.remote_favorites.push(uri);
                            self.dirty_config = true;
                        }
                    }
                    if ui.button("Back to local folder").clicked() {
                        self.navigate(self.current().path.clone());
                    }
                });
                ui.separator();
                self.current_mut().ensure_remote_visible();
                let mut visible = self.current().remote_visible.clone();
                let shown_count = visible.as_ref().map_or(self.current().remote_entries.len(), |indices| indices.len());
                let selected = self.current().remote_selected_uri.as_ref().and_then(|uri| {
                    let tab = self.current();
                    let index = tab.remote_entries.iter().position(|entry| &entry.uri == uri)?;
                    if visible.as_ref().is_none_or(|indices| indices.binary_search(&index).is_ok()) {
                        Some(tab.remote_entries[index].clone())
                    } else {
                        None
                    }
                });
                let mut selected_action = None;
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(remote_write_safe && !self.remote_upload_busy,
                        egui::Button::new("Upload file…"))
                        .on_hover_text(if remote_write_safe {
                            "Check server collision safety, then upload a pinned local file"
                        } else {
                            "This backend cannot guarantee an atomic no-replace publish yet"
                        }).clicked() {
                        self.open_remote_upload();
                    }
                    if ui.add_enabled(remote_write_safe, egui::Button::new("New folder…"))
                        .on_hover_text(if remote_write_safe {
                            "Create a new folder on this remote share"
                        } else {
                            "Remote folder creation is disabled on this backend (e.g. MTP)"
                        }).clicked()
                        && let Some(current_uri) = self.current().remote_uri.clone() {
                        self.dialog = Some(Dialog::RemoteName {
                            target_uri: current_uri,
                            rename: false,
                            value: String::new(),
                        });
                    }
                    if ui.add_enabled(selected.as_ref().is_some_and(|entry| entry.is_directory),
                        egui::Button::new("Open folder")).clicked() {
                        selected_action = selected.as_ref().map(|entry| (entry.uri.clone(), false));
                    }
                    if ui.add_enabled(selected.as_ref().is_some_and(|entry| entry.is_directory),
                        egui::Button::new("Open in new tab")).clicked() {
                        selected_action = selected.as_ref().map(|entry| (entry.uri.clone(), true));
                    }
                    if ui.add_enabled(selected.as_ref().is_some_and(|entry| entry.is_regular_file),
                        egui::Button::new("Preview")).clicked()
                        && let Some(entry) = &selected {
                        self.start_remote_preview(entry.uri.clone());
                    }
                    if ui.add_enabled(selected.as_ref().is_some_and(|entry| entry.is_directory || entry.is_regular_file),
                        egui::Button::new("Download selected")).clicked()
                        && let Some(entry) = &selected {
                        self.start_remote_download(entry.uri.clone(), entry.name.clone(), entry.is_directory);
                    }
                    ui.separator();
                    ui.small(format!("{} shown / {} total · {}",
                        shown_count, self.current().remote_entries.len(),
                        if selected.is_some() { "1 selected" } else { "Select a row for actions" }));
                });
                if let Some((uri, new_tab)) = selected_action {
                    if new_tab { self.new_remote_tab(uri); } else { self.navigate_remote(uri); }
                    return;
                }
                if self.current().loading {
                    ui.spinner();
                    ui.label("Loading network directory…");
                } else if let Some(error) = &self.current().error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                    if ui.button("Retry connection").clicked() {
                        self.scan(self.active);
                    }
                } else {
                    if let Some(warning) = &self.current().scan_warning {
                        ui.colored_label(Color32::YELLOW, warning);
                    }
                    if shown_count == 0 {
                        ui.vertical_centered(|ui| {
                            ui.add_space(40.0);
                            ui.heading(if self.current().query.is_empty() { "This network folder is empty" } else { "No matching filenames" });
                            if self.current().query.is_empty() {
                                ui.small("Navigate to another folder, or refresh the network listing.");
                            } else {
                                ui.small("Searches filenames, with optional bounded subfolder search.");
                                if ui.button("Clear search").clicked() {
                                    self.current_mut().query.clear();
                                    self.scan(self.active);
                                }
                            }
                        });
                    } else {
                    let current_sort = self.current().remote_sort;
                    let descending = self.current().remote_sort_descending;
                    if let Some(sort) = remote_sort_header(ui, &theme, current_sort, descending) {
                        let tab = self.current_mut();
                        if tab.remote_sort == sort {
                            tab.remote_sort_descending = !tab.remote_sort_descending;
                        } else {
                            tab.remote_sort = sort;
                            tab.remote_sort_descending = false;
                        }
                        sort_remote_entries(&mut tab.remote_entries, tab.remote_sort, tab.remote_sort_descending);
                        tab.invalidate_remote_visible();
                        tab.ensure_remote_visible();
                        visible = tab.remote_visible.clone();
                    }
                    let mut open = None;
                    let mut open_new_tab = None;
                    let mut preview = None;
                    let mut download = None;
                    let mut rename_item = None;
                    let mut trash_item = None;
                    let mut choose = None;
                    let active_uri = self.current().remote_selected_uri.clone();
                    let entries = &self.current().remote_entries;
                    let list_height = if self.current().remote_preview_uri.is_some() {
                        (ui.available_height() * 0.45).max(120.0)
                    } else {
                        ui.available_height().max(120.0)
                    };
                    let row_height = theme.metrics.row_height.max(28.0);
                    egui::ScrollArea::vertical().max_height(list_height).show_rows(ui, row_height, shown_count, |ui, rows| {
                        for row in rows {
                            let index = visible.as_ref().map_or(row, |indices| indices[row]);
                            let entry = &entries[index];
                            let display_name = volume::display_remote_name_ref(&entry.name);
                            let response = shell_renderer::remote_row(
                                ui, &theme, shell_renderer::RemoteRowVisual {
                                    name: &display_name,
                                    is_directory: entry.is_directory,
                                    is_regular_file: entry.is_regular_file,
                                    reported_size: entry.reported_size,
                                    selected: active_uri.as_deref() == Some(entry.uri.as_str()),
                                }, row_height,
                            ).on_hover_text(&entry.uri);
                            if response.clicked() {
                                choose = Some(entry.uri.clone());
                            }
                            if response.double_clicked() {
                                if entry.is_directory { open = Some(entry.uri.clone()); }
                                else if entry.is_regular_file { preview = Some(entry.uri.clone()); }
                            }
                            response.context_menu(|ui| {
                                ui.set_min_width(185.0);
                                if entry.is_directory && ui.button("Open folder").clicked() {
                                    open = Some(entry.uri.clone());
                                    ui.close();
                                }
                                if entry.is_directory && ui.button("Open in new tab").clicked() {
                                    open_new_tab = Some(entry.uri.clone());
                                    ui.close();
                                }
                                if entry.is_regular_file && ui.button("Preview file").clicked() {
                                    preview = Some(entry.uri.clone());
                                    ui.close();
                                }
                                if (entry.is_directory || entry.is_regular_file) && ui.button("Download to local folder").clicked() {
                                    download = Some((entry.uri.clone(), entry.name.clone(), entry.is_directory));
                                    ui.close();
                                }
                                if remote_write_safe && (entry.is_directory || entry.is_regular_file) {
                                    ui.separator();
                                    if ui.button(i18n::tr("Rename…")).clicked() {
                                        rename_item = Some((entry.uri.clone(), display_name.to_string()));
                                        ui.close();
                                    }
                                    if ui.button(i18n::tr("Move to Trash…")).clicked() {
                                        trash_item = Some((entry.uri.clone(), display_name.to_string()));
                                        ui.close();
                                    }
                                }
                            });
                        }
                    });
                    if let Some(uri) = choose {
                        self.current_mut().remote_selected_uri = Some(uri);
                    }
                    if let Some(uri) = open_new_tab {
                        self.new_remote_tab(uri);
                    } else if let Some(uri) = open {
                        self.navigate_remote(uri);
                    } else if let Some(uri) = preview {
                        self.start_remote_preview(uri);
                    }
                    if let Some((uri, name, is_directory)) = download {
                        self.start_remote_download(uri, name, is_directory);
                    }
                    if let Some((uri, current_name)) = rename_item {
                        self.dialog = Some(Dialog::RemoteName {
                            target_uri: uri,
                            rename: true,
                            value: current_name,
                        });
                    } else if let Some((uri, label)) = trash_item {
                        self.dialog = Some(Dialog::RemoteTrash { uri, label });
                    }
                    }
                }
                if let Some(uri) = self.current().remote_preview_uri.clone() {
                    ui.separator();
                    let mut close = false;
                    ui.horizontal(|ui| {
                        ui.strong("Read-only network preview (32 KiB prefix)");
                        close = ui.small_button("Close preview").clicked();
                    });
                    if close {
                        self.current_mut().clear_remote_preview();
                    } else {
                        ui.small(uri);
                        match &self.current().remote_preview_result {
                            None => {
                                ui.spinner();
                                ui.label("Reading remote file…");
                            }
                            Some(Err(error)) => {
                                ui.colored_label(Color32::LIGHT_RED, error);
                            }
                            Some(Ok(content)) if content.is_empty() => {
                                ui.label("The remote file is empty.");
                            }
                            Some(Ok(content)) => {
                                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                                    ui.monospace(content);
                                });
                            }
                        }
                    }
                }
            });
    }

    fn file_listing(&mut self, ui: &mut egui::Ui, tab_index: usize) {
        let zoom = self.config.clamped_zoom();
        let grid = self.config.view == "grid";
        let compact = self.config.view == "compact";
        let width = ui.available_width();
        let tile = (self.theme.metrics.tile_width * zoom).clamp(72.0, 260.0);
        let compact_width = (220.0 * zoom).clamp(150.0, 400.0);
        let columns = if grid {
            ((width / (tile + 8.0)).floor() as usize).max(1)
        } else if compact {
            ((width / (compact_width + 8.0)).floor() as usize).max(1)
        } else {
            1
        };
        let skin = self.native_skin();
        let cells = skin.map(|skin| native::cells(skin, &self.config.view, zoom, width));
        let columns = cells.map_or(columns, |cells| cells.columns);
        let visible = self.tabs[tab_index].visible.len();
        let row_height = if let Some(cells) = cells {
            cells.height
        } else if grid {
            (98.0 * zoom).clamp(64.0, 196.0)
        } else if compact {
            (self.theme.metrics.row_height * zoom).clamp(20.0, 56.0)
        } else {
            (self.theme.metrics.row_height * zoom).clamp(20.0, 64.0)
        };
        if tab_index == self.active {
            self.last_grid_columns = columns;
        }
        let rows = visible.div_ceil(columns);
        if cells.map_or(!grid && !compact, |cells| cells.header) {
            let change_sort = if let (Some(skin), Some(cells)) = (skin, cells) {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.native_header(ui, skin, cells.pad)
            } else {
                shell_renderer::sort_header(
                    ui,
                    &self.theme,
                    &self.config.sort_by,
                    self.config.descending,
                )
            };
            if let Some(sort) = change_sort {
                if self.config.sort_by == sort {
                    self.config.descending = !self.config.descending;
                } else {
                    self.config.sort_by = sort.into();
                    self.config.descending = false;
                }
                self.dirty_config = true;
                self.save_current_folder_view();
                for index in 0..self.tabs.len() {
                    self.rebuild_visible(index);
                }
            }
            if cells.is_none() {
                ui.separator();
            }
        }
        if let Some(cells) = cells {
            ui.spacing_mut().item_spacing = cells.gap;
        }
        let tab_id = self.tabs[tab_index].id;
        let scan_generation = self.tabs[tab_index].generation;
        let scroll_target = self.tabs[tab_index].scroll_to_selected.take();
        // Keep the immutable directory snapshot alive for the whole frame.
        // Borrow visible entries from it instead of cloning every name/path
        // every time rows are painted (particularly costly while scrolling).
        let entries = Arc::clone(&self.tabs[tab_index].entries);
        if self
            .marquee
            .as_ref()
            .is_some_and(|drag| drag.tab_id == tab_id && drag.scan_generation != scan_generation)
        {
            self.marquee = None;
        }

        // Register the background BEFORE file cells: cells retain ownership
        // of clicks and native file drags, while empty space starts a rubber
        // band. No new widget is drawn over the actual file interactions.
        let background = ui.interact(
            ui.available_rect_before_wrap(),
            ui.make_persistent_id(("file_selection_background", tab_id)),
            egui::Sense::click_and_drag(),
        );
        let primary = egui::PointerButton::Primary;
        if background.drag_started_by(primary) {
            if self.active != tab_index {
                self.tab_command(TabCommand::Activate(tab_index));
            }
            let origin = ui.input(|input| input.pointer.press_origin());
            if let Some(origin) = origin {
                let additive = ui.input(|input| input.modifiers.command);
                self.marquee = Some(MarqueeSelection::begin(
                    &mut self.tabs[tab_index],
                    origin,
                    additive,
                ));
            }
        } else if background.clicked_by(primary) {
            if self.active != tab_index {
                self.tab_command(TabCommand::Activate(tab_index));
            }
            if !ui.input(|input| input.modifiers.command || input.modifiers.shift) {
                self.tabs[tab_index].selected.clear();
                self.tabs[tab_index].last_selected = None;
            }
        }
        // Keep only visible geometry here; the active rectangle may begin on
        // a file row midway through this pass. Resolve hits AFTER all cells.
        let mut rendered_rows = Vec::new();
        let mut scroll_area = egui::ScrollArea::vertical()
            .id_salt(("file_scroller", self.tabs[tab_index].id))
            .auto_shrink([false, false]);
        if let Some(target_idx) = scroll_target {
            let target_row = target_idx / columns;
            let row_stride = row_height + ui.spacing().item_spacing.y;
            scroll_area = scroll_area.vertical_scroll_offset(
                (target_row as f32 * row_stride - row_stride * 2.0).max(0.0),
            );
        }
        let cell_width = if let Some(cells) = cells {
            cells.width
        } else if grid {
            tile
        } else if compact {
            compact_width
        } else {
            width
        };
        let diff_map = self.pane_diff_map(tab_index);
        let output = scroll_area.show_rows(ui, row_height, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    if let Some(cells) = cells {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(cells.pad);
                        ui.spacing_mut().item_spacing.x = cells.gap.x;
                    } else {
                        ui.spacing_mut().item_spacing.x = 8.0;
                    }
                    for col in 0..columns {
                        let visible_index = row * columns + col;
                        let entry = self.tabs[tab_index]
                            .visible
                            .get(visible_index)
                            .and_then(|index| entries.get(*index));
                        if let Some(entry) = entry {
                            let diff = diff_map.get(entry.name().as_ref()).copied();
                            let rect = self.file_item(
                                ui,
                                entry,
                                visible_index,
                                tab_index,
                                FileCellLayout {
                                    width: cell_width,
                                    height: row_height,
                                    grid: cells.map_or(grid, |cells| !cells.header),
                                    row_index: visible_index,
                                    diff,
                                },
                            );
                            rendered_rows.push((rect, visible_index));
                        }
                    }
                });
            }
        });
        if let Some(drag) = self
            .marquee
            .as_mut()
            .filter(|drag| drag.tab_id == tab_id && drag.scan_generation == scan_generation)
        {
            if let Some(pointer) = ui.input(|input| input.pointer.latest_pos()) {
                drag.pointer = pointer;
            }
            let rectangle = drag.rect();
            let hits = rendered_rows
                .into_iter()
                .filter(|(rect, _)| {
                    rectangle.intersects(*rect) && rect.intersects(output.inner_rect)
                })
                .filter_map(|(_, visible_index)| {
                    let entry_index = *self.tabs[tab_index].visible.get(visible_index)?;
                    Some(self.tabs[tab_index].entries.get(entry_index)?.path.clone())
                })
                .collect();
            drag.apply(&mut self.tabs[tab_index], hits);
            if drag.rect().intersects(output.inner_rect) {
                let selection = drag.rect().intersect(output.inner_rect);
                let base = self.theme.palette.selection();
                let painter = ui.painter().with_clip_rect(output.inner_rect);
                painter.rect_filled(
                    selection,
                    0.0,
                    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 36),
                );
                painter.rect_stroke(
                    selection,
                    0.0,
                    egui::Stroke::new(1.0, base),
                    egui::StrokeKind::Inside,
                );
            }
        }
        if !ui.input(|input| input.pointer.primary_down()) {
            self.marquee = None;
        }
        // Register the menu after file cells so their own context menus retain
        // priority; the background response covers only unoccupied space.
        self.blank_area_context_menu(background, tab_index);
    }

    fn file_item(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        index: usize,
        tab_index: usize,
        item: FileCellLayout,
    ) -> Rect {
        let selected = self.tabs[tab_index].selected.contains(&entry.path);
        let skin = self.native_skin();
        let pictures = match skin {
            Some(_) => matches!(self.config.view.as_str(), "grid" | "tiles"),
            None => item.grid,
        };
        let thumbnail = if pictures {
            self.thumbnails.request(entry)
        } else {
            None
        };
        let (rect, response) = match skin {
            Some(skin) => self.native_cell(ui, entry, skin, selected, item, thumbnail),
            None => shell_renderer::file_cell(ui, entry, &self.theme, selected, item, thumbnail),
        };
        let is_renaming = (!item.grid || skin.is_some())
            && tab_index == self.active
            && self
                .inline_rename
                .as_ref()
                .is_some_and(|(target, _, _)| target == &entry.path);
        if is_renaming {
            let name_rect = match skin {
                Some(skin) => self.native_rename_rect(skin, rect),
                None => inline_rename_rect(rect, &self.theme, self.config.view == "compact"),
            };
            ui.painter()
                .rect_filled(name_rect, 2.0, self.theme.palette.panel());
            let edit_id =
                ui.make_persistent_id(("inline_rename", self.tabs[tab_index].id, &entry.path));
            let mut commit_action = None;
            let mut clear_rename = false;
            if let Some((target_path, draft, needs_focus)) = self.inline_rename.as_mut() {
                let target_clone = target_path.clone();
                let just_focused = *needs_focus;
                let mut output = None;
                ui.scope_builder(egui::UiBuilder::new().max_rect(name_rect), |ui| {
                    output = Some(
                        egui::TextEdit::singleline(draft)
                            .id(edit_id)
                            .desired_width(name_rect.width())
                            .show(ui),
                    );
                });
                if let Some(mut output) = output {
                    if *needs_focus {
                        output.response.request_focus();
                        let stem_chars = inline_rename_selection_chars(draft, entry.is_dir);
                        output
                            .state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(stem_chars),
                            )));
                        output.state.store(ui.ctx(), output.response.id);
                        *needs_focus = false;
                    }
                    if !just_focused {
                        let enter_pressed = ui.input(|input| input.key_pressed(Key::Enter));
                        let escape_pressed = ui.input(|input| input.key_pressed(Key::Escape));
                        if enter_pressed {
                            let trimmed = draft.trim().to_owned();
                            if !trimmed.is_empty() && trimmed != entry.name().as_ref() {
                                commit_action = Some(Action::Rename {
                                    source: target_clone,
                                    name: trimmed,
                                });
                            }
                            clear_rename = true;
                        } else if escape_pressed || output.response.lost_focus() {
                            clear_rename = true;
                        }
                    }
                }
            }
            if clear_rename {
                self.inline_rename = None;
            }
            if let Some(action) = commit_action {
                self.run_action(action);
            }
        }
        if self.drop_targets_active && entry.is_dir {
            self.drop_areas.push(DropArea {
                tab_id: self.tabs[tab_index].id,
                destination: entry.path.clone(),
                rect,
                folder: true,
            });
        }
        if !is_renaming {
            if response.drag_started()
                && let Some(origin) = ui.input(|input| input.pointer.press_origin())
                && marquee_from_list_whitespace(item, rect, origin)
            {
                if self.active != tab_index {
                    self.tab_command(TabCommand::Activate(tab_index));
                }
                let additive = ui.input(|input| input.modifiers.command);
                self.marquee = Some(MarqueeSelection::begin(
                    &mut self.tabs[tab_index],
                    origin,
                    additive,
                ));
            } else if response.drag_started() {
                self.marquee = None;
                if self.active != tab_index {
                    self.tab_command(TabCommand::Activate(tab_index));
                }
                if !selected {
                    self.select_entry(entry, index, Modifiers::default());
                }
                self.drag_files = Some(DragFiles {
                    source_tab: self.tabs[tab_index].id,
                    paths: self.selected_paths(),
                });
            }
            let double = response.double_clicked();
            let clicked = response.clicked();
            let middle = response.middle_clicked();
            if (clicked || double || middle || response.secondary_clicked())
                && self.active != tab_index
            {
                self.tab_command(TabCommand::Activate(tab_index));
            }
            if middle && entry.is_dir {
                self.new_tab(entry.path.clone());
            } else if clicked || double {
                let modifiers = ui.input(|input| input.modifiers);
                self.select_entry(entry, index, modifiers);
                if double
                    || (self.config.single_click_open
                        && clicked
                        && !modifiers.command
                        && !modifiers.shift
                        && !modifiers.alt)
                {
                    self.activate(entry);
                }
            }
        }
        if let Some(skin) = self.native_skin() {
            self.native_popup(&response, skin, |this, ui| {
                this.native_entry_menu(ui, skin, entry, index);
            });
            return rect;
        }
        response.context_menu(|ui| {
            ui.set_min_width(210.0);
            if ui.button("Open").clicked() {
                self.activate(entry);
                ui.close();
            }
            if !entry.is_dir && ui.button("Open With…").clicked() {
                self.choose_open_with_path(entry.path.clone());
                ui.close();
            }
            if !entry.is_dir
                && self.current().remote_uri.is_none()
                && archive::Format::is_archive(&entry.path)
            {
                if ui.button(i18n::tr("Extract here")).clicked() {
                    self.extract_archive_here(entry.path.clone());
                    ui.close();
                }
                if ui.button("Browse / extract archive…").clicked() {
                    self.open_archive_browse(entry.path.clone());
                    ui.close();
                }
            }
            if ui.button("Preview").clicked() {
                self.open_preview(entry.path.clone());
                ui.close();
            }
            if entry.is_symlink && ui.button(i18n::tr("Open link target")).clicked() {
                match fs::read_link(&entry.path) {
                    Ok(raw_target) => {
                        let resolved = if raw_target.is_absolute() {
                            raw_target
                        } else {
                            entry
                                .path
                                .parent()
                                .map(|parent| parent.join(&raw_target))
                                .unwrap_or(raw_target)
                        };
                        self.navigate(resolved);
                    }
                    Err(error) => {
                        self.status = Some((format!("Cannot read symlink target: {error}"), true));
                    }
                }
                ui.close();
            }
            if entry.is_dir {
                if ui.button("Open in new tab").clicked() {
                    self.new_tab(entry.path.clone());
                    ui.close();
                }
                if ui.button("Open in new window").clicked() {
                    self.spawn_window_for(entry.path.clone());
                    ui.close();
                }
                let bookmarked = self.config.bookmarks.contains(&entry.path);
                if ui
                    .button(if bookmarked {
                        "Remove bookmark"
                    } else {
                        "Add to Bookmarks"
                    })
                    .clicked()
                {
                    if let Some(pos) = self
                        .config
                        .bookmarks
                        .iter()
                        .position(|path| path == &entry.path)
                    {
                        self.config.bookmarks.remove(pos);
                        self.status = Some(("Bookmark removed".into(), false));
                    } else {
                        self.config.bookmarks.push(entry.path.clone());
                        self.status = Some(("Folder bookmarked".into(), false));
                    }
                    self.dirty_config = true;
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("Copy").clicked() {
                if !self.current().selected.contains(&entry.path) {
                    self.select_entry(entry, index, Modifiers::default());
                }
                self.copy_selection(false);
                ui.close();
            }
            if ui.button("Copy path").clicked() {
                if !self.current().selected.contains(&entry.path) {
                    self.select_entry(entry, index, Modifiers::default());
                }
                self.copy_selected_paths(ui.ctx());
                ui.close();
            }
            if ui
                .add_enabled(
                    self.current().remote_uri.is_none(),
                    egui::Button::new("Drag to another app…"),
                )
                .on_hover_text(
                    "Native X11/Wayland drag source via ripdrag or dragon · Ctrl+Shift+D",
                )
                .clicked()
            {
                if !self.current().selected.contains(&entry.path) {
                    self.select_entry(entry, index, Modifiers::default());
                }
                self.start_external_drag();
                ui.close();
            }
            if ui.button("Cut").clicked() {
                if !self.current().selected.contains(&entry.path) {
                    self.select_entry(entry, index, Modifiers::default());
                }
                self.copy_selection(true);
                ui.close();
            }
            if ui.button("Rename").clicked() {
                let name = entry.name().into_owned();
                if self.config.view != "grid" && self.current().remote_uri.is_none() {
                    self.inline_rename = Some((entry.path.clone(), name, true));
                } else {
                    self.dialog = Some(Dialog::Name {
                        mode: NameMode::Rename(entry.path.clone()),
                        value: name,
                    });
                }
                ui.close();
            }
            if ui.button("Duplicate").clicked() {
                if let Some(parent) = entry.path.parent() {
                    self.run_action(Action::Copy {
                        sources: vec![entry.path.clone()],
                        destination: parent.to_path_buf(),
                        conflict: ConflictPolicy::KeepBoth,
                    });
                }
                ui.close();
            }
            if self.current().remote_uri.is_none() && ui.button("Compress…").clicked() {
                if !self.current().selected.contains(&entry.path) {
                    self.select_entry(entry, index, Modifiers::default());
                }
                self.open_archive_create();
                ui.close();
            }
            if entry.is_dir && ui.button("Open terminal here").clicked() {
                // Use the clicked folder, not the directory currently displayed
                // or another selected entry. No shell string interpolation.
                self.open_terminal_for(entry.path.clone());
                ui.close();
            }
            if !entry.is_dir && ui.button("Create symbolic link").clicked() {
                // Preserve file symlink creation while simplifying the folder
                // menu. Other filesystem actions still use the shared engine.
                self.run_action(Action::Link {
                    sources: vec![entry.path.clone()],
                    destination: self.current().path.clone(),
                });
                ui.close();
            }
            if self.current().remote_uri.is_none() && !self.config.custom_actions.is_empty() {
                let targets: Vec<(PathBuf, bool)> = if self.current().selected.contains(&entry.path)
                {
                    self.current()
                        .entries
                        .iter()
                        .filter(|item| self.current().selected.contains(&item.path))
                        .map(|item| (item.path.clone(), item.is_dir))
                        .collect()
                } else {
                    vec![(entry.path.clone(), entry.is_dir)]
                };
                let borrowed: Vec<(&Path, bool)> = targets
                    .iter()
                    .map(|(path, is_dir)| (path.as_path(), *is_dir))
                    .collect();
                let matching: Vec<CustomAction> = self
                    .config
                    .custom_actions
                    .iter()
                    .filter(|action| action.matches_selection(&borrowed))
                    .cloned()
                    .collect();
                if !matching.is_empty() {
                    ui.separator();
                    let target_paths: Vec<PathBuf> =
                        targets.into_iter().map(|(path, _)| path).collect();
                    let cwd = self.current().path.clone();
                    for custom in matching {
                        let button = ui.button(&custom.name);
                        let response = if custom.description.is_empty() {
                            button
                        } else {
                            button.on_hover_text(&custom.description)
                        };
                        if response.clicked() {
                            self.status = Some(match custom.launch(&cwd, &target_paths) {
                                Ok(()) => (format!("Started {}", custom.name), false),
                                Err(error) => (format!("Custom action failed: {error}"), true),
                            });
                            ui.close();
                        }
                    }
                }
            }
            if ui.button(i18n::tr("Move to Trash")).clicked() {
                if !self.current().selected.contains(&entry.path) {
                    self.select_entry(entry, index, Modifiers::default());
                }
                self.ask_trash();
                ui.close();
            }
            if ui.button("Delete permanently…").clicked() {
                if !self.current().selected.contains(&entry.path) {
                    self.select_entry(entry, index, Modifiers::default());
                }
                self.ask_delete();
                ui.close();
            }
            if self.current().remote_uri.is_none() && ui.button(i18n::tr("Tags…")).clicked() {
                self.open_tags_dialog(entry.path.clone());
                ui.close();
            }
            if self.current().remote_uri.is_none()
                && self.current().selected.len() == 2
                && ui.button(i18n::tr("Compare selected files…")).clicked()
            {
                let selected = self.selected_paths();
                if let [left, right] = selected.as_slice() {
                    self.compare_two_files(left.clone(), right.clone());
                }
                ui.close();
            }
            if ui.button(i18n::tr("Properties")).clicked() {
                self.open_properties(entry.path.clone());
                ui.close();
            }
            ui.separator();
            ui.label(format!(
                "{} • {}",
                entry.kind(),
                if entry.is_dir {
                    "Folder".into()
                } else {
                    filesystem::human_size(entry.size)
                }
            ));
        });
        rect
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme.clone();
        egui::Panel::bottom("status_bar")
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.background())
                    .inner_margin(egui::Margin::symmetric(10, 5)),
            )
            .show(ui, |ui| {
                if theme.shell_kind() == ShellKind::Aero {
                    let chosen = self
                        .current()
                        .entries
                        .iter()
                        .find(|entry| self.current().selected.contains(&entry.path))
                        .cloned();
                    ui.horizontal(|ui| {
                        let (title, detail) = if let Some(entry) = chosen {
                            let title = entry.name().into_owned();
                            let detail = format!(
                                "{}    {}    Modified {}",
                                entry.kind(),
                                if entry.is_dir {
                                    "File folder".to_owned()
                                } else {
                                    filesystem::human_size(entry.size)
                                },
                                filesystem::age(entry.modified)
                            );
                            (title, detail)
                        } else if let Some(uri) = &self.current().remote_uri {
                            (
                                "Network location".into(),
                                format!(
                                    "{} network items · Read-only browser · {uri}",
                                    self.current().remote_entries.len()
                                ),
                            )
                        } else {
                            let title = self
                                .current()
                                .path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "Computer".into());
                            (
                                title,
                                format!(
                                    "{} items · Choose an item to see its details",
                                    self.current().visible.len()
                                ),
                            )
                        };
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(34.0, 31.0), egui::Sense::hover());
                        ui.painter().rect_filled(
                            rect.shrink(3.0),
                            3,
                            Color32::from_rgb(125, 186, 222),
                        );
                        ui.painter().rect_stroke(
                            rect.shrink(3.0),
                            3,
                            egui::Stroke::new(1.0, Color32::from_rgb(64, 124, 170)),
                            egui::StrokeKind::Inside,
                        );
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(shorten(&title, 60)).strong().size(12.5));
                            ui.label(
                                egui::RichText::new(detail)
                                    .size(11.2)
                                    .color(theme.palette.muted()),
                            );
                        });
                    });
                    ui.separator();
                }
                ui.horizontal(|ui| {
                    let tab = self.current();
                    let selected_bytes: u64 = if tab.selected.is_empty() {
                        0
                    } else {
                        tab.entries
                            .iter()
                            .filter(|entry| !entry.is_dir && tab.selected.contains(&entry.path))
                            .map(|entry| entry.size)
                            .sum()
                    };
                    let mut summary = if tab.selected.is_empty() {
                        format!("{} items", tab.visible.len())
                    } else if selected_bytes > 0 {
                        format!(
                            "{} items  •  {} selected ({})",
                            tab.visible.len(),
                            tab.selected.len(),
                            filesystem::human_size(selected_bytes)
                        )
                    } else {
                        format!(
                            "{} items  •  {} selected",
                            tab.visible.len(),
                            tab.selected.len()
                        )
                    };
                    if let Some(free) = tab.free_space {
                        summary.push_str(&format!(
                            "  •  {}: {}",
                            i18n::tr("Free space"),
                            filesystem::human_size(free)
                        ));
                    }
                    ui.label(summary);
                    if tab.loading || self.busy {
                        ui.add(egui::Spinner::new());
                        if let Some(progress) = &self.progress {
                            if progress.total > 0 {
                                ui.add_sized(
                                    [155.0, 16.0],
                                    egui::ProgressBar::new(
                                        (progress.transferred as f32 / progress.total as f32)
                                            .clamp(0.0, 1.0),
                                    )
                                    .show_percentage(),
                                );
                                ui.label(filesystem::human_size(progress.transferred));
                            } else {
                                ui.label("Preparing…");
                            }
                            ui.label(progress.phase);
                            let filename = progress
                                .current
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy();
                            ui.label(shorten(&filename, 28));
                        } else {
                            ui.label("Working…");
                        }
                        if self.busy && ui.small_button("Cancel").clicked() {
                            self.cancel.store(true, Ordering::Relaxed);
                        }
                    }
                    if let Some((message, failed)) = &self.status {
                        ui.separator();
                        ui.colored_label(
                            if *failed {
                                Color32::from_rgb(176, 46, 43)
                            } else {
                                theme.palette.accent()
                            },
                            message,
                        );
                    }
                    if theme.shell_kind() == ShellKind::Ribbon && ui.available_width() > 130.0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new("Icons").selected(self.config.view == "grid"),
                                )
                                .on_hover_text("Large icons")
                                .clicked()
                            {
                                self.win10_command(RibbonAction::LargeIcons, ui.ctx());
                            }
                            if ui
                                .add(
                                    egui::Button::new("Details")
                                        .selected(self.config.view == "list"),
                                )
                                .on_hover_text("Details list")
                                .clicked()
                            {
                                self.win10_command(RibbonAction::Details, ui.ctx());
                            }
                        });
                    }
                });
            });
    }

    fn archive_window(&mut self, context: &egui::Context) {
        let Some(mut dialog) = self.archive_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut cancel = false;
        let mut requested = None;
        let title = match dialog.mode {
            ArchiveMode::Browse { .. } => i18n::tr("Archive browser · 0.5 preview"),
            ArchiveMode::Create { .. } => i18n::tr("Create archive · 0.5 preview"),
        };
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(590.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(context, |ui| {
                match &mut dialog.mode {
                    ArchiveMode::Browse { path, destination, entries, selected, folder_name, password } => {
                        ui.label(i18n::template("Source: {path}", &[("path", path.display().to_string())]));
                        ui.label(i18n::tr("All paths are checked for traversal, links and special files before extraction."));
                        ui.horizontal(|ui| {
                            ui.label(i18n::tr("Password (if encrypted):"));
                            ui.add_sized([245.0, 24.0], egui::TextEdit::singleline(password)
                                .password(true).hint_text(i18n::tr("Session only · never saved")));
                            if ui.add_enabled(!dialog.running, egui::Button::new(i18n::tr("Reload list"))).clicked() {
                                *entries = None;
                                selected.clear();
                                requested = Some(ArchiveOperation::List {
                                    path: path.clone(),
                                    password: (!password.is_empty()).then(|| password.clone()),
                                });
                            }
                        });
                        ui.small(i18n::tr("Encrypted ZIP and supported 7z/RAR archives may need a password; ZIP filenames can be listed while contents remain locked."));
                        if let Some(entries) = entries {
                            ui.horizontal(|ui| {
                                ui.label(i18n::template("{count} entries", &[("count", entries.len().to_string())]));
                                if ui.small_button(i18n::tr("Select all")).clicked() { *selected = (0..entries.len()).collect(); }
                                if ui.small_button(i18n::tr("Select none")).clicked() { selected.clear(); }
                            });
                            egui::ScrollArea::vertical().max_height(300.0)
                                .show_rows(ui, 23.0, entries.len(), |ui, range| {
                                    for index in range {
                                        let entry = &entries[index];
                                        let mut checked = selected.contains(&index);
                                        ui.horizontal(|ui| {
                                            if ui.checkbox(&mut checked, "").changed() {
                                                if checked { selected.insert(index); } else { selected.remove(&index); }
                                            }
                                            let label = entry.path.display().to_string();
                                            ui.label(shorten(&label, 68)).on_hover_text(label);
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if entry.directory { ui.small(i18n::tr("folder")); }
                                                else { ui.small(filesystem::human_size(entry.bytes)); }
                                            });
                                        });
                                    }
                                });
                            ui.horizontal(|ui| {
                                ui.label(i18n::tr("Extract into new folder:"));
                                ui.add_sized([245.0, 24.0], egui::TextEdit::singleline(folder_name));
                            });
                            ui.small(i18n::template("Parent: {path} · Existing destinations will not be overwritten", &[("path", destination.display().to_string())]));
                            ui.horizontal(|ui| {
                                if ui.add_enabled(!dialog.running, egui::Button::new(i18n::tr("Verify integrity"))).clicked() {
                                    requested = Some(ArchiveOperation::Verify { path: path.clone(),
                                        password: (!password.is_empty()).then(|| password.clone()) });
                                }
                                if ui.add_enabled(!dialog.running,
                                    egui::Button::new(i18n::tr("Extract all"))).on_hover_text(i18n::tr("Unpack every entry into the named new folder; never overwrite an existing folder.")).clicked() {
                                    requested = Some(ArchiveOperation::Extract { path: path.clone(),
                                        destination: destination.clone(), folder: folder_name.clone(),
                                        selected: Vec::new(),
                                        password: (!password.is_empty()).then(|| password.clone()) });
                                }
                                if ui.add_enabled(!dialog.running && !selected.is_empty(),
                                    egui::Button::new(i18n::template("Extract {count} selected", &[("count", selected.len().to_string())]))).clicked() {
                                    requested = Some(ArchiveOperation::Extract { path: path.clone(),
                                        destination: destination.clone(), folder: folder_name.clone(),
                                        selected: selected.iter().map(|&index| entries[index].path.clone()).collect(),
                                        password: (!password.is_empty()).then(|| password.clone()) });
                                }
                            });
                        } else if dialog.running { ui.spinner(); ui.label(i18n::tr("Reading archive directory…")); }
                        else { ui.label(i18n::tr("Enter a password and select Reload list if this archive is locked.")); }
                    }
                    ArchiveMode::Create { sources, destination, stem, format, encrypt, password } => {
                        ui.label(i18n::template("{count} selected source(s)", &[("count", sources.len().to_string())]));
                        ui.label(i18n::template("Destination folder: {path}", &[("path", destination.display().to_string())]));
                        ui.horizontal(|ui| {
                            ui.label(i18n::tr("Archive name:"));
                            ui.add_sized([250.0, 24.0], egui::TextEdit::singleline(stem));
                        });
                        egui::ComboBox::from_label(i18n::tr("Format"))
                            .selected_text(format.extension())
                            .show_ui(ui, |ui| {
                                for candidate in archive::Format::ALL {
                                    ui.selectable_value(format, candidate, candidate.extension());
                                }
                            });
                        ui.checkbox(encrypt, i18n::tr("Encrypt ZIP with AES-256"));
                        if *encrypt {
                            ui.horizontal(|ui| {
                                ui.label(i18n::tr("Password:"));
                                ui.add_sized([260.0, 24.0], egui::TextEdit::singleline(password)
                                    .password(true).hint_text(i18n::tr("Session only · never saved")));
                            });
                            if *format != archive::Format::Zip {
                                ui.colored_label(Color32::LIGHT_RED, i18n::tr("Encryption is available only for ZIP archives."));
                            }
                        }
                        ui.small(i18n::template("Output: {name}.{extension} · will never overwrite", &[("name", stem.clone()), ("extension", format.extension().to_owned())]));
                        if ui.add_enabled(!dialog.running && (!*encrypt || (*format == archive::Format::Zip && !password.is_empty())),
                            egui::Button::new(i18n::tr("Create archive"))).clicked() {
                            requested = Some(ArchiveOperation::Create { sources: sources.clone(),
                                destination: destination.clone(), stem: stem.clone(), format: *format,
                                password: (*encrypt).then(|| password.clone()) });
                        }
                    }
                }
                if dialog.running {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(i18n::template("Working · {bytes} processed", &[("bytes", filesystem::human_size(dialog.transferred))]));
                        if ui.button(i18n::tr("Cancel")).clicked() { cancel = true; }
                    });
                    if !dialog.current_file.is_empty() { ui.small(shorten(&dialog.current_file, 95)); }
                }
                if let Some((message, error)) = &dialog.message {
                    ui.separator();
                    ui.colored_label(if *error { Color32::LIGHT_RED } else { Color32::LIGHT_GREEN }, message);
                }
            });
        if cancel {
            self.archive_cancel.store(true, Ordering::Relaxed);
        }
        if open && !context.input(|input| input.key_pressed(Key::Escape)) {
            self.archive_dialog = Some(dialog);
            if let Some(operation) = requested {
                self.start_archive_operation(operation);
            }
        } else {
            self.archive_cancel.store(true, Ordering::Relaxed);
            // Do not lose the cancellation handshake: the worker must finish
            // cleaning its private stage before other file mutations start.
            if dialog.running {
                dialog.message = Some((
                    i18n::tr("Cancelling; waiting for archive cleanup…").into(),
                    false,
                ));
                self.archive_dialog = Some(dialog);
            } else {
                self.archive_generation = self.archive_generation.wrapping_add(1);
            }
        }
    }

    fn dialogs(&mut self, context: &egui::Context) {
        if self.dialog.is_some() && context.input(|input| input.key_pressed(Key::Escape)) {
            self.paste_preview_cancel.store(true, Ordering::Relaxed);
            self.analysis_cancel.store(true, Ordering::Relaxed);
            self.duplicate_cancel.store(true, Ordering::Relaxed);
            self.open_with_cancel.store(true, Ordering::Relaxed);
            self.dialog = None;
            return;
        }
        let mut action = None;
        let mut dismiss = false;
        let properties_skin = self.native_skin();
        let properties_tab = self.properties_tab;
        let mut new_properties_tab: Option<u8> = None;
        let mac_properties = properties_skin == Some(native::Skin::Mac);
        let tabbed_properties = properties_skin.is_some() && !mac_properties;
        let (show_general, show_security, show_details) = match properties_skin {
            Some(native::Skin::Ten | native::Skin::Luna | native::Skin::Phantom) => (
                properties_tab == 0,
                properties_tab == 1,
                properties_tab == 2,
            ),
            Some(native::Skin::Mac) => (
                properties_tab & 1 == 0,
                properties_tab & 2 == 0,
                properties_tab & 4 == 0,
            ),
            None => (true, true, true),
        };
        // Meridian lists extended attributes with Sharing & Permissions.
        let show_xattr = if mac_properties {
            show_security
        } else {
            show_details
        };
        let mut refresh_paste_preview = None;
        let mut requested_analysis = None;
        let mut open_with_launch = None;
        let mut open_with_set_default: Option<(String, String)> = None;
        let mut open_with_portal = None;
        let mut select_pattern_apply: Option<String> = None;
        let mut trash_reload = false;
        let mut trash_restore: Option<Vec<std::ffi::OsString>> = None;
        let mut trash_purge: Option<Vec<std::ffi::OsString>> = None;
        let mut trash_empty = false;
        let mut custom_action_save: Option<(Option<usize>, CustomAction)> = None;
        let mut custom_action_delete: Option<usize> = None;
        let mut remote_name_commit: Option<(String, bool, String)> = None;
        let mut remote_trash_commit: Option<String> = None;
        let mut theme_editor_outcome = None;
        let analysis_busy = self.analysis_worker_running;
        let existing_custom_actions = self.config.custom_actions.clone();
        if let Some(dialog) = self.dialog.as_mut() {
            match dialog {
                Dialog::Shortcuts { filter } => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Keyboard shortcuts"),
                        true,
                        Some(540.0),
                        |ui| {
                            let search = ui.add_sized(
                                [ui.available_width(), 26.0],
                                egui::TextEdit::singleline(filter)
                                    .hint_text(i18n::tr("Filter shortcuts…")),
                            );
                            if filter.is_empty() && !ui.ctx().egui_wants_keyboard_input() {
                                search.request_focus();
                            }
                            ui.add_space(6.0);
                            let needle = filter.trim().to_lowercase();
                            let max_body =
                                (context.content_rect().height() - 150.0).clamp(160.0, 440.0);
                            let mut any_match = false;
                            egui::ScrollArea::vertical()
                                .max_height(max_body)
                                .show(ui, |ui| {
                                    let swapped = native::Skin::of(&self.theme).is_some();
                                    for (group, rows) in SHORTCUT_GROUPS {
                                        let group_matches = !needle.is_empty()
                                            && group.to_lowercase().contains(&needle);
                                        let matching: Vec<_> = rows
                                            .iter()
                                            .filter(|(keys, desc)| {
                                                needle.is_empty()
                                                    || group_matches
                                                    || keys.to_lowercase().contains(&needle)
                                                    || desc.to_lowercase().contains(&needle)
                                            })
                                            .copied()
                                            .collect();
                                        if matching.is_empty() {
                                            continue;
                                        }
                                        any_match = true;
                                        ui.strong(*group);
                                        egui::Grid::new(("shortcuts-grid", *group))
                                            .num_columns(2)
                                            .spacing([20.0, 4.0])
                                            .striped(true)
                                            .show(ui, |ui| {
                                                for (keys, desc) in matching {
                                                    let keys = match keys {
                                                        "Ctrl+N" if swapped => "Ctrl+Shift+N",
                                                        "Ctrl+Shift+N" if swapped => "Ctrl+N",
                                                        keys => keys,
                                                    };
                                                    ui.monospace(keys);
                                                    ui.label(desc);
                                                    ui.end_row();
                                                }
                                            });
                                        ui.add_space(6.0);
                                    }
                                    if !any_match {
                                        ui.weak("No matching shortcuts.");
                                    }
                                });
                            ui.separator();
                            ui.horizontal(|ui| {
                                if ui.button(i18n::tr("Close")).clicked() {
                                    dismiss = true;
                                }
                            });
                        },
                    );
                }
                Dialog::ThemeEditor(editor) => {
                    shell_components::show_dialog(
                        context,
                        "Customize RiceField",
                        true,
                        Some(680.0),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .max_height((context.content_rect().height() - 90.0).max(240.0))
                                .show(ui, |ui| theme_editor_outcome = editor.ui(ui));
                        },
                    );
                }
                Dialog::OpenWith { path, apps, .. } => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Open With"),
                        true,
                        Some(500.0),
                        |ui| {
                            ui.label(i18n::template(
                                "Choose an installed app for {path}",
                                &[("path", path.display().to_string())],
                            ));
                            match apps {
                                None => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(i18n::tr("Looking up MIME handlers…"));
                                    });
                                }
                                Some(Err(error)) => {
                                    ui.colored_label(Color32::RED, error.as_str());
                                }
                                Some(Ok((mime, handlers))) => {
                                    egui::ScrollArea::vertical()
                                        .max_height(300.0)
                                        .show(ui, |ui| {
                                            for handler in handlers.iter() {
                                                let (row, response) = ui.allocate_exact_size(
                                                    egui::vec2(ui.available_width(), 38.0),
                                                    egui::Sense::click(),
                                                );
                                                response.widget_info(|| {
                                                    egui::WidgetInfo::labeled(
                                                        egui::Role::Button,
                                                        true,
                                                        handler.name.clone(),
                                                    )
                                                });
                                                let painter = ui.painter();
                                                if response.hovered() || response.has_focus() {
                                                    painter.rect_filled(
                                                        row,
                                                        6,
                                                        ui.visuals().selection.bg_fill,
                                                    );
                                                }
                                                // Letter badge: icons would need the icon theme.
                                                let badge = egui::Rect::from_min_size(
                                                    row.min + egui::vec2(6.0, 5.0),
                                                    egui::vec2(28.0, 28.0),
                                                );
                                                painter.rect_filled(
                                                    badge,
                                                    7,
                                                    self.theme.palette.accent(),
                                                );
                                                painter.text(
                                                    badge.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    handler
                                                        .name
                                                        .chars()
                                                        .next()
                                                        .map(|c| c.to_uppercase().to_string())
                                                        .unwrap_or_default(),
                                                    egui::FontId::proportional(15.0),
                                                    Color32::WHITE,
                                                );
                                                painter.text(
                                                    row.min + egui::vec2(44.0, 19.0),
                                                    egui::Align2::LEFT_CENTER,
                                                    &handler.name,
                                                    egui::FontId::proportional(14.0),
                                                    ui.visuals().text_color(),
                                                );
                                                if handler.is_default {
                                                    painter.text(
                                                        row.right_center() - egui::vec2(8.0, 0.0),
                                                        egui::Align2::RIGHT_CENTER,
                                                        i18n::tr("Default"),
                                                        egui::FontId::proportional(12.0),
                                                        ui.visuals().weak_text_color(),
                                                    );
                                                }
                                                let response = response.on_hover_text(&handler.id);
                                                if response.clicked() {
                                                    open_with_launch =
                                                        Some((handler.id.clone(), path.clone()));
                                                    dismiss = true;
                                                }
                                                response.context_menu(|ui| {
                                                    if ui
                                                        .button(i18n::tr("Always Open With"))
                                                        .clicked()
                                                    {
                                                        open_with_set_default = Some((
                                                            mime.clone(),
                                                            handler.id.clone(),
                                                        ));
                                                        ui.close();
                                                    }
                                                });
                                            }
                                        });
                                    ui.small(i18n::tr(
                                        "Right-click an application and choose Always Open With to make it the default.",
                                    ));
                                }
                            }
                            if ui
                                .button(i18n::tr("Choose another app with system dialog…"))
                                .clicked()
                            {
                                open_with_portal = Some(path.clone());
                                dismiss = true;
                            }
                            if ui.button(i18n::tr("Cancel")).clicked() {
                                dismiss = true;
                            }
                        },
                    );
                }
                Dialog::SelectPattern { pattern } => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Select by pattern"),
                        false,
                        Some(380.0),
                        |ui| {
                            ui.label(i18n::tr("Glob pattern (e.g. *.rs, photo_?.png):"));
                            let response = ui.add_sized(
                                [ui.available_width().min(340.0), 28.0],
                                egui::TextEdit::singleline(pattern),
                            );
                            let enter = response.lost_focus()
                                && ui.input(|input| input.key_pressed(Key::Enter));
                            ui.horizontal(|ui| {
                                if ui.button(i18n::tr("Cancel")).clicked() {
                                    dismiss = true;
                                }
                                if ui.button(i18n::tr("Select")).clicked() || enter {
                                    select_pattern_apply = Some(pattern.clone());
                                    dismiss = true;
                                }
                            });
                        },
                    );
                }
                Dialog::TrashBrowser {
                    loading,
                    entries,
                    selected,
                    confirm_empty,
                } => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Trash"),
                        true,
                        Some(660.0),
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(i18n::tr("Refresh")).clicked() {
                                    trash_reload = true;
                                }
                                if ui
                                    .add_enabled(
                                        !selected.is_empty(),
                                        egui::Button::new(i18n::tr("Restore selected")),
                                    )
                                    .clicked()
                                {
                                    trash_restore = Some(selected.iter().cloned().collect());
                                }
                                if ui
                                    .add_enabled(
                                        !selected.is_empty(),
                                        egui::Button::new(i18n::tr("Delete permanently")),
                                    )
                                    .clicked()
                                {
                                    trash_purge = Some(selected.iter().cloned().collect());
                                }
                                let has_items = entries.as_ref().is_ok_and(|list| !list.is_empty());
                                if !*confirm_empty {
                                    if ui
                                        .add_enabled(
                                            has_items,
                                            egui::Button::new(i18n::tr("Empty Trash…")),
                                        )
                                        .clicked()
                                    {
                                        *confirm_empty = true;
                                    }
                                } else {
                                    ui.colored_label(
                                        Color32::from_rgb(176, 46, 43),
                                        i18n::tr("Permanently delete everything in Trash?"),
                                    );
                                    if ui.button(i18n::tr("Confirm empty")).clicked() {
                                        trash_empty = true;
                                        *confirm_empty = false;
                                    }
                                    if ui.button(i18n::tr("Cancel")).clicked() {
                                        *confirm_empty = false;
                                    }
                                }
                            });
                            ui.separator();
                            if *loading {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(i18n::tr("Reading Trash…"));
                                });
                            } else {
                                match entries {
                                    Err(error) => {
                                        ui.colored_label(Color32::RED, error.as_str());
                                    }
                                    Ok(list) if list.is_empty() => {
                                        ui.label(i18n::tr("Trash is empty."));
                                    }
                                    Ok(list) => {
                                        egui::ScrollArea::vertical().max_height(320.0).show(
                                            ui,
                                            |ui| {
                                                for item in list.iter() {
                                                    let mut checked = selected.contains(&item.id);
                                                    ui.horizontal(|ui| {
                                                        if ui
                                                            .checkbox(&mut checked, &item.name)
                                                            .changed()
                                                        {
                                                            if checked {
                                                                selected.insert(item.id.clone());
                                                            } else {
                                                                selected.remove(&item.id);
                                                            }
                                                        }
                                                        ui.small(shorten(
                                                            &item
                                                                .original_path
                                                                .display()
                                                                .to_string(),
                                                            48,
                                                        ))
                                                        .on_hover_text(
                                                            item.original_path
                                                                .display()
                                                                .to_string(),
                                                        );
                                                        ui.small(trash_view::format_deleted_time(
                                                            item.time_deleted,
                                                        ));
                                                    });
                                                }
                                            },
                                        );
                                    }
                                }
                            }
                            ui.separator();
                            if ui.button(i18n::tr("Close")).clicked() {
                                dismiss = true;
                            }
                        },
                    );
                }
                Dialog::CustomActions {
                    draft,
                    editing,
                    error,
                } => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Configure Custom Actions"),
                        true,
                        Some(620.0),
                        |ui| {
                            ui.small(
                                "Placeholders: %f first path, %F all paths, %n first name, %N all names, %d folder. Executed directly without a shell.",
                            );
                            ui.separator();
                            if !existing_custom_actions.is_empty() {
                                egui::ScrollArea::vertical()
                                    .max_height(150.0)
                                    .show(ui, |ui| {
                                        for (idx, item) in
                                            existing_custom_actions.iter().enumerate()
                                        {
                                            ui.horizontal(|ui| {
                                                ui.strong(&item.name);
                                                ui.small(shorten(&item.command, 42));
                                                if ui.small_button(i18n::tr("Edit")).clicked() {
                                                    *draft = item.clone();
                                                    *editing = Some(idx);
                                                    *error = None;
                                                }
                                                if ui.small_button(i18n::tr("Remove")).clicked() {
                                                    custom_action_delete = Some(idx);
                                                    if *editing == Some(idx) {
                                                        *editing = None;
                                                        *draft = CustomAction::default();
                                                    }
                                                }
                                            });
                                        }
                                    });
                                ui.separator();
                            }
                            ui.horizontal(|ui| {
                                ui.label(i18n::tr("Name:"));
                                ui.text_edit_singleline(&mut draft.name);
                            });
                            ui.horizontal(|ui| {
                                ui.label(i18n::tr("Command:"));
                                ui.text_edit_singleline(&mut draft.command);
                            });
                            ui.horizontal(|ui| {
                                ui.label(i18n::tr("Description:"));
                                ui.text_edit_singleline(&mut draft.description);
                            });
                            ui.horizontal(|ui| {
                                ui.label(i18n::tr("File pattern:"));
                                ui.text_edit_singleline(&mut draft.pattern);
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(&mut draft.on_files, i18n::tr("Files"));
                                ui.checkbox(&mut draft.on_directories, i18n::tr("Folders"));
                                ui.checkbox(
                                    &mut draft.on_background,
                                    i18n::tr("Folder background"),
                                );
                            });
                            if let Some(message) = error.as_deref() {
                                ui.colored_label(Color32::RED, message);
                            }
                            ui.horizontal(|ui| {
                                let label = if editing.is_some() {
                                    i18n::tr("Update action")
                                } else {
                                    i18n::tr("Add action")
                                };
                                if ui.button(label).clicked() {
                                    if draft.is_valid() {
                                        custom_action_save = Some((*editing, draft.clone()));
                                        *draft = CustomAction::default();
                                        *editing = None;
                                        *error = None;
                                    } else {
                                        *error = Some(
                                            "Enter a name and a valid command with balanced quotes."
                                                .to_owned(),
                                        );
                                    }
                                }
                                if editing.is_some() && ui.button(i18n::tr("Cancel edit")).clicked()
                                {
                                    *draft = CustomAction::default();
                                    *editing = None;
                                    *error = None;
                                }
                                if ui.button(i18n::tr("Close")).clicked() {
                                    dismiss = true;
                                }
                            });
                        },
                    );
                }
                Dialog::Tags {
                    path,
                    tags: current_tags,
                    custom,
                    error,
                } => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("File tags"),
                        true,
                        Some(440.0),
                        |ui| {
                            ui.small(path.display().to_string());
                            ui.small("Stored in standard Linux user.xdg.tags extended attribute.");
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                for preset in tags::PRESET_TAGS {
                                    let active = current_tags
                                        .iter()
                                        .any(|tag| tag.eq_ignore_ascii_case(preset));
                                    if ui.selectable_label(active, *preset).clicked() {
                                        if active {
                                            current_tags
                                                .retain(|tag| !tag.eq_ignore_ascii_case(preset));
                                        } else if current_tags.len() < tags::MAX_TAG_COUNT {
                                            current_tags.push((*preset).to_owned());
                                        }
                                    }
                                }
                            });
                            if !current_tags.is_empty() {
                                ui.separator();
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Active:");
                                    let mut remove_idx = None;
                                    for (idx, tag) in current_tags.iter().enumerate() {
                                        if ui.small_button(format!("{tag} ×")).clicked() {
                                            remove_idx = Some(idx);
                                        }
                                    }
                                    if let Some(idx) = remove_idx {
                                        current_tags.remove(idx);
                                    }
                                });
                            }
                            ui.horizontal(|ui| {
                                ui.label("Custom tag:");
                                ui.text_edit_singleline(custom);
                                if ui.button("Add").clicked()
                                    && let Some(clean) = tags::normalize_tag(custom)
                                {
                                    if !current_tags.iter().any(|t| t.eq_ignore_ascii_case(&clean))
                                        && current_tags.len() < tags::MAX_TAG_COUNT
                                    {
                                        current_tags.push(clean);
                                    }
                                    custom.clear();
                                }
                            });
                            if let Some(msg) = error.as_deref() {
                                ui.colored_label(Color32::RED, msg);
                            }
                            ui.separator();
                            ui.horizontal(|ui| {
                                if ui.button(i18n::tr("Save")).clicked() {
                                    match tags::write_tags(path, current_tags) {
                                        Ok(()) => {
                                            dismiss = true;
                                        }
                                        Err(err) => {
                                            *error = Some(err);
                                        }
                                    }
                                }
                                if ui.button(i18n::tr("Cancel")).clicked() {
                                    dismiss = true;
                                }
                            });
                        },
                    );
                }
                Dialog::CompareFiles {
                    left,
                    right,
                    summary,
                    identical,
                } => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Compare files"),
                        true,
                        Some(560.0),
                        |ui| {
                            ui.small(format!("Left:  {}", left.display()));
                            ui.small(format!("Right: {}", right.display()));
                            ui.separator();
                            ui.colored_label(
                                if *identical {
                                    Color32::from_rgb(38, 138, 62)
                                } else {
                                    Color32::from_rgb(185, 110, 20)
                                },
                                if *identical {
                                    "Identical ✓"
                                } else {
                                    "Different"
                                },
                            );
                            egui::ScrollArea::vertical()
                                .max_height(260.0)
                                .show(ui, |ui| {
                                    ui.monospace(summary.as_str());
                                });
                            ui.separator();
                            ui.horizontal(|ui| {
                                if ui.button("Open in Meld").clicked() {
                                    let _ = Command::new("meld").arg(left).arg(right).spawn();
                                    dismiss = true;
                                }
                                if ui.button(i18n::tr("Close")).clicked() {
                                    dismiss = true;
                                }
                            });
                        },
                    );
                }
                Dialog::Duplicates { result, .. } => {
                    shell_components::show_dialog(
                        context,
                        "Potential duplicate files",
                        true,
                        Some(620.0),
                        |ui| {
                            ui.small("Read-only SHA-256 comparison of visible local files. Verify files again before deleting anything.");
                            match result {
                                None => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label("Scanning equal-size candidates (up to 256 files / 512 MiB / 45 seconds)…");
                                    });
                                }
                                Some(Err(error)) => {
                                    ui.colored_label(Color32::RED, error.as_str());
                                }
                                Some(Ok(report)) => {
                                    ui.label(format!(
                                        "Hashed {} files · {} skipped{}",
                                        report.hashed,
                                        report.skipped,
                                        if report.partial {
                                            " · partial results"
                                        } else {
                                            ""
                                        }
                                    ));
                                    if report.groups.is_empty() {
                                        ui.label("No matching hashes among inspected files.");
                                    }
                                    egui::ScrollArea::vertical()
                                        .max_height(320.0)
                                        .show(ui, |ui| {
                                            for (index, group) in report.groups.iter().enumerate() {
                                                ui.separator();
                                                ui.strong(format!(
                                                    "Group {} · {} files",
                                                    index + 1,
                                                    group.len()
                                                ));
                                                for path in group {
                                                    ui.monospace(path.display().to_string());
                                                }
                                            }
                                        });
                                }
                            }
                            if ui.button("Close / Cancel").clicked() {
                                dismiss = true;
                            }
                        },
                    );
                }
                Dialog::PasteOptions {
                    clipboard,
                    destination,
                    conflict,
                    rules,
                    preview,
                    ..
                } => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Paste with options"),
                        true,
                        None,
                        |ui| {
                            ui.label(i18n::template(
                                "{action} {count} item(s) into {destination}",
                                &[
                                    (
                                        "action",
                                        i18n::tr(if clipboard.cut { "Move" } else { "Copy" })
                                            .into(),
                                    ),
                                    ("count", clipboard.paths.len().to_string()),
                                    ("destination", destination.display().to_string()),
                                ],
                            ));
                            if clipboard.cut {
                                ui.colored_label(
                                    Color32::LIGHT_YELLOW,
                                    "Across filesystems, Move makes a verified copy and keeps the original. Remove it manually after reviewing the copy.",
                                );
                            }
                            ui.separator();
                            let mut policy_changed = ui
                                .radio_value(
                                    conflict,
                                    ConflictPolicy::KeepBoth,
                                    i18n::tr(
                                        "Keep both — rename incoming items when names collide",
                                    ),
                                )
                                .changed();
                            policy_changed |= ui.radio_value(
                                conflict,
                                ConflictPolicy::SkipExisting,
                                i18n::tr("Skip existing — leave any existing destination item untouched (no comparison)"),
                            ).changed();
                            policy_changed |= ui.radio_value(
                                conflict,
                                ConflictPolicy::AbortOnConflict,
                                i18n::tr("Require no conflicts — cancel the entire batch if a name collides"),
                            ).changed();
                            policy_changed |= ui.radio_value(
                                conflict,
                                ConflictPolicy::SkipIfIdentical,
                                i18n::tr("Skip only matching contents — reject different or unverifiable files"),
                            ).changed();
                            policy_changed |= ui.radio_value(
                                conflict,
                                ConflictPolicy::ReplaceToTrash,
                                i18n::tr("Replace existing — move old file to Trash first (recoverable)"),
                            ).changed();
                            let mut rule_changed = false;
                            if !rules.is_empty() {
                                ui.separator();
                                ui.label("Individual transfer choices (optional)");
                                ui.small("Global uses the policy above; Exact name never overwrites or adds a suffix. Moving to a new name in the same folder renames the item.");
                                egui::ScrollArea::vertical().max_height(205.0).show_rows(
                                    ui, 56.0, rules.len(), |ui, rows| {
                                        for index in rows {
                                            let rule = &mut rules[index];
                                            ui.push_id(index, |ui| {
                                                ui.horizontal(|ui| {
                                                    let source = clipboard.paths[index].display().to_string();
                                                    ui.label(shorten(&source, 34)).on_hover_text(source);
                                                    let selected = match rule {
                                                        filesystem::TransferRule::Global => "Global policy",
                                                        filesystem::TransferRule::KeepBoth => "Keep both",
                                                        filesystem::TransferRule::SkipExisting => "Skip existing",
                                                        filesystem::TransferRule::AbortOnConflict => "Require free",
                                                        filesystem::TransferRule::SkipIfIdentical => "Skip identical",
                                                        filesystem::TransferRule::ReplaceToTrash => "Replace (via Trash)",
                                                        filesystem::TransferRule::ExactName(_) => "Exact name",
                                                    };
                                                    egui::ComboBox::from_id_salt("transfer-rule")
                                                        .selected_text(selected)
                                                        .show_ui(ui, |ui| {
                                                            rule_changed |= ui.selectable_value(rule, filesystem::TransferRule::Global, "Global policy").changed();
                                                            rule_changed |= ui.selectable_value(rule, filesystem::TransferRule::KeepBoth, "Keep both").changed();
                                                            rule_changed |= ui.selectable_value(rule, filesystem::TransferRule::SkipExisting, "Skip existing").changed();
                                                            rule_changed |= ui.selectable_value(rule, filesystem::TransferRule::AbortOnConflict, "Require free").changed();
                                                            rule_changed |= ui.selectable_value(rule, filesystem::TransferRule::SkipIfIdentical, "Skip identical").changed();
                                                            rule_changed |= ui.selectable_value(rule, filesystem::TransferRule::ReplaceToTrash, "Replace (via Trash)").changed();
                                                            if ui.selectable_label(matches!(rule, filesystem::TransferRule::ExactName(_)), "Exact name…").clicked()
                                                                && !matches!(rule, filesystem::TransferRule::ExactName(_)) {
                                                                    *rule = filesystem::TransferRule::ExactName(std::ffi::OsString::new());
                                                                    rule_changed = true;
                                                                }
                                                        });
                                                });
                                                if let filesystem::TransferRule::ExactName(name) = rule {
                                                    let mut value = name.to_string_lossy().into_owned();
                                                    if ui.add_sized(
                                                        [ui.available_width().min(350.0), 23.0],
                                                        egui::TextEdit::singleline(&mut value).hint_text("Required exact destination name"),
                                                    ).changed() {
                                                        *name = value.into();
                                                        rule_changed = true;
                                                    }
                                                }
                                            });
                                        }
                                    },
                                );
                            }
                            let rules_valid = rules.iter().all(|rule| match rule {
                                filesystem::TransferRule::ExactName(name) => {
                                    let value = name.to_string_lossy();
                                    filesystem::valid_name(&value)
                                        && name.as_encoded_bytes().len() <= 255
                                        && !value.chars().any(char::is_control)
                                }
                                _ => true,
                            });
                            if !rules_valid {
                                ui.colored_label(Color32::LIGHT_RED,
                                    "Each exact name needs 1–255 bytes, no slash, control characters, . or ..");
                            }
                            if policy_changed || rule_changed {
                                refresh_paste_preview = Some((
                                    clipboard.clone(),
                                    destination.clone(),
                                    *conflict,
                                    rules.clone(),
                                ));
                            }
                            ui.separator();
                            let can_start = if policy_changed || rule_changed || !rules_valid {
                                false
                            } else {
                                match preview {
                                    None => {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.small(
                                                "Checking all selected paths in the background…",
                                            );
                                        });
                                        false
                                    }
                                    Some(Err(error)) => {
                                        ui.colored_label(Color32::LIGHT_RED, error);
                                        false
                                    }
                                    Some(Ok(plan)) => {
                                        ui.strong(format!(
                                            "Preflight: {} selected · {} collision(s) · {} renamed · {} skipped · {} replaced",
                                            plan.items.len(), plan.collisions,
                                            plan.renamed, plan.skipped, plan.replaced
                                        ));
                                        egui::ScrollArea::vertical().max_height(210.0).show_rows(
                                            ui,
                                            26.0,
                                            plan.items.len(),
                                            |ui, rows| {
                                                for planned in &plan.items[rows] {
                                                    let decision = match planned.disposition {
                                                        filesystem::PlannedDisposition::Skip => "Skip",
                                                        filesystem::PlannedDisposition::Replace => {
                                                            "Replace (old → Trash)"
                                                        }
                                                        filesystem::PlannedDisposition::Transfer => {
                                                            if planned.renamed {
                                                                "Rename incoming"
                                                            } else {
                                                                "Transfer"
                                                            }
                                                        }
                                                    };
                                                    let source =
                                                        planned.source.display().to_string();
                                                    let comparison = if planned.collision {
                                                        format!(
                                                            "Source: {}, {}  vs  Existing: {}, {}",
                                                            filesystem::human_size(planned.source_size),
                                                            filesystem::age(planned.source_modified),
                                                            planned
                                                                .existing_size
                                                                .map(filesystem::human_size)
                                                                .unwrap_or_else(|| "—".into()),
                                                            filesystem::age(planned.existing_modified),
                                                        )
                                                    } else {
                                                        String::new()
                                                    };
                                                    ui.horizontal(|ui| {
                                                        ui.small(
                                                            if planned.collision && !planned.renamed
                                                            {
                                                                format!("{decision} · collision")
                                                            } else {
                                                                decision.to_owned()
                                                            },
                                                        );
                                                        ui.monospace(shorten(&source, 36))
                                                            .on_hover_text(format!(
                                                                "Source: {}\nDestination: {}\n{comparison}",
                                                                planned.source.display(),
                                                                planned.target.display()
                                                            ));
                                                        if !comparison.is_empty() {
                                                            ui.small(comparison);
                                                        }
                                                    });
                                                }
                                            },
                                        );
                                        true
                                    }
                                }
                            };
                            ui.small("Preview only: the worker rechecks paths before execution. Replace moves the verified existing file to desktop Trash before atomic publication.");
                            ui.horizontal(|ui| {
                                if ui.button(i18n::tr("Cancel")).clicked() {
                                    dismiss = true;
                                }
                                if ui
                                    .add_enabled(
                                        can_start,
                                        egui::Button::new(i18n::tr("Start transfer")),
                                    )
                                    .clicked()
                                {
                                    action = Some(Self::paste_action_with_rules(
                                        clipboard.clone(),
                                        destination.clone(),
                                        *conflict,
                                        rules,
                                    ));
                                    dismiss = true;
                                }
                            });
                        },
                    );
                }
                Dialog::Name { mode, value } => {
                    let title = match mode {
                        NameMode::Folder(_) => i18n::tr("New folder"),
                        NameMode::File(_) => i18n::tr("New empty file"),
                        NameMode::Rename(_) => i18n::tr("Rename item"),
                        NameMode::FromTemplate { .. } => i18n::tr("Create from template"),
                    };
                    shell_components::show_dialog(context, title, false, None, |ui| {
                        ui.label(i18n::tr("Name"));
                        let input = ui.add_sized(
                            [ui.available_width().min(340.0), 28.0],
                            egui::TextEdit::singleline(value),
                        );
                        let valid = filesystem::valid_name(value);
                        if !valid {
                            shell_components::small_error(
                                ui,
                                i18n::tr("Enter a name without slashes, or dots alone."),
                            );
                        }
                        ui.horizontal(|ui| {
                            if ui.button(i18n::tr("Cancel")).clicked() {
                                dismiss = true;
                            }
                            if ui
                                .add_enabled(valid, egui::Button::new(i18n::tr("Save")))
                                .clicked()
                                || (valid
                                    && input.lost_focus()
                                    && ui.input(|i| i.key_pressed(Key::Enter)))
                            {
                                let name = value.clone();
                                action = Some(mode.action(name));
                                dismiss = true;
                            }
                        });
                    });
                }
                Dialog::BatchRename {
                    paths,
                    prefix,
                    suffix,
                    find,
                    replace,
                    regex,
                    numbering,
                    number_start,
                    number_width,
                    case,
                    preserve_extension,
                } => {
                    shell_components::show_dialog(
                        context,
                        i18n::template(
                            "Batch rename ({count} items)",
                            &[("count", paths.len().to_string())],
                        ),
                        true,
                        Some(580.0),
                        |ui| {
                            ui.label(i18n::tr(
                                "Preview every new name before applying the changes.",
                            ));
                            ui.horizontal(|ui| {
                                ui.label(i18n::tr("Prefix:"));
                                ui.add_sized([220.0, 26.0], egui::TextEdit::singleline(prefix));
                            });
                            ui.horizontal(|ui| {
                                ui.label(i18n::tr("Suffix:"));
                                ui.add_sized([220.0, 26.0], egui::TextEdit::singleline(suffix));
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(i18n::tr("Find:"));
                                ui.add_sized(
                                    [ui.available_width().min(170.0), 26.0],
                                    egui::TextEdit::singleline(find),
                                );
                                ui.label(i18n::tr("Replace:"));
                                ui.add_sized(
                                    [ui.available_width().min(170.0), 26.0],
                                    egui::TextEdit::singleline(replace),
                                );
                            });
                            ui.checkbox(regex, i18n::tr("Regular expression (supports $1 capture replacements)"))
                                .on_hover_text(i18n::tr("Use Rust regular expressions. Names that are not valid UTF-8 cannot use search and replace."));
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(numbering, i18n::tr("Add sequence numbers"));
                                if *numbering {
                                    ui.label(i18n::tr("Start:"));
                                    ui.add(
                                        egui::DragValue::new(number_start).range(1..=99_999_999),
                                    );
                                    ui.label(i18n::tr("Digits:"));
                                    ui.add(egui::DragValue::new(number_width).range(1..=8));
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(i18n::tr("Case:"));
                                for (value, label) in [
                                    (filesystem::RenameCase::Unchanged, i18n::tr("Unchanged")),
                                    (filesystem::RenameCase::Lowercase, "lowercase"),
                                    (filesystem::RenameCase::Uppercase, "UPPERCASE"),
                                    (filesystem::RenameCase::TitleCase, "Title Case"),
                                ] {
                                    ui.selectable_value(case, value, label);
                                }
                                ui.checkbox(
                                    preserve_extension,
                                    i18n::tr("Preserve file extension"),
                                );
                            });
                            let options = filesystem::BatchRenameOptions {
                                prefix,
                                suffix,
                                find,
                                replace,
                                regex: *regex,
                                numbering: *numbering,
                                number_start: *number_start,
                                number_width: *number_width,
                                case: *case,
                                preserve_extension: *preserve_extension,
                            };
                            match filesystem::plan_batch_rename_with_options(paths, &options) {
                                Ok(changes) => {
                                    ui.separator();
                                    ui.strong(i18n::tr("Preview (original → new name)"));
                                    egui::ScrollArea::vertical()
                                        .max_height(245.0)
                                        .show(ui, |ui| {
                                            for (source, name) in &changes {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.monospace(
                                                        source
                                                            .file_name()
                                                            .unwrap_or_default()
                                                            .to_string_lossy(),
                                                    );
                                                    ui.label("→");
                                                    ui.monospace(name.to_string_lossy());
                                                });
                                            }
                                        });
                                    ui.label(
                                        i18n::tr("Targets are checked before renaming. Existing names are never overwritten; if a later rename fails, earlier changes remain."),
                                    );
                                    ui.horizontal(|ui| {
                                        if ui.button(i18n::tr("Cancel")).clicked() {
                                            dismiss = true;
                                        }
                                        if ui.button(i18n::tr("Rename selected")).clicked() {
                                            action = Some(Action::BatchRename { changes });
                                            dismiss = true;
                                        }
                                    });
                                }
                                Err(error) => {
                                    shell_components::small_error(ui, error.to_string());
                                    if ui.button(i18n::tr("Cancel")).clicked() {
                                        dismiss = true;
                                    }
                                }
                            }
                        },
                    );
                }
                Dialog::Trash(paths) => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Move to Trash?"),
                        false,
                        None,
                        |ui| {
                            ui.label(i18n::template(
                                "Move {count} selected item(s) to Trash?",
                                &[("count", paths.len().to_string())],
                            ));
                            ui.label(i18n::tr(
                                "The items can usually be restored from your desktop Trash.",
                            ));
                            removal_confirmation_paths(ui, paths);
                            ui.horizontal(|ui| {
                                if ui.button(i18n::tr("Cancel")).clicked() {
                                    dismiss = true;
                                }
                                if ui.button(i18n::tr("Move to Trash")).clicked() {
                                    action = Some(Action::Trash {
                                        paths: paths.clone(),
                                    });
                                    dismiss = true;
                                }
                            });
                        },
                    );
                }
                Dialog::Delete(paths) => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Permanently delete items?"),
                        false,
                        None,
                        |ui| {
                            ui.colored_label(
                                Color32::RED,
                                i18n::template(
                                    "Delete {count} item(s) permanently?",
                                    &[("count", paths.len().to_string())],
                                ),
                            );
                            ui.label(i18n::tr("This bypasses Trash. There is no undo."));
                            removal_confirmation_paths(ui, paths);
                            ui.horizontal(|ui| {
                                if ui.button(i18n::tr("Cancel")).clicked() {
                                    dismiss = true;
                                }
                                if ui.button(i18n::tr("Delete permanently")).clicked() {
                                    action = Some(Action::Delete {
                                        paths: paths.clone(),
                                    });
                                    dismiss = true;
                                }
                            });
                        },
                    );
                }
                Dialog::RemoteName {
                    target_uri,
                    rename,
                    value,
                } => {
                    let title = if *rename {
                        i18n::tr("Rename remote item")
                    } else {
                        i18n::tr("New remote folder")
                    };
                    shell_components::show_dialog(context, title, false, None, |ui| {
                        ui.small(target_uri.as_str());
                        let input = ui.text_edit_singleline(value);
                        input.request_focus();
                        let submit = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        ui.horizontal(|ui| {
                            if ui.button(i18n::tr("Cancel")).clicked() {
                                dismiss = true;
                            }
                            let label = if *rename {
                                i18n::tr("Rename")
                            } else {
                                i18n::tr("Create")
                            };
                            if ui.button(label).clicked() || submit {
                                let trimmed = value.trim().to_string();
                                if !trimmed.is_empty() {
                                    remote_name_commit =
                                        Some((target_uri.clone(), *rename, trimmed));
                                    dismiss = true;
                                }
                            }
                        });
                    });
                }
                Dialog::RemoteTrash { uri, label } => {
                    shell_components::show_dialog(
                        context,
                        i18n::tr("Move remote item to Trash?"),
                        false,
                        None,
                        |ui| {
                            ui.label(label.as_str());
                            ui.small(uri.as_str());
                            ui.horizontal(|ui| {
                                if ui.button(i18n::tr("Cancel")).clicked() {
                                    dismiss = true;
                                }
                                if ui.button(i18n::tr("Move to Trash")).clicked() {
                                    remote_trash_commit = Some(uri.clone());
                                    dismiss = true;
                                }
                            });
                        },
                    );
                }
                Dialog::Properties {
                    path,
                    mode,
                    owner,
                    group,
                    attribute_name,
                    attribute_value,
                    acl_user,
                    acl_permissions,
                    details,
                    analysis,
                    verify_hash,
                    generation,
                } => {
                    let (max_width, max_height, body_height) =
                        properties_dialog_limits(context.content_rect().size());
                    egui::Window::new(properties_title(properties_skin, path))
                        .id(egui::Id::unique("ricefield_properties"))
                        .collapsible(false)
                        .resizable(true)
                        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                        .default_width(480.0_f32.min(max_width))
                        .max_width(max_width)
                        .max_height(max_height)
                        .show(context, |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(body_height)
                                .show(ui, |ui| {
                                    if properties_skin.is_some() {
                                        let name = path
                                            .file_name()
                                            .map(|name| name.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| path.display().to_string());
                                        ui.label(egui::RichText::new(name).size(15.0).strong());
                                        ui.add_space(4.0);
                                    }
                                    if !mac_properties && properties_skin.is_some() {
                                        ui.horizontal(|ui| {
                                            for (index, label) in ["General", "Security", "Details"].into_iter().enumerate() {
                                                if ui
                                                    .selectable_label(properties_tab == index as u8, i18n::tr(label))
                                                    .clicked()
                                                {
                                                    new_properties_tab = Some(index as u8);
                                                }
                                            }
                                        });
                                        ui.separator();
                                    }
                                    if mac_properties && properties_disclosure(ui, i18n::tr("General"), show_general) {
                                        new_properties_tab = Some(properties_tab ^ 1);
                                    }
                                    if show_general || tabbed_properties {
                                    match details {
                                        Some(Ok(snapshot)) if properties_skin.is_some() => {
                                            // Win10/XP split the facts over their tabs
                                            // and align the labels in one column.
                                            egui::Grid::new("properties_lines")
                                                .num_columns(2)
                                                .spacing([18.0, 8.0])
                                                .show(ui, |ui| {
                                                    for (name, value) in &snapshot.lines {
                                                        let shown = if mac_properties {
                                                            // Get Info lists owner and rights
                                                            // under Sharing & Permissions.
                                                            if properties_line_tab(name) == 1 {
                                                                false
                                                            } else {
                                                                show_general
                                                            }
                                                        } else if tabbed_properties {
                                                            match properties_line_tab(name) {
                                                                0 => show_general,
                                                                1 => show_security,
                                                                _ => show_details,
                                                            }
                                                        } else {
                                                            show_general
                                                        };
                                                        if shown {
                                                            ui.label(format!("{name}:"));
                                                            ui.label(value);
                                                            ui.end_row();
                                                        }
                                                    }
                                                });
                                            ui.add_space(6.0);
                                        }
                                        Some(Ok(snapshot)) => {
                                            for (name, value) in &snapshot.lines {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.strong(format!("{name}:"));
                                                    ui.label(value);
                                                });
                                            }
                                        }
                                        Some(Err(error)) => {
                                            ui.colored_label(
                                                Color32::RED,
                                                format!("Cannot read properties: {error}"),
                                            );
                                        }
                                        None => {
                                            ui.horizontal(|ui| {
                                                ui.spinner();
                                                ui.label(i18n::tr("Reading file properties…"));
                                            });
                                        }
                                    }
                                    }
                                    if mac_properties && properties_disclosure(ui, i18n::tr("More Info"), show_details) {
                                        new_properties_tab = Some(properties_tab ^ 4);
                                    }
                                    #[cfg(unix)]
                                    if let Some(Ok(snapshot)) = details.as_ref()
                                        && !snapshot.is_symlink
                                        && if tabbed_properties { show_general } else { show_details }
                                    {
                                        ui.separator();
                                        let name = if snapshot.is_dir {
                                            "Calculate folder size"
                                        } else {
                                            "Calculate SHA-256"
                                        };
                                        if ui
                                            .add_enabled(!analysis_busy, egui::Button::new(name))
                                            .clicked()
                                        {
                                            *analysis = None;
                                            requested_analysis = Some((path.clone(), *generation));
                                        }
                                        if analysis_busy {
                                            ui.horizontal(|ui| {
                                                ui.spinner();
                                                ui.label("Analysing in background…");
                                            });
                                        }
                                        if let Some(result) = analysis {
                                            match result {
                                                Ok(result) => {
                                                    ui.label(
                                                        egui::RichText::new(result.as_str()).monospace(),
                                                    );
                                                    if !snapshot.is_dir {
                                                        ui.horizontal(|ui| {
                                                            ui.label(i18n::tr("Verify SHA-256:"));
                                                            ui.add_sized(
                                                                [220.0, 22.0],
                                                                egui::TextEdit::singleline(
                                                                    verify_hash,
                                                                )
                                                                .hint_text("Paste expected hash…"),
                                                            );
                                                            let expected =
                                                                verify_hash.trim().to_ascii_lowercase();
                                                            if !expected.is_empty() {
                                                                let computed = result
                                                                    .split_whitespace()
                                                                    .find(|tok| {
                                                                        tok.len() == 64
                                                                            && tok.bytes().all(|b| {
                                                                                b.is_ascii_hexdigit()
                                                                            })
                                                                    })
                                                                    .map(str::to_ascii_lowercase);
                                                                if computed.as_deref()
                                                                    == Some(expected.as_str())
                                                                {
                                                                    ui.colored_label(
                                                                        Color32::from_rgb(
                                                                            38, 138, 62,
                                                                        ),
                                                                        "Match ✓",
                                                                    );
                                                                } else {
                                                                    ui.colored_label(
                                                                        Color32::from_rgb(
                                                                            176, 46, 43,
                                                                        ),
                                                                        "Mismatch ✗",
                                                                    );
                                                                }
                                                            }
                                                        });
                                                    }
                                                }
                                                Err(error) => {
                                                    ui.colored_label(Color32::RED, error.as_str());
                                                }
                                            }
                                        }
                                    }
                                    #[cfg(unix)]
                                    if mac_properties && properties_disclosure(ui, i18n::tr("Sharing & Permissions"), show_security) {
                                        new_properties_tab = Some(properties_tab ^ 2);
                                    }
                                    if let Some(Ok(snapshot)) = details.as_ref()
                                        && (show_security || show_xattr)
                                    {
                                        if show_security {
                                        if mac_properties {
                                            egui::Grid::new("properties_sharing")
                                                .num_columns(2)
                                                .spacing([18.0, 8.0])
                                                .show(ui, |ui| {
                                                    for (name, value) in &snapshot.lines {
                                                        if properties_line_tab(name) == 1 {
                                                            ui.label(format!("{name}:"));
                                                            ui.label(value);
                                                            ui.end_row();
                                                        }
                                                    }
                                                });
                                        }
                                        ui.separator();
                                        if snapshot.is_symlink {
                                            ui.label("Symlink permissions cannot be changed here.");
                                        }
                                        if !snapshot.is_symlink
                                            && let Ok(mut bits) =
                                                u32::from_str_radix(mode.trim(), 8)
                                            && bits <= 0o777
                                        {
                                            let mut changed_bits = false;
                                            egui::Grid::new("rwx_matrix")
                                                .num_columns(4)
                                                .spacing([12.0, 4.0])
                                                .show(ui, |ui| {
                                                    ui.strong("Permissions");
                                                    ui.strong("Read");
                                                    ui.strong("Write");
                                                    ui.strong("Exec");
                                                    ui.end_row();
                                                    for (row_label, shift) in [
                                                        ("Owner", 6u32),
                                                        ("Group", 3u32),
                                                        ("Others", 0u32),
                                                    ] {
                                                        ui.label(row_label);
                                                        for bit in [4u32, 2, 1] {
                                                            let mask = bit << shift;
                                                            let mut on = (bits & mask) != 0;
                                                            if ui.checkbox(&mut on, "").changed() {
                                                                if on {
                                                                    bits |= mask;
                                                                } else {
                                                                    bits &= !mask;
                                                                }
                                                                changed_bits = true;
                                                            }
                                                        }
                                                        ui.end_row();
                                                    }
                                                });
                                            if changed_bits {
                                                *mode = format!("{bits:03o}");
                                            }
                                        }
                                        if !snapshot.is_symlink && !snapshot.is_dir {
                                            use std::os::unix::fs::PermissionsExt;
                                            let raw_mode =
                                                snapshot.metadata.permissions().mode() & 0o777;
                                            let mut executable = (raw_mode & 0o111) != 0;
                                            if ui
                                                .checkbox(
                                                    &mut executable,
                                                    i18n::tr("Allow this file to run as a program"),
                                                )
                                                .changed()
                                            {
                                                let updated = if executable {
                                                    raw_mode | 0o111
                                                } else {
                                                    raw_mode & !0o111
                                                };
                                                *mode = format!("{updated:03o}");
                                                action = Some(Action::SetMode {
                                                    path: path.clone(),
                                                    mode: updated,
                                                    expected: snapshot.metadata.clone(),
                                                });
                                                dismiss = true;
                                            }
                                        }
                                        ui.horizontal(|ui| {
                                            ui.label("Mode (octal):");
                                            ui.add_sized([100.0, 25.0], egui::TextEdit::singleline(mode));
                                            let parsed = u32::from_str_radix(mode.trim(), 8)
                                                .ok()
                                                .filter(|number| *number <= 0o777);
                                            if ui
                                                .add_enabled(
                                                    parsed.is_some() && !snapshot.is_symlink,
                                                    egui::Button::new("Apply"),
                                                )
                                                .clicked()
                                            {
                                                action = Some(Action::SetMode {
                                                    path: path.clone(),
                                                    mode: parsed
                                                        .expect("button only enabled for valid mode"),
                                                    expected: snapshot.metadata.clone(),
                                                });
                                                dismiss = true;
                                            }
                                        });
                                        #[cfg(target_os = "linux")]
                                        ui.horizontal_wrapped(|ui| {
                                            use std::os::unix::fs::MetadataExt;
                                            ui.label("Owner UID:");
                                            ui.add_sized([84.0, 25.0], egui::TextEdit::singleline(owner));
                                            ui.label("Group GID:");
                                            ui.add_sized([84.0, 25.0], egui::TextEdit::singleline(group));
                                            let parsed = owner
                                                .trim()
                                                .parse::<u32>()
                                                .ok()
                                                .filter(|uid| *uid != u32::MAX)
                                                .zip(
                                                    group
                                                        .trim()
                                                        .parse::<u32>()
                                                        .ok()
                                                        .filter(|gid| *gid != u32::MAX),
                                                );
                                            let changed = parsed.is_some_and(|(uid, gid)| {
                                                uid != snapshot.metadata.uid()
                                                    || gid != snapshot.metadata.gid()
                                            });
                                            if ui
                                                .add_enabled(
                                                    changed && !snapshot.is_symlink,
                                                    egui::Button::new("Apply owner/group"),
                                                )
                                                .clicked()
                                            {
                                                let (uid, gid) =
                                                    parsed.expect("owner/group button requires valid IDs");
                                                action = Some(Action::SetOwnership {
                                                    path: path.clone(),
                                                    uid,
                                                    gid,
                                                    expected: snapshot.metadata.clone(),
                                                });
                                                dismiss = true;
                                            }
                                        });
                                        #[cfg(target_os = "linux")]
                                    ui.small("Ownership changes follow your account's Linux permissions; no sudo or privilege escalation.");
                                        #[cfg(target_os = "linux")]
                                    ui.vertical(|ui| {
                                        ui.separator();
                                        ui.label("Create a POSIX access ACL for one additional user:");
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label("User UID:");
                                            ui.add_sized([100.0, 25.0], egui::TextEdit::singleline(acl_user));
                                            ui.label("Rights (rwx):");
                                            ui.add_sized([75.0, 25.0], egui::TextEdit::singleline(acl_permissions));
                                        });
                                        let parsed = acl_user
                                            .trim()
                                            .parse::<u32>()
                                            .ok()
                                            .filter(|uid| *uid != u32::MAX)
                                            .zip(filesystem::parse_acl_rwx(acl_permissions));
                                        if ui
                                            .add_enabled(
                                                parsed.is_some() && !snapshot.is_symlink,
                                                egui::Button::new("Create ACL entry"),
                                            )
                                            .clicked()
                                        {
                                            let (uid, permissions) = parsed.expect("ACL button requires a valid UID and rights");
                                            action = Some(Action::CreateNamedUserAcl {
                                                path: path.clone(),
                                                uid,
                                                permissions,
                                                expected: snapshot.metadata.clone(),
                                            });
                                            dismiss = true;
                                        }
                                        ui.small("Creates an ACL only if none is found. Group rights are preserved. Avoid simultaneous ACL edits from other programs: Linux does not guarantee atomic no-replace for this attribute. Requires filesystem ACL support and ordinary Linux permissions.");
                                    });
                                        }
                                        if show_xattr {
                                        #[cfg(target_os = "linux")]
                                    ui.vertical(|ui| {
                                        ui.separator();
                                        ui.label("Add an extended attribute (existing values are never overwritten):");
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label("Name:");
                                            ui.add_sized([170.0, 25.0], egui::TextEdit::singleline(attribute_name));
                                            ui.label("Text value:");
                                            ui.add_sized([170.0, 25.0], egui::TextEdit::singleline(attribute_value));
                                        });
                                        let valid = attribute_name.starts_with("user.")
                                            && attribute_name.len() > 5
                                            && attribute_name.len() <= 255
                                            && !attribute_name.as_bytes().contains(&0)
                                            && attribute_value.len() <= 4096
                                            && !snapshot.is_symlink;
                                        if ui.add_enabled(valid, egui::Button::new("Create attribute")).clicked() {
                                            action = Some(Action::CreateUserAttribute {
                                                path: path.clone(),
                                                name: attribute_name.clone(),
                                                value: attribute_value.clone(),
                                                expected: snapshot.metadata.clone(),
                                            });
                                            dismiss = true;
                                        }
                                        ui.small("Only user.* names and up to 4 KiB of UTF-8 text. A conflicting attribute is left untouched.");
                                    });
                                        }
                                    }
                                });
                            ui.separator();
                            let label = if properties_skin.is_some() && !mac_properties { i18n::tr("OK") } else { i18n::tr("Close") };
                            if ui
                                .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.add_sized([75.0, 23.0], egui::Button::new(label)).clicked()
                                })
                                .inner
                            {
                                dismiss = true;
                            }
                        },
                    );
                }
            }
        }
        if let Some(tab) = new_properties_tab {
            self.properties_tab = tab;
        }
        if dismiss {
            self.paste_preview_cancel.store(true, Ordering::Relaxed);
            self.analysis_cancel.store(true, Ordering::Relaxed);
            self.duplicate_cancel.store(true, Ordering::Relaxed);
            self.open_with_cancel.store(true, Ordering::Relaxed);
            self.dialog = None;
        }
        if let Some(outcome) = theme_editor_outcome {
            match outcome {
                theme_editor::Outcome::Close => self.dialog = None,
                theme_editor::Outcome::Activate { path, theme } => {
                    self.config.follow_rice = false;
                    self.config.theme = theme.id.clone();
                    self.config.custom_theme_file = Some(path.clone());
                    self.theme = *theme;
                    self.theme.native = false;
                    self.theme_file = Some(path.clone());
                    self.theme_file_state = None;
                    self.theme_reload_pending = None;
                    self.theme.apply(context);
                    self.dirty_config = true;
                    self.dialog = None;
                    self.status = Some((format!("Saved and activated {}", path.display()), false));
                }
            }
        }
        if let Some((desktop_id, path)) = open_with_launch {
            self.status = Some((format!("Launching with {desktop_id}…"), false));
            launch::launch_with(desktop_id, path, self.launch_sender.clone());
        }
        if let Some((mime, desktop_id)) = open_with_set_default {
            self.status = Some(match open_with::set_default(&mime, &desktop_id) {
                Ok(()) => (format!("Set {desktop_id} as default for {mime}"), false),
                Err(error) => (error, true),
            });
        }
        if let Some(pattern) = select_pattern_apply {
            self.select_by_pattern(&pattern);
        }
        if trash_reload {
            self.reload_trash_browser();
        }
        if let Some(ids) = trash_restore {
            self.restore_trash_items(ids);
        }
        if let Some(ids) = trash_purge {
            self.purge_trash_items(ids);
        }
        if trash_empty {
            self.empty_trash();
        }
        if let Some((editing, custom)) = custom_action_save {
            if let Some(idx) = editing {
                if let Some(slot) = self.config.custom_actions.get_mut(idx) {
                    *slot = custom;
                    self.dirty_config = true;
                    self.status = Some(("Custom action updated".into(), false));
                }
            } else if self.config.custom_actions.len() < custom_actions::MAX_CUSTOM_ACTIONS {
                self.config.custom_actions.push(custom);
                self.dirty_config = true;
                self.status = Some(("Custom action added".into(), false));
            } else {
                self.status = Some((
                    format!(
                        "At most {} custom actions are supported",
                        custom_actions::MAX_CUSTOM_ACTIONS
                    ),
                    true,
                ));
            }
        }
        if let Some(idx) = custom_action_delete
            && idx < self.config.custom_actions.len()
        {
            self.config.custom_actions.remove(idx);
            self.dirty_config = true;
            self.status = Some(("Custom action removed".into(), false));
        }
        if let Some(path) = open_with_portal {
            let sender = self.portal_sender.clone();
            let context = context.clone();
            self.status = Some(("Requesting desktop app chooser…".into(), false));
            thread::spawn(move || {
                let result = portal::choose_application(&path);
                let _ = sender.send(result);
                context.request_repaint();
            });
        }
        if let Some((path, generation)) = requested_analysis {
            self.start_deep_analysis(path, generation);
        }
        if let Some((clipboard, destination, conflict, rules)) = refresh_paste_preview {
            let generation = self.request_paste_preview(&clipboard, &destination, conflict, &rules);
            if let Some(Dialog::PasteOptions {
                preview_generation,
                preview,
                ..
            }) = self.dialog.as_mut()
            {
                *preview_generation = generation;
                *preview = None;
            }
        }
        if let Some((target_uri, rename, name)) = remote_name_commit {
            let result = if rename {
                volume::rename_remote(&target_uri, &name)
                    .map(|_| format!("Renamed remote item to {name}"))
            } else {
                volume::create_remote_folder(&target_uri, &name)
                    .map(|_| format!("Created remote folder {name}"))
            };
            match result {
                Ok(message) => {
                    self.status = Some((message, false));
                    self.scan(self.active);
                }
                Err(error) => {
                    self.status = Some((error.to_string(), true));
                }
            }
        }
        if let Some(uri) = remote_trash_commit {
            match volume::trash_remote(&uri) {
                Ok(()) => {
                    self.status = Some(("Moved remote item to Trash".into(), false));
                    self.scan(self.active);
                }
                Err(error) => {
                    self.status = Some((error.to_string(), true));
                }
            }
        }
        if let Some(action) = action {
            if let Action::Copy { sources, .. }
            | Action::CopyWithRules { sources, .. }
            | Action::Move { sources, .. }
            | Action::MoveWithRules { sources, .. } = &action
            {
                self.clipboard = Some(Clipboard {
                    paths: sources.clone(),
                    cut: matches!(&action, Action::Move { .. } | Action::MoveWithRules { .. }),
                });
            }
            self.run_action(action);
        }
    }
}

impl Drop for Explorer {
    fn drop(&mut self) {
        self.paste_preview_cancel.store(true, Ordering::Relaxed);
        self.analysis_cancel.store(true, Ordering::Relaxed);
        self.duplicate_cancel.store(true, Ordering::Relaxed);
        self.open_with_cancel.store(true, Ordering::Relaxed);
        volume::clear_password(&mut self.volume_connect_password);
        volume::clear_password(&mut self.volume_unlock_password);
        volume::clear_password(&mut self.remote_upload_password);
        self.remote_upload_cancel.store(true, Ordering::Relaxed);
        self.discovery_cancel.store(true, Ordering::Relaxed);
        // Drain pending completion records before exiting. A stalled XDG
        // state mount must never trap the desktop in an unbounded close.
        self.history_sender.take();
        if let Some(done) = self.history_done_receiver.take() {
            let _ = done.recv_timeout(Duration::from_secs(2));
        }
        self.config_writer.finish();
    }
}

impl eframe::App for Explorer {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        if self.native_skin().is_some() {
            // Rounded corners let the desktop shine through.
            return [0.0; 4];
        }
        let mut color = visuals.window_fill().to_opaque().to_normalized_gamma_f32();
        color[3] = 1.0;
        color
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if std::mem::take(&mut self.release_primary) {
            push_release(raw_input);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Join the Wayland queue worker while winit's display is still alive.
        self.wayland_drag = None;
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let context = ui.ctx().clone();
        if !self.wayland_drag_probed {
            self.wayland_drag_probed = true;
            self.wayland_drag = crate::wayland_drag::WaylandDragSource::attach(frame, &context);
        }
        self.poll_background(&context);
        self.poll_desktop(&context);
        self.follow_system_scheme(&context);
        if self.theme_watch_path != self.theme_file {
            // Dropping the old watcher stops its worker after at most 500 ms.
            self.theme_watcher = None;
            self.theme_watch_path = self.theme_file.clone();
            self.theme_watcher = self
                .theme_file
                .as_deref()
                .and_then(|path| theme_events::Watcher::start(path, &context));
        }
        if self
            .theme_watcher
            .as_ref()
            .is_some_and(theme_events::Watcher::changed)
        {
            // The event itself is evidence of a change; don't depend on a
            // network/filesystem's inode or timestamp precision here.
            self.reload_theme_file(&context, true);
        }
        if self.theme_file.is_some()
            && self.theme_last_check.elapsed()
                >= profile_poll_interval(
                    self.theme_watcher
                        .as_ref()
                        .is_some_and(theme_events::Watcher::active),
                )
        {
            self.theme_last_check = Instant::now();
            self.reload_theme_file(&context, false);
        }
        for index in 0..self.tabs.len() {
            if self.tabs[index]
                .search_pending
                .is_some_and(|when| when.elapsed() >= SEARCH_DEBOUNCE)
            {
                self.tabs[index].search_pending = None;
                if self.tabs[index].remote_uri.is_some()
                    || self.tabs[index].recursive_search
                    || self.tabs[index].content_search
                {
                    self.scan(index);
                } else {
                    self.rebuild_visible(index);
                }
            }
        }
        let all_local_watched = self.dir_watcher.as_ref().is_some_and(|watcher| {
            self.tabs
                .iter()
                .filter(|tab| tab.remote_uri.is_none() && !native::is_computer(&tab.path))
                .all(|tab| watcher.is_watching(&tab.path))
        });
        if !self.refresh_in_flight
            && self.last_refresh_check.elapsed()
                >= periodic_refresh_interval(
                    context.input(|input| input.focused),
                    all_local_watched,
                )
        {
            let folders: Vec<_> = self
                .tabs
                .iter()
                .filter(|tab| tab.remote_uri.is_none() && !native::is_computer(&tab.path))
                .map(|tab| (tab.id, tab.path.clone()))
                .collect();
            self.refresh_in_flight = true;
            self.start_inventory(folders, &context);
            self.last_refresh_check = Instant::now();
        }
        // Live Linux inotify auto-refresh for the active local directory.
        let active_local = (self.current().remote_uri.is_none()
            && !native::is_computer(&self.current().path))
        .then(|| self.current().path.clone());
        match active_local {
            Some(path) => {
                if self
                    .dir_watcher
                    .as_ref()
                    .is_none_or(|watcher| watcher.path() != path.as_path())
                {
                    self.dir_watcher = dir_watch::DirWatcher::start(&path, &context);
                }
                if self
                    .dir_watcher
                    .as_ref()
                    .is_some_and(dir_watch::DirWatcher::take_changed)
                    && !self.current().loading
                {
                    self.scan(self.active);
                }
            }
            None => {
                self.dir_watcher = None;
            }
        }
        // Desktop shortcuts must not mutate the directory or switch tabs
        // behind a network login, mount confirmation, discovery or recovery
        // window. These windows own keyboard focus until dismissed.
        if self.dialog.is_none()
            && self.archive_dialog.is_none()
            && !self.volume_connect_open
            && self.volume_unlock_target.is_none()
            && !self.remote_upload_open
            && self.volume_confirm.is_none()
            && !self.discovery_open
            && !self.recovery_open
        {
            self.keyboard(&context);
            let (mouse_back, mouse_forward, wheel_zoom) = context.input(|input| {
                let back = input.pointer.button_clicked(egui::PointerButton::Extra1);
                let forward = input.pointer.button_clicked(egui::PointerButton::Extra2);
                let zoom = if input.modifiers.command && input.smooth_scroll_delta.y.abs() > 0.0 {
                    if input.smooth_scroll_delta.y > 0.0 {
                        0.1_f32
                    } else {
                        -0.1_f32
                    }
                } else {
                    0.0
                };
                (back, forward, zoom)
            });
            if mouse_back {
                self.navigation_command(NavigationCommand::Back);
            }
            if mouse_forward {
                self.navigation_command(NavigationCommand::Forward);
            }
            if wheel_zoom.abs() > f32::EPSILON {
                self.adjust_zoom(wheel_zoom);
            }
        }
        // Start registration before tabs, breadcrumbs and the sidebar paint.
        // Clearing here used to discard all those targets before hit testing.
        self.drop_areas.clear();
        self.drop_targets_active = context.input(|input| {
            // A native drag can come back and drop onto RiceField itself; it
            // needs the same folder targets as an internal drag.
            needs_drop_targets(
                self.drag_files.is_some() || self.native_drag.is_some(),
                !input.raw.hovered_files.is_empty(),
                !input.raw.dropped_files.is_empty(),
            )
        });
        self.native_sync(&context);
        if let Some(skin) = self.native_skin() {
            self.native_shell(ui, skin);
        } else {
            self.chrome_region(ui, true);
            self.recovery_banner(ui);
            self.transfer_strip(ui);
            if self.theme.shell.status_bar.unwrap_or(true) {
                self.status_bar(ui);
            }
            self.chrome_region(ui, false);
            self.sidebar(ui);
            self.preview_panel(ui);
            self.main_panel(ui);
        }
        self.thumbnails.dispatch();
        self.thumbnails.release_idle_cache();
        self.quick_look_window(&context);
        self.paint_drag_feedback(&context);
        self.finish_drag(&context, frame);
        self.accept_external_drop(&context);
        self.dialogs(&context);
        self.archive_window(&context);
        self.volume_dialog(&context);
        self.remote_upload_dialog(&context);
        self.network_browser(&context);
        self.recovery_dialog(&context);
        self.transfer_dialog(&context);
        if self.dirty_config && self.session_owner {
            if let Err(error) = self.config_writer.request(&self.config) {
                self.status = Some((format!("Cannot save preferences: {error}"), true));
            } else {
                self.dirty_config = false;
            }
        }
        let waiting_for_preview = matches!(
            &self.dialog,
            Some(Dialog::PasteOptions { preview: None, .. })
        );
        let waiting_for_properties =
            matches!(&self.dialog, Some(Dialog::Properties { details: None, .. }));
        let waiting_for_duplicates =
            matches!(&self.dialog, Some(Dialog::Duplicates { result: None, .. }));
        let waiting_for_open_with =
            matches!(&self.dialog, Some(Dialog::OpenWith { apps: None, .. }));
        let idle_delay = if self.busy
            || self
                .archive_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.running)
            || self.volume_busy
            || waiting_for_preview
            || waiting_for_properties
            || waiting_for_duplicates
            || waiting_for_open_with
            || self.folder_tree.has_pending()
            || self.thumbnails.has_pending()
            || self.remote_download_busy
            || self.tabs.iter().any(|tab| tab.loading || tab.view_pending)
        {
            Duration::from_millis(90)
        } else {
            Duration::from_secs(3)
        };
        let delay = next_search_repaint_delay(&self.tabs, Instant::now())
            .map_or(idle_delay, |search_delay| search_delay.min(idle_delay));
        context.request_repaint_after(delay);
    }
}

#[cfg(test)]
mod tests {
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
        resolve_split_tabs, retain_visible_selection, retry_unstarted_items,
        transfer_progress_details,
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
            recovery_notice_digest(vec!["upload:id-1".into(), "local:id-2:Prepared".into()])
                .unwrap();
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
            recovery_notice_digest(vec!["upload:id-1".into(), "local:id-2:Published".into()])
                .unwrap();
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
        assert!(
            project_local_view(&[], &names, "", false, &config, &AtomicBool::new(true)).is_none()
        );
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
}
