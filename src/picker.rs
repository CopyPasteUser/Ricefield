//! Standalone RiceField file picker. The portal invokes this as a short-lived,
//! isolated UI process and exchanges bounded TOML over stdin/stdout.
//! It never writes selected files or changes Explorer's saved sessions.

use crate::{
    app::native::Skin,
    config, filesystem,
    theme::{Theme, contrast_ratio},
};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    io::{self, Read},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::SystemTime,
};

mod phantom;

#[derive(Debug, Clone, Deserialize)]
struct Filter {
    name: String,
    #[serde(default)]
    rules: Vec<(u32, String)>,
}

#[derive(Debug, Clone, Deserialize)]
struct Choice {
    id: String,
    label: String,
    #[serde(default)]
    options: Vec<(String, String)>,
    selected: String,
}

#[derive(Debug, Deserialize)]
struct Request {
    mode: String,
    title: String,
    #[serde(default)]
    accept_label: String,
    #[serde(default)]
    multiple: bool,
    #[serde(default)]
    directory: bool,
    #[serde(default)]
    folder: String,
    #[serde(default)]
    current_name: String,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    filters: Vec<Filter>,
    #[serde(default)]
    selected_filter: Option<usize>,
    #[serde(default)]
    choices: Vec<Choice>,
}

#[derive(Serialize)]
struct Selection {
    id: String,
    value: String,
}

#[derive(Serialize)]
struct Reply {
    uris: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_filter: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    selections: Vec<Selection>,
}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    directory: bool,
    name: String,
    size: u64,
    modified: Option<SystemTime>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortBy {
    Name,
    Size,
    Modified,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
        && name.len() <= 255
}

fn is_previewable_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico"
            )
        })
}

fn file_uri(path: &Path) -> Result<String, String> {
    if !path.is_absolute() {
        return Err("File picker requires an absolute path".into());
    }
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'/' | b'-' | b'_' | b'.' | b'~') {
            uri.push(char::from(*byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    Ok(uri)
}

fn initial_folder(uri: &str) -> PathBuf {
    let candidate = if uri.is_empty() {
        PathBuf::new()
    } else {
        match crate::location::Location::parse(uri.into()) {
            Ok(crate::location::Location::Local(path)) if path.is_absolute() => path,
            _ => PathBuf::new(),
        }
    };
    if candidate.is_dir() {
        candidate
    } else {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_dir())
            .unwrap_or_else(|| PathBuf::from("/"))
    }
}

// Match the common GPattern-compatible *, ? patterns case-insensitively on
// UTF-8 lowercase strings so camera photos like IMG_001.JPG match *.jpg.
fn wildcard(pattern: &str, name: &str) -> bool {
    let pattern_lower = pattern.to_lowercase();
    let name_lower = name.to_lowercase();
    let (p, n) = (pattern_lower.as_bytes(), name_lower.as_bytes());
    let (mut i, mut j, mut star, mut after_star) = (0, 0, None, 0);
    while j < n.len() {
        if i < p.len() && (p[i] == b'?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == b'*' {
            star = Some(i);
            i += 1;
            after_star = j;
        } else if let Some(last_star) = star {
            i = last_star + 1;
            after_star += 1;
            j = after_star;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == b'*' {
        i += 1;
    }
    i == p.len()
}

fn mime_globs() -> &'static HashMap<String, Vec<String>> {
    static GLOBS: OnceLock<HashMap<String, Vec<String>>> = OnceLock::new();
    GLOBS.get_or_init(|| {
        let mut result: HashMap<String, Vec<String>> = HashMap::new();
        for source in ["/usr/share/mime/globs2", "/usr/local/share/mime/globs2"] {
            let Ok(data) = std::fs::read_to_string(source) else {
                continue;
            };
            for line in data.lines() {
                let mut parts = line.splitn(4, ':');
                if let (Some(_weight), Some(mime), Some(pattern)) =
                    (parts.next(), parts.next(), parts.next())
                {
                    result
                        .entry(mime.to_owned())
                        .or_default()
                        .push(pattern.to_owned());
                }
            }
        }
        result
    })
}

fn matches_filter(name: &str, filter: &Filter) -> bool {
    if filter.rules.is_empty() {
        return true;
    }
    filter.rules.iter().any(|(kind, value)| match kind {
        0 => wildcard(value, name),
        1 => mime_globs().iter().any(|(mime, globs)| {
            (mime == value
                || value
                    .strip_suffix("/*")
                    .is_some_and(|family| mime.starts_with(&format!("{family}/"))))
                && globs.iter().any(|pattern| wildcard(pattern, name))
        }),
        _ => false,
    })
}

fn validate_request(request: &Request) -> Result<(), String> {
    if !matches!(request.mode.as_str(), "open" | "save" | "save_files") {
        return Err("Unknown picker mode".into());
    }
    if request.filters.len() > 64 || request.choices.len() > 32 {
        return Err("Too many picker controls".into());
    }
    if request.mode == "save_files"
        && (request.files.is_empty()
            || request.files.len() > 128
            || request.files.iter().any(|name| !valid_name(name)))
    {
        return Err("Invalid SaveFiles filenames".into());
    }
    Ok(())
}

struct Picker {
    request: Request,
    folder: PathBuf,
    address: String,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    places: Vec<(&'static str, PathBuf)>,
    bookmarks: Vec<PathBuf>,
    volumes: Vec<filesystem::MountedVolume>,
    entries: Vec<Entry>,
    selected: BTreeSet<PathBuf>,
    last_selected: Option<usize>,
    file_name: String,
    search_query: String,
    show_hidden: bool,
    sort_by: SortBy,
    sort_desc: bool,
    current_filter: usize,
    choice_values: Vec<String>,
    message: String,
    overwrite_pending: Option<PathBuf>,
    new_folder_open: bool,
    new_folder_name: String,
    focus_address: bool,
    editing_address: bool,
    focus_search: bool,
    focus_new_folder: bool,
    theme: Theme,
    preview_path: Option<PathBuf>,
    preview_texture: Option<egui::TextureHandle>,
    preview_dimensions: Option<(u32, u32)>,
    /// The keyboard moved the selection: scroll it into view once.
    reveal_selected: bool,
    /// Offset and height of the visible part of the list, one frame old.
    list_view: (f32, f32),
    /// The compositor took over a window move or resize and keeps the release.
    release_primary: bool,
}

impl Picker {
    fn new(request: Request, bookmarks: Vec<PathBuf>, theme: Theme) -> Self {
        let folder = initial_folder(&request.folder);
        let current_filter = request
            .selected_filter
            .unwrap_or(0)
            .min(request.filters.len().saturating_sub(1));
        let choice_values = request
            .choices
            .iter()
            .map(|choice| {
                if choice.options.is_empty() && choice.selected.is_empty() {
                    "false".to_owned()
                } else {
                    choice.selected.clone()
                }
            })
            .collect();
        let file_name = request.current_name.clone();
        let places = config::sidebar_places();
        let volumes = filesystem::mounted_volumes();
        let mut picker = Self {
            request,
            address: folder.to_string_lossy().into_owned(),
            folder,
            back: Vec::new(),
            forward: Vec::new(),
            places,
            bookmarks,
            volumes,
            entries: Vec::new(),
            selected: BTreeSet::new(),
            last_selected: None,
            file_name,
            search_query: String::new(),
            show_hidden: false,
            sort_by: SortBy::Name,
            sort_desc: false,
            current_filter,
            choice_values,
            message: String::new(),
            overwrite_pending: None,
            new_folder_open: false,
            new_folder_name: String::new(),
            focus_address: false,
            editing_address: false,
            focus_search: false,
            focus_new_folder: false,
            theme,
            preview_path: None,
            preview_texture: None,
            preview_dimensions: None,
            reveal_selected: false,
            list_view: (0.0, f32::INFINITY),
            release_primary: false,
        };
        picker.refresh();
        picker
    }

    fn update_image_preview(&mut self, ctx: &egui::Context) {
        let target = if self.selected.len() == 1 {
            self.selected
                .iter()
                .next()
                .filter(|path| is_previewable_image(path))
                .cloned()
        } else {
            None
        };
        if target == self.preview_path {
            return;
        }
        self.preview_path = target.clone();
        self.preview_texture = None;
        self.preview_dimensions = None;
        let Some(path) = target else {
            return;
        };
        let Ok(meta) = std::fs::metadata(&path) else {
            return;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > 16 * 1024 * 1024 {
            return;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let Ok(img) = image::load_from_memory(&bytes) else {
            return;
        };
        let dims = (img.width(), img.height());
        let thumb = img.thumbnail(240, 240).to_rgba8();
        let size = [thumb.width() as usize, thumb.height() as usize];
        let color = egui::ColorImage::from_rgba_unmultiplied(size, thumb.as_raw());
        self.preview_texture =
            Some(ctx.load_texture("picker_image_preview", color, egui::TextureOptions::LINEAR));
        self.preview_dimensions = Some(dims);
    }

    /// Mounted drives worth a row: the root is among the places, and the bare
    /// GVfs mount only holds the shares listed beside it.
    fn shown_volumes(&self) -> impl Iterator<Item = &filesystem::MountedVolume> {
        self.volumes
            .iter()
            .filter(|volume| volume.path != Path::new("/") && !volume.path.ends_with("gvfs"))
    }

    fn folder_mode(&self) -> bool {
        self.request.directory || self.request.mode == "save_files"
    }

    fn navigate_internal(&mut self, path: PathBuf, record_history: bool) {
        if !path.is_dir() {
            self.message = "Folder is not accessible".into();
            return;
        }
        if record_history && path != self.folder {
            self.back.push(self.folder.clone());
            if self.back.len() > 64 {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        self.folder = path;
        self.address = self.folder.to_string_lossy().into_owned();
        self.selected.clear();
        self.last_selected = None;
        self.overwrite_pending = None;
        self.message.clear();
        self.refresh();
    }

    fn navigate(&mut self, path: PathBuf) {
        self.navigate_internal(path, true);
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.back.pop() {
            self.forward.push(self.folder.clone());
            self.navigate_internal(prev, false);
        }
    }

    fn go_forward(&mut self) {
        if let Some(next) = self.forward.pop() {
            self.back.push(self.folder.clone());
            self.navigate_internal(next, false);
        }
    }

    fn create_new_folder(&mut self) -> Result<(), String> {
        let name = self.new_folder_name.trim().to_owned();
        if !valid_name(&name) {
            return Err("Enter a valid folder name without slashes".into());
        }
        let target = self.folder.join(&name);
        if target.exists() {
            return Err(format!("'{name}' already exists"));
        }
        std::fs::create_dir(&target).map_err(|error| format!("Cannot create folder: {error}"))?;
        self.new_folder_open = false;
        self.new_folder_name.clear();
        self.navigate(target);
        Ok(())
    }

    fn sort_entries(&mut self) {
        let sort_by = self.sort_by;
        let desc = self.sort_desc;
        self.entries.sort_by(|a, b| {
            let ord = b.directory.cmp(&a.directory).then_with(|| match sort_by {
                SortBy::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortBy::Size => a
                    .size
                    .cmp(&b.size)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
                SortBy::Modified => a
                    .modified
                    .cmp(&b.modified)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            });
            if a.directory == b.directory && desc {
                ord.reverse()
            } else {
                ord
            }
        });
    }

    fn refresh(&mut self) {
        self.entries.clear();
        let needle = self.search_query.trim().to_lowercase();
        match std::fs::read_dir(&self.folder) {
            Ok(items) => {
                for item in items.take(5000) {
                    let Ok(item) = item else { continue };
                    let path = item.path();
                    let name = item.file_name().to_string_lossy().into_owned();
                    if !self.show_hidden && name.starts_with('.') {
                        continue;
                    }
                    if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                        continue;
                    }
                    let Ok(kind) = item.file_type() else {
                        continue;
                    };
                    let directory = kind.is_dir() || (kind.is_symlink() && path.is_dir());
                    if !directory && !kind.is_file() && !kind.is_symlink() {
                        continue;
                    }
                    if !directory && self.folder_mode() {
                        continue;
                    }
                    if !directory
                        && !self.request.filters.is_empty()
                        && !matches_filter(&name, &self.request.filters[self.current_filter])
                    {
                        continue;
                    }
                    let meta = item.metadata().ok();
                    self.entries.push(Entry {
                        path,
                        directory,
                        name,
                        size: meta.as_ref().map_or(0, std::fs::Metadata::len),
                        modified: meta.and_then(|m| m.modified().ok()),
                    });
                }
                self.sort_entries();
            }
            Err(error) => self.message = format!("Cannot list directory: {error}"),
        }
    }

    fn select_index(&mut self, idx: usize, modifiers: egui::Modifiers) {
        let Some(entry) = self.entries.get(idx).cloned() else {
            return;
        };
        if entry.directory && !self.folder_mode() {
            self.selected.clear();
            self.selected.insert(entry.path);
            self.last_selected = Some(idx);
            return;
        }
        if self.request.multiple && modifiers.shift {
            let anchor = self
                .last_selected
                .unwrap_or(idx)
                .min(self.entries.len() - 1);
            let (start, end) = if anchor <= idx {
                (anchor, idx)
            } else {
                (idx, anchor)
            };
            self.selected.clear();
            for item in &self.entries[start..=end] {
                if self.folder_mode() || !item.directory {
                    self.selected.insert(item.path.clone());
                }
            }
            self.last_selected = Some(idx);
        } else if self.request.multiple && modifiers.command {
            if !self.selected.remove(&entry.path) {
                self.selected.insert(entry.path);
            }
            self.last_selected = Some(idx);
        } else {
            self.selected.clear();
            self.selected.insert(entry.path);
            self.last_selected = Some(idx);
            if self.request.mode == "save" && !entry.directory {
                self.file_name = entry.name;
                self.overwrite_pending = None;
            }
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let target = match self.last_selected {
            Some(idx) => {
                (idx as isize + delta).clamp(0, (self.entries.len() - 1) as isize) as usize
            }
            None => {
                if delta >= 0 {
                    0
                } else {
                    self.entries.len() - 1
                }
            }
        };
        self.select_index(target, egui::Modifiers::default());
        self.reveal_selected = true;
    }

    /// The main button and Enter: step into a selected folder, else answer.
    fn accept(&mut self, ctx: &egui::Context) {
        if self.request.mode == "open"
            && !self.folder_mode()
            && self.selected.len() == 1
            && let Some(path) = self.selected.iter().next().cloned()
            && path.is_dir()
        {
            self.navigate(path);
        } else {
            self.choose(ctx);
        }
    }

    fn choose(&mut self, ctx: &egui::Context) {
        match self.build_reply() {
            Ok(reply) => {
                if let Ok(text) = toml::to_string(&reply) {
                    print!("{text}");
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    self.message = "Cannot encode selection".into();
                }
            }
            Err(error) => self.message = error,
        }
    }

    /// Extra options the calling app asked for: check boxes and lists.
    fn choice_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (idx, choice) in self.request.choices.iter().enumerate() {
                if choice.options.is_empty() {
                    let mut selected = self.choice_values[idx] == "true";
                    if ui.checkbox(&mut selected, &choice.label).changed() {
                        self.choice_values[idx] = selected.to_string();
                    }
                } else {
                    egui::ComboBox::from_label(&choice.label)
                        .selected_text(
                            choice
                                .options
                                .iter()
                                .find(|(value, _)| value == &self.choice_values[idx])
                                .map(|(_, label)| label.as_str())
                                .unwrap_or("Choose"),
                        )
                        .show_ui(ui, |ui| {
                            for (value, label) in &choice.options {
                                ui.selectable_value(
                                    &mut self.choice_values[idx],
                                    value.clone(),
                                    label,
                                );
                            }
                        });
                }
            }
        });
    }

    fn build_reply(&mut self) -> Result<Reply, String> {
        let paths = match self.request.mode.as_str() {
            "save" => {
                if !valid_name(&self.file_name) {
                    return Err("Enter a valid filename".into());
                }
                let path = self.folder.join(&self.file_name);
                if path.exists() && path.is_dir() {
                    return Err("Cannot overwrite a directory".into());
                }
                if path.exists() && self.overwrite_pending.as_ref() != Some(&path) {
                    self.overwrite_pending = Some(path);
                    return Err(
                        "File exists. Click Replace to confirm (no file is changed yet).".into(),
                    );
                }
                vec![path]
            }
            "save_files" => {
                let destination = self
                    .selected
                    .iter()
                    .next()
                    .filter(|path| path.is_dir())
                    .unwrap_or(&self.folder);
                if !destination.is_dir() {
                    return Err("Choose a valid destination folder".into());
                }
                let paths = self
                    .request
                    .files
                    .iter()
                    .map(|name| destination.join(name))
                    .collect::<Vec<_>>();
                if paths.iter().any(|path| path.exists()) {
                    return Err(
                        "Destination contains a requested filename. Choose another folder.".into(),
                    );
                }
                paths
            }
            _ if self.folder_mode() => {
                if self.selected.is_empty() {
                    vec![self.folder.clone()]
                } else {
                    self.selected
                        .iter()
                        .filter(|path| path.is_dir())
                        .cloned()
                        .collect()
                }
            }
            _ => self
                .selected
                .iter()
                .filter(|path| path.is_file())
                .cloned()
                .collect(),
        };
        if paths.is_empty() {
            return Err("Choose at least one file".into());
        }
        if !self.request.multiple && self.request.mode == "open" && paths.len() != 1 {
            return Err("Select one item".into());
        }
        let uris = paths
            .iter()
            .map(|path| file_uri(path))
            .collect::<Result<Vec<_>, _>>()?;
        let selections = self
            .request
            .choices
            .iter()
            .zip(&self.choice_values)
            .map(|(choice, value)| Selection {
                id: choice.id.clone(),
                value: value.clone(),
            })
            .collect();
        Ok(Reply {
            uris,
            selected_filter: (!self.request.filters.is_empty()).then_some(self.current_filter),
            selections,
        })
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let (
            esc,
            ctrl_l,
            ctrl_f,
            ctrl_h,
            ctrl_n,
            refresh,
            alt_left,
            alt_right,
            alt_up,
            backspace,
            up,
            down,
            home,
            end,
            enter,
        ) = ctx.input(|input| {
            let m = input.modifiers;
            (
                input.key_pressed(egui::Key::Escape),
                m.command && input.key_pressed(egui::Key::L),
                m.command && input.key_pressed(egui::Key::F),
                m.command && input.key_pressed(egui::Key::H),
                m.command && input.key_pressed(egui::Key::N),
                input.key_pressed(egui::Key::F5) || (m.command && input.key_pressed(egui::Key::R)),
                m.alt && input.key_pressed(egui::Key::ArrowLeft),
                m.alt && input.key_pressed(egui::Key::ArrowRight),
                m.alt && input.key_pressed(egui::Key::ArrowUp),
                !typing && input.key_pressed(egui::Key::Backspace),
                !typing && input.key_pressed(egui::Key::ArrowUp),
                !typing && input.key_pressed(egui::Key::ArrowDown),
                !typing && input.key_pressed(egui::Key::Home),
                !typing && input.key_pressed(egui::Key::End),
                !typing && input.key_pressed(egui::Key::Enter),
            )
        });
        if esc {
            if self.new_folder_open {
                self.new_folder_open = false;
                self.new_folder_name.clear();
            } else if self.editing_address {
                self.editing_address = false;
                self.address = self.folder.to_string_lossy().into_owned();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        if ctrl_l {
            self.editing_address = true;
            self.focus_address = true;
        }
        if ctrl_f {
            self.focus_search = true;
        }
        if ctrl_h {
            self.show_hidden = !self.show_hidden;
            self.refresh();
        }
        if ctrl_n {
            self.new_folder_open = true;
            self.focus_new_folder = true;
        }
        if refresh {
            self.refresh();
        }
        if alt_left {
            self.go_back();
        }
        if alt_right {
            self.go_forward();
        }
        if (alt_up || backspace)
            && let Some(parent) = self.folder.parent()
        {
            self.navigate(parent.to_path_buf());
        }
        if up {
            self.move_selection(-1);
        }
        if down {
            self.move_selection(1);
        }
        if home && !self.entries.is_empty() {
            self.select_index(0, egui::Modifiers::default());
            self.reveal_selected = true;
        }
        if end && !self.entries.is_empty() {
            self.select_index(self.entries.len() - 1, egui::Modifiers::default());
            self.reveal_selected = true;
        }
        if enter {
            if self.selected.len() == 1
                && let Some(path) = self.selected.iter().next().cloned()
                && path.is_dir()
                && !self.folder_mode()
            {
                self.navigate(path);
            } else {
                self.choose(ctx);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum PickerSidebarIcon {
    Home,
    Folder,
    Bookmark,
    Drive,
}

fn picker_sidebar_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    active: bool,
    icon: PickerSidebarIcon,
) -> egui::Response {
    let radius = theme.metrics.rounding.clamp(4, 10);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(80.0), 28.0),
        egui::Sense::click(),
    );
    let p = ui.painter().with_clip_rect(rect);
    if active || response.hovered() || response.has_focus() {
        p.rect_filled(
            rect.shrink(1.0),
            radius,
            if active {
                theme.palette.selection()
            } else {
                theme.palette.panel()
            },
        );
    }
    if active {
        p.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rect.left() + 2.0, rect.top() + 5.0),
                egui::pos2(rect.left() + 5.0, rect.bottom() - 5.0),
            ),
            2,
            theme.palette.accent(),
        );
    }
    let c = egui::pos2(rect.left() + 19.0, rect.center().y);
    let ink = if active {
        on_selection(theme, theme.palette.accent())
    } else {
        theme.palette.muted()
    };
    match icon {
        PickerSidebarIcon::Home => {
            p.add(egui::Shape::convex_polygon(
                vec![
                    c + egui::vec2(-6.5, -0.5),
                    c + egui::vec2(0.0, -6.5),
                    c + egui::vec2(6.5, -0.5),
                ],
                ink,
                egui::Stroke::NONE,
            ));
            p.rect_filled(
                egui::Rect::from_min_max(c + egui::vec2(-4.5, -0.5), c + egui::vec2(4.5, 6.0)),
                1,
                ink,
            );
        }
        PickerSidebarIcon::Folder => {
            p.rect_filled(
                egui::Rect::from_min_max(c + egui::vec2(-6.5, -4.5), c + egui::vec2(-1.0, -2.0)),
                1,
                ink,
            );
            p.rect_filled(
                egui::Rect::from_min_max(c + egui::vec2(-6.5, -2.2), c + egui::vec2(6.5, 5.5)),
                2,
                ink,
            );
        }
        PickerSidebarIcon::Bookmark => {
            p.circle_filled(c, 5.0, egui::Color32::from_rgb(232, 178, 52));
            p.circle_filled(c, 2.0, egui::Color32::WHITE);
        }
        PickerSidebarIcon::Drive => {
            p.rect_stroke(
                egui::Rect::from_min_max(c + egui::vec2(-6.5, -4.0), c + egui::vec2(6.5, 4.5)),
                2,
                egui::Stroke::new(1.5, ink),
                egui::StrokeKind::Inside,
            );
            p.circle_filled(c + egui::vec2(3.2, 1.5), 1.3, ink);
        }
    }
    p.text(
        egui::pos2(rect.left() + 33.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.5),
        if active {
            on_selection(theme, theme.palette.text())
        } else {
            theme.palette.text().gamma_multiply(0.92)
        },
    );
    response.on_hover_text(label)
}

fn paint_picker_entry_icon(p: &egui::Painter, c: egui::Pos2, directory: bool, name: &str) {
    if directory {
        p.rect_filled(
            egui::Rect::from_min_max(c + egui::vec2(-7.5, -5.5), c + egui::vec2(-1.0, -2.5)),
            1,
            egui::Color32::from_rgb(220, 168, 52),
        );
        p.rect_filled(
            egui::Rect::from_min_max(c + egui::vec2(-7.5, -3.0), c + egui::vec2(7.5, 6.0)),
            2,
            egui::Color32::from_rgb(245, 198, 76),
        );
        return;
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let accent = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" => {
            egui::Color32::from_rgb(56, 168, 108)
        }
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "mp3" | "flac" | "ogg" | "wav" => {
            egui::Color32::from_rgb(138, 92, 206)
        }
        "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "rar" => egui::Color32::from_rgb(212, 128, 42),
        "pdf" => egui::Color32::from_rgb(204, 62, 62),
        "rs" | "py" | "js" | "ts" | "c" | "cpp" | "h" | "json" | "toml" | "yaml" | "sh" | "md" => {
            egui::Color32::from_rgb(52, 128, 212)
        }
        _ => egui::Color32::from_rgb(122, 134, 150),
    };
    let doc = egui::Rect::from_min_max(c + egui::vec2(-5.8, -7.0), c + egui::vec2(5.8, 7.0));
    p.rect_filled(doc, 1.5, egui::Color32::WHITE);
    p.rect_stroke(
        doc,
        1.5,
        egui::Stroke::new(1.1, accent),
        egui::StrokeKind::Inside,
    );
    p.rect_filled(
        egui::Rect::from_min_max(doc.left_top(), egui::pos2(doc.right(), doc.top() + 3.2)),
        1.0,
        accent,
    );
    p.line_segment(
        [c + egui::vec2(-3.0, 0.5), c + egui::vec2(3.0, 0.5)],
        egui::Stroke::new(1.0, accent.gamma_multiply(0.65)),
    );
    p.line_segment(
        [c + egui::vec2(-3.0, 3.5), c + egui::vec2(2.0, 3.5)],
        egui::Stroke::new(1.0, accent.gamma_multiply(0.65)),
    );
}

impl eframe::App for Picker {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if std::mem::take(&mut self.release_primary) {
            crate::app::push_release(raw_input);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_shortcuts(&ctx);
        if own_frame(&self.theme) {
            self.phantom_ui(ui);
            return;
        }
        let theme = self.theme.clone();
        let radius = theme.metrics.rounding.clamp(4, 10);

        egui::Panel::top("picker_header")
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.chrome())
                    .inner_margin(egui::Margin::symmetric(12, 9)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&self.request.title)
                            .size(15.5)
                            .strong()
                            .color(theme.palette.text()),
                    );
                    let mode_badge = if self.folder_mode() {
                        "Folder"
                    } else if self.request.mode == "save" {
                        "Save"
                    } else if self.request.multiple {
                        "Multiple files"
                    } else {
                        "Open"
                    };
                    egui::Frame::new()
                        .fill(theme.palette.selection())
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(mode_badge)
                                    .size(10.5)
                                    .strong()
                                    .color(on_selection(&theme, theme.palette.accent())),
                            );
                        });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new("Reload")
                                    .min_size(egui::vec2(52.0, 24.0))
                                    .corner_radius(radius),
                            )
                            .on_hover_text("Refresh (F5)")
                            .clicked()
                        {
                            self.refresh();
                        }
                        if ui
                            .add(
                                egui::Button::new("Hidden")
                                    .selected(self.show_hidden)
                                    .min_size(egui::vec2(56.0, 24.0))
                                    .corner_radius(radius),
                            )
                            .on_hover_text("Show hidden files (Ctrl+H)")
                            .clicked()
                        {
                            self.show_hidden = !self.show_hidden;
                            self.refresh();
                        }
                        if ui
                            .add(
                                egui::Button::new("+ New folder")
                                    .min_size(egui::vec2(88.0, 24.0))
                                    .corner_radius(radius),
                            )
                            .on_hover_text("Create new folder (Ctrl+N)")
                            .clicked()
                        {
                            self.new_folder_open = !self.new_folder_open;
                            self.focus_new_folder = self.new_folder_open;
                        }
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui
                        .add_enabled(
                            !self.back.is_empty(),
                            egui::Button::new("‹")
                                .min_size(egui::vec2(28.0, 26.0))
                                .corner_radius(radius),
                        )
                        .on_hover_text("Back (Alt+Left)")
                        .clicked()
                    {
                        self.go_back();
                    }
                    if ui
                        .add_enabled(
                            !self.forward.is_empty(),
                            egui::Button::new("›")
                                .min_size(egui::vec2(28.0, 26.0))
                                .corner_radius(radius),
                        )
                        .on_hover_text("Forward (Alt+Right)")
                        .clicked()
                    {
                        self.go_forward();
                    }
                    if ui
                        .add(
                            egui::Button::new("Up")
                                .min_size(egui::vec2(32.0, 26.0))
                                .corner_radius(radius),
                        )
                        .on_hover_text("Parent folder (Alt+Up / Backspace)")
                        .clicked()
                        && let Some(parent) = self.folder.parent()
                    {
                        self.navigate(parent.to_path_buf());
                    }

                    let search_w = 170.0;
                    let bar_w = (ui.available_width() - search_w - 14.0).max(150.0);
                    if self.editing_address {
                        let addr = ui.add(
                            egui::TextEdit::singleline(&mut self.address)
                                .desired_width((bar_w - 42.0).max(110.0)),
                        );
                        if self.focus_address {
                            addr.request_focus();
                            self.focus_address = false;
                        }
                        let go = ui.button("Go").clicked();
                        if go
                            || (addr.lost_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                        {
                            let input = PathBuf::from(&self.address);
                            self.editing_address = false;
                            self.navigate(input);
                        }
                    } else {
                        let mut navigate_crumb: Option<PathBuf> = None;
                        egui::Frame::new()
                            .fill(theme.palette.panel())
                            .stroke(egui::Stroke::new(1.0, theme.palette.border()))
                            .corner_radius(radius)
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.set_min_width(bar_w);
                                ui.set_max_width(bar_w);
                                ui.set_min_height(22.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    let mut crumbs: Vec<(String, PathBuf)> = Vec::new();
                                    let mut acc = PathBuf::new();
                                    for comp in self.folder.components() {
                                        acc.push(comp.as_os_str());
                                        let label = match comp {
                                            std::path::Component::RootDir => "/".to_owned(),
                                            std::path::Component::Normal(s) => {
                                                s.to_string_lossy().into_owned()
                                            }
                                            _ => continue,
                                        };
                                        crumbs.push((label, acc.clone()));
                                    }
                                    let start = crumbs.len().saturating_sub(5);
                                    if start > 0 {
                                        ui.label(
                                            egui::RichText::new("…")
                                                .size(12.0)
                                                .color(theme.palette.muted()),
                                        );
                                    }
                                    for (i, (label, path)) in crumbs.iter().skip(start).enumerate()
                                    {
                                        if i > 0 {
                                            ui.label(
                                                egui::RichText::new("›")
                                                    .size(12.0)
                                                    .color(theme.palette.muted()),
                                            );
                                        }
                                        let is_last = start + i + 1 == crumbs.len();
                                        let text = egui::RichText::new(label).size(12.0);
                                        let text = if is_last { text.strong() } else { text };
                                        if ui.add(egui::Button::new(text).frame(false)).clicked() {
                                            navigate_crumb = Some(path.clone());
                                        }
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        egui::RichText::new("Edit")
                                                            .size(11.0)
                                                            .color(theme.palette.muted()),
                                                    )
                                                    .frame(false),
                                                )
                                                .on_hover_text("Edit path (Ctrl+L)")
                                                .clicked()
                                            {
                                                self.editing_address = true;
                                                self.focus_address = true;
                                            }
                                        },
                                    );
                                });
                            });
                        if let Some(target) = navigate_crumb {
                            self.navigate(target);
                        }
                    }

                    let search = ui.add(
                        egui::TextEdit::singleline(&mut self.search_query)
                            .hint_text("Search… (Ctrl+F)")
                            .desired_width(search_w),
                    );
                    if self.focus_search {
                        search.request_focus();
                        self.focus_search = false;
                    }
                    if search.changed() {
                        self.refresh();
                    }
                });
                if self.new_folder_open {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(theme.palette.panel())
                        .stroke(egui::Stroke::new(1.0, theme.palette.border()))
                        .corner_radius(radius)
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("New folder:").strong());
                                let edit = ui.add(
                                    egui::TextEdit::singleline(&mut self.new_folder_name)
                                        .hint_text("Folder name")
                                        .desired_width(240.0),
                                );
                                if self.focus_new_folder {
                                    edit.request_focus();
                                    self.focus_new_folder = false;
                                }
                                let create_clicked = ui.button("Create").clicked();
                                let enter = edit.lost_focus()
                                    && ui.input(|input| input.key_pressed(egui::Key::Enter));
                                if (create_clicked || enter)
                                    && let Err(error) = self.create_new_folder()
                                {
                                    self.message = error;
                                }
                                if ui.button("Cancel").clicked() {
                                    self.new_folder_open = false;
                                    self.new_folder_name.clear();
                                }
                            });
                        });
                }
            });

        egui::Panel::bottom("picker_footer")
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.chrome())
                    .stroke(egui::Stroke::new(1.0, theme.palette.border()))
                    .inner_margin(egui::Margin::symmetric(12, 9)),
            )
            .show(ui, |ui| {
                if self.request.mode == "save" {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Filename:").strong());
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut self.file_name)
                                .hint_text("Enter filename…")
                                .desired_width(f32::INFINITY),
                        );
                        if edit.changed() {
                            self.overwrite_pending = None;
                        }
                        if edit.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter))
                        {
                            self.choose(&ctx);
                        }
                    });
                    ui.add_space(6.0);
                }
                if !self.request.choices.is_empty() {
                    self.choice_controls(ui);
                    ui.add_space(4.0);
                }
                if !self.message.is_empty() {
                    ui.colored_label(egui::Color32::from_rgb(208, 66, 62), &self.message);
                    ui.add_space(4.0);
                }
                ui.horizontal(|ui| {
                    if !self.request.filters.is_empty() {
                        let mut next = self.current_filter;
                        egui::ComboBox::from_id_salt("picker_file_type")
                            .selected_text(&self.request.filters[next].name)
                            .show_ui(ui, |ui| {
                                for (idx, filter) in self.request.filters.iter().enumerate() {
                                    ui.selectable_value(&mut next, idx, &filter.name);
                                }
                            });
                        if next != self.current_filter {
                            self.current_filter = next;
                            self.selected.clear();
                            self.refresh();
                        }
                        ui.separator();
                    }
                    let summary = if self.selected.is_empty() {
                        format!("{} items", self.entries.len())
                    } else {
                        format!(
                            "{} selected · {} items",
                            self.selected.len(),
                            self.entries.len()
                        )
                    };
                    ui.label(
                        egui::RichText::new(summary)
                            .size(11.5)
                            .color(theme.palette.muted()),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (label, primary_fill) = if self.overwrite_pending.is_some() {
                            ("Replace", egui::Color32::from_rgb(198, 72, 54))
                        } else if !self.request.accept_label.is_empty() {
                            (self.request.accept_label.as_str(), theme.palette.accent())
                        } else if self.request.mode == "open" {
                            ("Open", theme.palette.accent())
                        } else {
                            ("Save", theme.palette.accent())
                        };
                        let accept = egui::Button::new(
                            egui::RichText::new(label)
                                .strong()
                                .color(egui::Color32::WHITE),
                        )
                        .fill(primary_fill)
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(radius)
                        .min_size(egui::vec2(86.0, 28.0));
                        if ui.add(accept).clicked() {
                            self.accept(&ctx);
                        }
                        let cancel = egui::Button::new("Cancel")
                            .corner_radius(radius)
                            .min_size(egui::vec2(74.0, 28.0));
                        if ui.add(cancel).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
            });

        egui::Panel::left("picker_places")
            .resizable(true)
            .default_size(190.0)
            .min_size(145.0)
            .max_size(280.0)
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.sidebar())
                    .stroke(egui::Stroke::new(1.0, theme.palette.border()))
                    .inner_margin(egui::Margin::symmetric(8, 8)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new("PLACES")
                            .size(10.5)
                            .strong()
                            .color(theme.palette.muted()),
                    );
                    ui.add_space(3.0);
                    for (idx, (name, path)) in self.places.clone().into_iter().enumerate() {
                        let icon = if idx == 0 {
                            PickerSidebarIcon::Home
                        } else {
                            PickerSidebarIcon::Folder
                        };
                        if picker_sidebar_row(ui, &theme, name, self.folder == path, icon).clicked()
                        {
                            self.navigate(path);
                        }
                    }
                    if !self.bookmarks.is_empty() {
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new("BOOKMARKS")
                                .size(10.5)
                                .strong()
                                .color(theme.palette.muted()),
                        );
                        ui.add_space(3.0);
                        for path in self.bookmarks.clone() {
                            let label = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string());
                            if picker_sidebar_row(
                                ui,
                                &theme,
                                &label,
                                self.folder == path,
                                PickerSidebarIcon::Bookmark,
                            )
                            .clicked()
                            {
                                self.navigate(path);
                            }
                        }
                    }
                    let extra_volumes: Vec<_> = self.shown_volumes().cloned().collect();
                    if !extra_volumes.is_empty() {
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new("VOLUMES")
                                .size(10.5)
                                .strong()
                                .color(theme.palette.muted()),
                        );
                        ui.add_space(3.0);
                        for vol in extra_volumes {
                            let label = vol
                                .path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| vol.path.display().to_string());
                            if picker_sidebar_row(
                                ui,
                                &theme,
                                &label,
                                self.folder == vol.path,
                                PickerSidebarIcon::Drive,
                            )
                            .clicked()
                            {
                                self.navigate(vol.path);
                            }
                        }
                    }
                });
            });

        self.update_image_preview(&ctx);
        if let Some(texture) = self.preview_texture.as_ref() {
            let size = texture.size_vec2();
            let scale = (210.0 / size.x.max(1.0))
                .min(210.0 / size.y.max(1.0))
                .min(1.0);
            let display_size = size * scale;
            let dims = self.preview_dimensions;
            let name = self
                .preview_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            egui::Panel::right("picker_preview")
                .resizable(false)
                .default_size(235.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme.palette.sidebar())
                        .stroke(egui::Stroke::new(1.0, theme.palette.border()))
                        .inner_margin(egui::Margin::same(10)),
                )
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("PREVIEW")
                                .size(10.5)
                                .strong()
                                .color(theme.palette.muted()),
                        );
                        ui.add_space(8.0);
                        egui::Frame::new()
                            .fill(theme.palette.panel())
                            .stroke(egui::Stroke::new(1.0, theme.palette.border()))
                            .corner_radius(radius)
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.image(egui::load::SizedTexture::new(texture.id(), display_size));
                            });
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(name)
                                .strong()
                                .size(12.5)
                                .color(theme.palette.text()),
                        );
                        if let Some((w, h)) = dims {
                            ui.label(
                                egui::RichText::new(format!("{w} × {h} px"))
                                    .size(11.0)
                                    .color(theme.palette.muted()),
                            );
                        }
                    });
                });
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(if theme.id == "xp-luna" {
                        theme.palette.background()
                    } else {
                        theme.palette.panel()
                    })
                    .inner_margin(egui::Margin::symmetric(8, 6)),
            )
            .show(ui, |ui| {
                let mut resort = false;
                let total_w = ui.available_width();
                let size_w = 84.0;
                let mod_w = 96.0;
                let name_w = (total_w - size_w - mod_w - 16.0).max(160.0);
                ui.horizontal(|ui| {
                    for (kind, label, width) in [
                        (SortBy::Name, "Name", name_w),
                        (SortBy::Size, "Size", size_w),
                        (SortBy::Modified, "Modified", mod_w),
                    ] {
                        let response = ui.add_sized(
                            [width, 22.0],
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .size(11.5)
                                    .strong()
                                    .color(theme.palette.muted()),
                            )
                            .frame(false),
                        );
                        if self.sort_by == kind {
                            let c = response.rect.right_center() - egui::vec2(10.0, 0.0);
                            let dy = if self.sort_desc { 2.2 } else { -2.2 };
                            let stroke = egui::Stroke::new(1.4, theme.palette.muted());
                            ui.painter().line_segment(
                                [c + egui::vec2(-3.5, -dy), c + egui::vec2(0.0, dy)],
                                stroke,
                            );
                            ui.painter().line_segment(
                                [c + egui::vec2(0.0, dy), c + egui::vec2(3.5, -dy)],
                                stroke,
                            );
                        }
                        if response.clicked() {
                            if self.sort_by == kind {
                                self.sort_desc = !self.sort_desc;
                            } else {
                                self.sort_by = kind;
                                self.sort_desc = false;
                            }
                            resort = true;
                        }
                    }
                });
                if resort {
                    self.sort_entries();
                }
                ui.separator();
                if self.entries.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(48.0);
                        ui.label(
                            egui::RichText::new(if self.search_query.is_empty() {
                                "This folder is empty"
                            } else {
                                "No files match your filter"
                            })
                            .size(14.0)
                            .color(theme.palette.muted()),
                        );
                    });
                } else {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let row_w = ui.available_width().max(320.0);
                            let entries = self.entries.clone();
                            for (idx, entry) in entries.into_iter().enumerate() {
                                let marked = self.selected.contains(&entry.path);
                                let size_text = if entry.directory {
                                    "—".to_owned()
                                } else {
                                    filesystem::human_size(entry.size)
                                };
                                let mod_text = filesystem::age(entry.modified);
                                let (rect, response) = ui.allocate_exact_size(
                                    egui::vec2(row_w, 26.0),
                                    egui::Sense::click(),
                                );
                                let p = ui.painter().with_clip_rect(rect);
                                if marked {
                                    p.rect_filled(
                                        rect.shrink(0.5),
                                        radius.min(6),
                                        theme.palette.selection(),
                                    );
                                    p.rect_filled(
                                        egui::Rect::from_min_max(
                                            egui::pos2(rect.left() + 1.0, rect.top() + 3.0),
                                            egui::pos2(rect.left() + 4.0, rect.bottom() - 3.0),
                                        ),
                                        2,
                                        theme.palette.accent(),
                                    );
                                } else if response.hovered() {
                                    p.rect_filled(
                                        rect.shrink(0.5),
                                        radius.min(6),
                                        theme.palette.chrome().gamma_multiply(0.85),
                                    );
                                } else if idx % 2 == 1 {
                                    p.rect_filled(
                                        rect,
                                        0,
                                        egui::Color32::from_rgba_unmultiplied(128, 128, 128, 12),
                                    );
                                }
                                paint_picker_entry_icon(
                                    &p,
                                    egui::pos2(rect.left() + 18.0, rect.center().y),
                                    entry.directory,
                                    &entry.name,
                                );
                                let ink = |color| {
                                    if marked {
                                        on_selection(&theme, color)
                                    } else {
                                        color
                                    }
                                };
                                if marked && std::mem::take(&mut self.reveal_selected) {
                                    response.scroll_to_me(None);
                                }
                                p.text(
                                    egui::pos2(rect.left() + 34.0, rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    &entry.name,
                                    egui::FontId::proportional(12.5),
                                    ink(theme.palette.text()),
                                );
                                p.text(
                                    egui::pos2(rect.right() - mod_w - 14.0, rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    size_text,
                                    egui::FontId::proportional(11.5),
                                    ink(theme.palette.muted()),
                                );
                                p.text(
                                    egui::pos2(rect.right() - 10.0, rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    mod_text,
                                    egui::FontId::proportional(11.5),
                                    ink(theme.palette.muted()),
                                );
                                if response.double_clicked() {
                                    if entry.directory {
                                        self.navigate(entry.path);
                                    } else {
                                        self.selected.clear();
                                        self.selected.insert(entry.path);
                                        if self.request.mode == "open" && !self.folder_mode() {
                                            self.choose(&ctx);
                                        }
                                    }
                                    break;
                                }
                                if response.clicked() {
                                    let modifiers = ui.input(|input| input.modifiers);
                                    self.select_index(idx, modifiers);
                                }
                            }
                        });
                }
            });
    }
}

/// `color`, unless it cannot be read on the selection fill of this theme.
/// Text needs 4.5:1, marks and side notes less.
fn on_selection(theme: &Theme, color: egui::Color32) -> egui::Color32 {
    let (fill, under) = (theme.palette.selection(), theme.palette.panel());
    let least = if color == theme.palette.text() {
        4.5
    } else {
        3.0
    };
    if contrast_ratio(color, fill, under) >= least {
        return color;
    }
    [egui::Color32::WHITE, egui::Color32::BLACK]
        .into_iter()
        .max_by(|a, b| contrast_ratio(*a, fill, under).total_cmp(&contrast_ratio(*b, fill, under)))
        .unwrap_or(color)
}

/// Phantom draws the whole dialog itself, its title bar included. The other
/// looks sit in the window frame of the desktop.
fn own_frame(theme: &Theme) -> bool {
    Skin::of(theme) == Some(Skin::Phantom)
}

/// XP draws its Explorer task pane blue, but its Open and Save dialogs use the
/// beige control face with a white list. Other looks keep their own palette.
fn dialog_look(mut theme: Theme) -> Theme {
    if theme.id == "xp-luna" {
        let palette = &mut theme.palette;
        for (slot, value) in [
            (&mut palette.background, "#FFFFFF"),
            (&mut palette.chrome, "#ECE9D8"),
            (&mut palette.panel, "#ECE9D8"),
            (&mut palette.sidebar, "#ECE9D8"),
            (&mut palette.text, "#000000"),
            (&mut palette.muted, "#5F5F5F"),
            (&mut palette.border, "#7F9DB9"),
            (&mut palette.selection, "#316AC5"),
        ] {
            *slot = value.to_owned();
        }
    }
    theme
}

pub fn run() -> eframe::Result {
    let mut input = String::new();
    // Bounded protocol. No filesystem paths or UI state persist across calls.
    if let Err(error) = io::stdin().take(65537).read_to_string(&mut input) {
        eprintln!("ricefield picker: {error}");
        std::process::exit(2);
    }
    if input.len() > 65536 {
        eprintln!("ricefield picker: request too large");
        std::process::exit(2);
    }
    let request: Request = match toml::from_str(&input) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("ricefield picker: invalid input: {error}");
            std::process::exit(2);
        }
    };
    if let Err(error) = validate_request(&request) {
        eprintln!("ricefield picker: {error}");
        std::process::exit(2);
    }
    let user_config = config::Config::load();
    // Same look as a new RiceField window: the RiceBowl session profile when
    // RiceField follows the rice, else the saved look.
    let theme = dialog_look(crate::app::Startup::picker_theme());
    let bookmarks = user_config.bookmarks;
    let window_title = if request.title.is_empty() {
        "RiceField • Choose File".to_owned()
    } else {
        format!("{} — RiceField", request.title)
    };
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([920.0, 640.0])
            .with_min_inner_size([640.0, 420.0])
            .with_decorations(!own_frame(&theme)),
        ..Default::default()
    };
    eframe::run_native(
        &window_title,
        options,
        Box::new(move |creation| {
            theme.apply(&creation.egui_ctx);
            Ok(Box::new(Picker::new(request, bookmarks, theme)))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xp_dialogs_use_the_control_face_and_others_keep_their_look() {
        let xp = dialog_look(Theme::builtin("xp-luna").unwrap());
        assert_eq!(xp.palette.panel, "#ECE9D8");
        assert_eq!(xp.palette.background, "#FFFFFF");
        let ten = Theme::builtin("win10").unwrap();
        let kept = dialog_look(ten.clone());
        assert_eq!(kept.palette.panel, ten.palette.panel);
    }

    #[test]
    fn text_on_a_selection_can_be_read_in_every_look() {
        for id in ["win10", "xp-luna", "macos"] {
            let theme = dialog_look(Theme::builtin(id).unwrap());
            for color in [theme.palette.text(), theme.palette.accent()] {
                let ink = on_selection(&theme, color);
                let ratio = contrast_ratio(ink, theme.palette.selection(), theme.palette.panel());
                assert!(ratio >= 3.0, "{id}: {ratio}");
            }
        }
    }

    #[test]
    fn names_and_uris_are_safe() {
        for invalid in [
            "",
            ".",
            "..",
            "/tmp/secret",
            "../escape",
            "a\0b",
            "foo\\bar",
        ] {
            assert!(!valid_name(invalid));
        }
        assert!(valid_name("Bericht 2026.docx"));
        assert_eq!(
            file_uri(Path::new("/tmp/a b#c")).unwrap(),
            "file:///tmp/a%20b%23c"
        );
        assert!(file_uri(Path::new("relative")).is_err());
    }

    #[test]
    fn filters_match_globs_case_insensitively_and_reject_other_files() {
        assert!(wildcard("*.docx", "report.docx"));
        assert!(wildcard("*.png", "IMG_001.PNG"));
        assert!(!wildcard("*.docx", "report.txt"));
        assert!(matches_filter(
            "Notes.TXT",
            &Filter {
                name: "Text".into(),
                rules: vec![(0, "*.txt".into())],
            }
        ));
    }

    #[test]
    fn empty_initial_folder_defaults_to_home_and_new_folder_never_overwrites() {
        let fallback = initial_folder("");
        if let Some(home) = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
        {
            assert_eq!(fallback, home);
        }

        let dir =
            std::env::temp_dir().join(format!("ricefield-picker-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let req = Request {
            mode: "save".into(),
            title: "Save".into(),
            accept_label: String::new(),
            multiple: false,
            directory: false,
            folder: file_uri(&dir).unwrap(),
            current_name: "out.txt".into(),
            files: vec![],
            filters: vec![],
            selected_filter: None,
            choices: vec![],
        };
        let mut picker = Picker::new(req, Vec::new(), Theme::builtin("win7").unwrap());
        picker.new_folder_name = "sub".into();
        picker.create_new_folder().unwrap();
        assert_eq!(picker.folder, dir.join("sub"));

        // Creating an already-existing folder fails closed.
        picker.navigate(dir.clone());
        picker.new_folder_name = "sub".into();
        assert!(picker.create_new_folder().is_err());

        // Overwrite requires explicit second confirmation.
        std::fs::write(dir.join("out.txt"), b"keep").unwrap();
        assert!(picker.build_reply().is_err());
        assert_eq!(picker.overwrite_pending, Some(dir.join("out.txt")));
        assert!(picker.build_reply().is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn selection_rejects_traversal_in_save_files() {
        let request = Request {
            mode: "save_files".into(),
            title: String::new(),
            accept_label: String::new(),
            multiple: false,
            directory: false,
            folder: String::new(),
            current_name: String::new(),
            files: vec!["../escape".into()],
            filters: vec![],
            selected_filter: None,
            choices: vec![],
        };
        assert!(validate_request(&request).is_err());
    }
}
