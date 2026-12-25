//! Menus and commands shared by the three shells. Each shows the entries of
//! its original; everything RiceField adds sits in one "More options" submenu.

use super::*;

/// View choices with the wording of each original.
fn views(skin: Skin) -> &'static [(&'static str, &'static str)] {
    match skin {
        Skin::Ten | Skin::Phantom => &[
            ("grid", "Large icons"),
            ("compact", "List"),
            ("list", "Details"),
            ("tiles", "Tiles"),
        ],
        Skin::Luna => &[
            ("tiles", "Tiles"),
            ("grid", "Icons"),
            ("compact", "List"),
            ("list", "Details"),
        ],
        Skin::Mac => &[
            ("grid", "as Icons"),
            ("list", "as List"),
            ("compact", "as Compact List"),
        ],
    }
}

fn sorts(skin: Skin) -> &'static [(&'static str, &'static str)] {
    match skin {
        Skin::Ten | Skin::Phantom => &[
            ("name", "Name"),
            ("modified", "Date modified"),
            ("type", "Type"),
            ("size", "Size"),
        ],
        Skin::Luna => &[
            ("name", "Name"),
            ("size", "Size"),
            ("type", "Type"),
            ("modified", "Modified"),
        ],
        Skin::Mac => &[
            ("name", "Name"),
            ("type", "Kind"),
            ("modified", "Date Modified"),
            ("size", "Size"),
        ],
    }
}

impl Explorer {
    // --- Commands ---

    pub(super) fn set_view(&mut self, view: &str) {
        self.config.view = view.to_owned();
        self.dirty_config = true;
        self.save_current_folder_view();
    }

    /// Sort by `key`; asking for the current key again turns the order around.
    pub(super) fn sort_files(&mut self, key: &str, descending: Option<bool>) {
        let turned = self.config.sort_by == key && !self.config.descending;
        self.config.descending = descending.unwrap_or(turned);
        self.config.sort_by = key.to_owned();
        self.dirty_config = true;
        self.save_current_folder_view();
        for index in 0..self.tabs.len() {
            self.rebuild_visible(index);
        }
    }

    /// Whether files can be created and pasted here.
    pub(super) fn in_folder(&self) -> bool {
        self.current().remote_uri.is_none() && !is_computer(&self.current().path)
    }

    pub(super) fn select_everything(&mut self) {
        let paths = self
            .current()
            .visible
            .iter()
            .filter_map(|&index| self.current().entries.get(index))
            .map(|entry| entry.path.clone())
            .collect();
        self.current_mut().selected = paths;
    }

    pub(super) fn toggle_preview(&mut self) {
        match self.selected_paths().first().cloned() {
            Some(path) if self.preview_path.as_ref() != Some(&path) => self.open_preview(path),
            _ => {
                self.preview_path = None;
                self.preview_content = None;
            }
        }
    }

    /// Properties of the selection, or of the folder when nothing is selected.
    pub(super) fn show_properties(&mut self) {
        let path = self
            .selected_paths()
            .first()
            .cloned()
            .or_else(|| self.in_folder().then(|| self.current().path.clone()));
        if let Some(path) = path {
            self.open_properties(path);
        }
    }

    pub(super) fn open_selected(&mut self) {
        let entries = Arc::clone(&self.current().entries);
        let selected = self.current().selected.clone();
        if let Some(entry) = entries.iter().find(|entry| selected.contains(&entry.path)) {
            self.activate(entry);
        }
    }

    pub(super) fn link_selected(&mut self, destination: PathBuf) {
        let sources = self.selected_paths();
        if !sources.is_empty() {
            self.run_action(Action::Link {
                sources,
                destination,
            });
        }
    }

    pub(super) fn pin(&mut self, path: &Path) {
        if let Some(index) = self.config.bookmarks.iter().position(|kept| kept == path) {
            self.config.bookmarks.remove(index);
        } else {
            self.config.bookmarks.push(path.to_path_buf());
        }
        self.dirty_config = true;
    }

    /// Switch between following the RiceBowl session and one fixed look.
    pub(super) fn follow_rice(&mut self, context: &egui::Context, follow: bool) {
        self.config.follow_rice = follow;
        self.dirty_config = true;
        if follow && let Some(file) = session_profile() {
            self.config.custom_theme_file = None;
            self.theme_file = Some(file);
            self.theme_file_state = None;
            self.reload_theme_file(context, true);
        }
    }

    // --- Submenus ---

    pub(super) fn view_menu(&mut self, ui: &mut Ui, look: &Look) {
        for (id, label) in views(look.skin) {
            if menu_check(ui, look, self.config.view == *id, i18n::tr(label)) {
                self.set_view(id);
            }
        }
    }

    pub(super) fn sort_menu(&mut self, ui: &mut Ui, look: &Look) {
        for (id, label) in sorts(look.skin) {
            if menu_check(ui, look, self.config.sort_by == *id, i18n::tr(label)) {
                let descending = self.config.descending;
                self.sort_files(id, Some(descending));
            }
        }
        menu_line(ui, look);
        for (descending, label) in [(false, "Ascending"), (true, "Descending")] {
            if menu_check(
                ui,
                look,
                self.config.descending == descending,
                i18n::tr(label),
            ) {
                let key = self.config.sort_by.clone();
                self.sort_files(&key, Some(descending));
            }
        }
    }

    pub(super) fn new_menu(&mut self, ui: &mut Ui, look: &Look) {
        let folder = look.picture("folder");
        let document = look.picture("text");
        if menu_item(ui, look, Some(&folder), i18n::tr("Folder"), "", true) {
            self.create_folder(new_folder_name(look.skin));
        }
        menu_line(ui, look);
        if menu_item(
            ui,
            look,
            Some(&document),
            i18n::tr("Text Document"),
            "",
            true,
        ) {
            self.create_named(i18n::tr("New Text Document.txt").to_owned(), false);
        }
        for (name, template) in self.templates.clone() {
            if menu_item(ui, look, None, &name, "", true) {
                self.dialog = Some(Dialog::Name {
                    mode: NameMode::FromTemplate {
                        parent: self.current().path.clone(),
                        template,
                    },
                    value: name,
                });
            }
        }
    }

    fn send_menu(&mut self, ui: &mut Ui, look: &Look) {
        let zip = look.picture("archive");
        let desktop = look.picture("desktop");
        if menu_item(
            ui,
            look,
            Some(&zip),
            i18n::tr("Compressed (zipped) folder"),
            "",
            true,
        ) {
            self.open_archive_create();
        }
        if let Some(path) = self.place("Desktop")
            && menu_item(
                ui,
                look,
                Some(&desktop),
                i18n::tr("Desktop (create shortcut)"),
                "",
                true,
            )
        {
            self.link_selected(path);
        }
    }

    // --- Context menus ---

    /// Menu of one file or folder.
    pub(in crate::app) fn native_entry_menu(
        &mut self,
        ui: &mut Ui,
        skin: Skin,
        entry: &Entry,
        index: usize,
    ) {
        let look = self.look(skin);
        let look = &look;
        if !self.current().selected.contains(&entry.path) {
            self.select_entry(entry, index, Modifiers::default());
        }
        let single = self.current().selected.len() == 1;
        let archive = !entry.is_dir && archive::Format::is_archive(&entry.path);
        let open = menu_row(
            ui,
            look,
            MenuRow {
                icon: None,
                text: i18n::tr("Open"),
                keys: "",
                enabled: true,
                sub: false,
                strong: look.skin != Skin::Mac,
            },
        );
        if open.clicked() {
            self.activate(entry);
            ui.close();
        }
        if entry.is_dir {
            let (window, tab) = match look.skin {
                Skin::Mac => (i18n::tr("Open in New Window"), i18n::tr("Open in New Tab")),
                _ => (i18n::tr("Open in new window"), i18n::tr("Open in new tab")),
            };
            if menu_item(ui, look, None, window, "", true) {
                self.spawn_window_for(entry.path.clone());
            }
            if look.skin == Skin::Mac && menu_item(ui, look, None, tab, "", true) {
                self.new_tab(entry.path.clone());
            }
        } else if menu_item(ui, look, None, i18n::tr("Open with…"), "", true) {
            self.choose_open_with_path(entry.path.clone());
        }
        if entry.is_dir && look.skin == Skin::Ten {
            let label = if self.config.bookmarks.contains(&entry.path) {
                i18n::tr("Unpin from Quick access")
            } else {
                i18n::tr("Pin to Quick access")
            };
            if menu_item(ui, look, None, label, "", true) {
                self.pin(&entry.path);
            }
        }
        if archive && menu_item(ui, look, None, i18n::tr("Extract Here"), "", true) {
            self.extract_archive_here(entry.path.clone());
        }
        menu_line(ui, look);
        if look.skin == Skin::Mac {
            self.mac_entry_menu(ui, look, entry, single);
            return;
        }
        menu_sub(ui, look, None, i18n::tr("Send to"), |ui| {
            self.send_menu(ui, look)
        });
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Cut"), "", true) {
            self.copy_selection(true);
        }
        if menu_item(ui, look, None, copy_label(), "", true) {
            self.copy_selection(false);
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Create shortcut"), "", true) {
            self.link_selected(self.current().path.clone());
        }
        if menu_item(ui, look, None, i18n::tr("Delete"), "Del", true) {
            self.ask_trash();
        }
        if menu_item(
            ui,
            look,
            None,
            i18n::tr("Delete permanently…"),
            "Shift+Del",
            true,
        ) {
            self.ask_delete();
        }
        if menu_item(ui, look, None, i18n::tr("Rename"), "", true) {
            self.rename_selected();
        }
        menu_line(ui, look);
        self.more_menu(ui, look, Some(entry));
        if menu_item(ui, look, None, i18n::tr("Properties"), "", true) {
            self.open_properties(entry.path.clone());
        }
    }

    fn mac_entry_menu(&mut self, ui: &mut Ui, look: &Look, entry: &Entry, single: bool) {
        if menu_item(ui, look, None, i18n::tr("Move to Trash"), "", true) {
            self.ask_trash();
        }
        if menu_item(ui, look, None, i18n::tr("Delete permanently…"), "", true) {
            self.ask_delete();
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Get Info"), "", true) {
            self.open_properties(entry.path.clone());
        }
        if menu_item(ui, look, None, i18n::tr("Rename"), "", true) {
            self.rename_selected();
        }
        let compress = if single {
            i18n::template("Compress “{name}”", &[("name", shorten(&entry.name(), 28))])
        } else {
            i18n::tr("Compress").to_owned()
        };
        if menu_item(ui, look, None, &compress, "", true) {
            self.open_archive_create();
        }
        if menu_item(ui, look, None, i18n::tr("Duplicate"), "", true) {
            self.run_action(Action::Copy {
                sources: self.selected_paths(),
                destination: self.current().path.clone(),
                conflict: ConflictPolicy::KeepBoth,
            });
        }
        if menu_item(ui, look, None, i18n::tr("Make Alias"), "", true) {
            self.link_selected(self.current().path.clone());
        }
        if menu_item(ui, look, None, i18n::tr("Quick Look"), "", single) {
            self.preview_quick_look = true;
            self.open_preview(entry.path.clone());
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, copy_label(), "", true) {
            self.copy_selection(false);
        }
        if menu_item(ui, look, None, i18n::tr("Cut"), "", true) {
            self.copy_selection(true);
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Tags…"), "", true) {
            self.open_tags_dialog(entry.path.clone());
        }
        menu_line(ui, look);
        self.more_menu(ui, look, Some(entry));
    }

    /// Menu of the empty space in a folder.
    pub(in crate::app) fn native_blank_menu(&mut self, ui: &mut Ui, skin: Skin) {
        let look = self.look(skin);
        let look = &look;
        let folder = self.current().path.clone();
        if look.skin == Skin::Mac {
            if menu_item(ui, look, None, i18n::tr("New Folder"), "", true) {
                self.create_folder(new_folder_name(look.skin));
            }
            menu_line(ui, look);
            if menu_item(ui, look, None, i18n::tr("Get Info"), "", true) {
                self.open_properties(folder);
            }
            menu_line(ui, look);
            menu_sub(ui, look, None, i18n::tr("View"), |ui| {
                self.view_menu(ui, look)
            });
            menu_sub(ui, look, None, i18n::tr("Sort By"), |ui| {
                self.sort_menu(ui, look)
            });
            menu_line(ui, look);
            if menu_item(ui, look, None, i18n::tr("Paste"), "", true) {
                self.paste();
            }
            menu_line(ui, look);
            self.more_menu(ui, look, None);
            return;
        }
        menu_sub(ui, look, None, i18n::tr("View"), |ui| {
            self.view_menu(ui, look)
        });
        let sort = match look.skin {
            Skin::Luna => i18n::tr("Arrange Icons By"),
            _ => i18n::tr("Sort by"),
        };
        menu_sub(ui, look, None, sort, |ui| self.sort_menu(ui, look));
        if menu_item(ui, look, None, i18n::tr("Refresh"), "", true) {
            self.scan(self.active);
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Paste"), "", true) {
            self.paste();
        }
        if self.latest_undo().is_some()
            && menu_item(ui, look, None, i18n::tr("Undo"), "Ctrl+Z", !self.busy)
        {
            self.undo_latest();
        }
        menu_line(ui, look);
        menu_sub(ui, look, None, i18n::tr("New"), |ui| {
            self.new_menu(ui, look)
        });
        menu_line(ui, look);
        self.more_menu(ui, look, None);
        if menu_item(ui, look, None, i18n::tr("Properties"), "", true) {
            self.open_properties(folder);
        }
    }

    /// Everything RiceField can do beyond the original program.
    pub(super) fn more_menu(&mut self, ui: &mut Ui, look: &Look, entry: Option<&Entry>) {
        menu_sub(ui, look, None, i18n::tr("More options"), |ui| {
            self.more_items(ui, look, entry);
        });
    }

    pub(super) fn more_items(&mut self, ui: &mut Ui, look: &Look, entry: Option<&Entry>) {
        let context = ui.ctx().clone();
        if let Some(entry) = entry {
            if entry.is_dir
                && look.skin != Skin::Mac
                && menu_item(ui, look, None, i18n::tr("Open in new tab"), "", true)
            {
                self.new_tab(entry.path.clone());
            }
            if menu_item(ui, look, None, i18n::tr("Preview"), "Space", true) {
                self.open_preview(entry.path.clone());
            }
            if menu_item(ui, look, None, i18n::tr("Copy path"), "Ctrl+Shift+C", true) {
                self.copy_selected_paths(&context);
            }
            if menu_item(ui, look, None, i18n::tr("Drag to another app…"), "", true) {
                self.start_external_drag();
            }
            if entry.is_symlink
                && menu_item(ui, look, None, i18n::tr("Open link target"), "", true)
                && let Ok(target) = fs::read_link(&entry.path)
            {
                let folder = entry.path.parent().unwrap_or(Path::new("/"));
                let target = folder.join(target);
                let folder = if target.is_dir() {
                    target
                } else {
                    target.parent().unwrap_or(Path::new("/")).to_path_buf()
                };
                self.navigate(folder);
            }
            if !entry.is_dir
                && archive::Format::is_archive(&entry.path)
                && menu_item(ui, look, None, i18n::tr("Browse archive…"), "", true)
            {
                self.open_archive_browse(entry.path.clone());
            }
            if look.skin != Skin::Mac {
                if menu_item(ui, look, None, i18n::tr("Duplicate"), "Ctrl+D", true) {
                    self.run_action(Action::Copy {
                        sources: self.selected_paths(),
                        destination: self.current().path.clone(),
                        conflict: ConflictPolicy::KeepBoth,
                    });
                }
                if menu_item(ui, look, None, i18n::tr("Tags…"), "", true) {
                    self.open_tags_dialog(entry.path.clone());
                }
            }
            if let [left, right] = self.selected_paths().as_slice()
                && menu_item(
                    ui,
                    look,
                    None,
                    i18n::tr("Compare selected files…"),
                    "",
                    true,
                )
            {
                self.compare_two_files(left.clone(), right.clone());
            }
            if entry.is_dir && menu_item(ui, look, None, i18n::tr("Open terminal here"), "F4", true)
            {
                self.open_terminal_for(entry.path.clone());
            }
            let targets: Vec<(PathBuf, bool)> = self
                .current()
                .entries
                .iter()
                .filter(|item| self.current().selected.contains(&item.path))
                .map(|item| (item.path.clone(), item.is_dir))
                .collect();
            self.custom_menu(ui, look, &targets);
            menu_line(ui, look);
            if menu_item(
                ui,
                look,
                None,
                i18n::tr("Delete permanently…"),
                "Shift+Del",
                true,
            ) {
                self.ask_delete();
            }
            return;
        }
        if self.in_folder() {
            let folder = self.current().path.clone();
            if menu_item(ui, look, None, i18n::tr("Open terminal here"), "F4", true) {
                self.open_terminal_for(folder.clone());
            }
            let pinned = self.config.bookmarks.contains(&folder);
            if menu_check(ui, look, pinned, i18n::tr("Folder in the sidebar")) {
                self.pin(&folder);
            }
            self.custom_menu(ui, look, &[]);
            menu_line(ui, look);
            let (deep, inside) = (
                self.current().recursive_search,
                self.current().content_search,
            );
            if menu_check(ui, look, deep, i18n::tr("Search in subfolders")) {
                self.current_mut().recursive_search = !deep;
                self.current_mut().search_pending = None;
                self.scan(self.active);
            }
            if menu_check(ui, look, inside, i18n::tr("Search in file contents")) {
                self.current_mut().content_search = !inside;
                self.current_mut().search_pending = None;
                self.scan(self.active);
            }
            menu_line(ui, look);
        }
        if menu_check(
            ui,
            look,
            self.config.show_hidden,
            i18n::tr("Show hidden files"),
        ) {
            self.toggle_hidden();
        }
        if menu_check(
            ui,
            look,
            self.split_pair.is_some(),
            i18n::tr("Two folders side by side"),
        ) {
            self.navigation_command(NavigationCommand::Split);
        }
        if menu_check(ui, look, self.native.toolbox, i18n::tr("RiceField tools")) {
            self.native.toolbox = !self.native.toolbox;
        }
        if menu_item(ui, look, None, i18n::tr("Transfers and history…"), "", true) {
            self.show_operations = true;
        }
        if menu_item(ui, look, None, i18n::tr("Open Trash"), "", true) {
            self.open_trash_browser();
        }
        menu_line(ui, look);
        self.network_menu(ui, look);
        menu_line(ui, look);
        menu_sub(ui, look, None, i18n::tr("Appearance"), |ui| {
            self.theme_menu(ui, look)
        });
        menu_sub(ui, look, None, i18n::tr("Language"), |ui| {
            self.language_menu(ui, look)
        });
        if menu_item(ui, look, None, i18n::tr("Keyboard shortcuts"), "F1", true) {
            self.dialog = Some(Dialog::Shortcuts {
                filter: String::new(),
            });
        }
    }

    fn theme_menu(&mut self, ui: &mut Ui, look: &Look) {
        let context = ui.ctx().clone();
        let follows = self.config.follow_rice && session_profile().is_some();
        if session_profile().is_some() {
            if menu_check(ui, look, follows, i18n::tr("Automatic (follow RiceBowl)")) {
                self.follow_rice(&context, true);
            }
            menu_line(ui, look);
        }
        for id in BUILTIN_IDS {
            let name = Theme::builtin(id).map_or_else(|| (*id).to_owned(), |theme| theme.name);
            if menu_check(ui, look, !follows && self.theme.id == *id, &name) {
                self.set_theme(&context, id);
            }
        }
    }

    fn language_menu(&mut self, ui: &mut Ui, look: &Look) {
        for lang in crate::config::Language::ALL {
            let label = i18n::language_menu_label(lang);
            if menu_check(ui, look, self.config.language == lang, &label) {
                self.config.language = lang;
                i18n::set_language(lang);
                self.dirty_config = true;
            }
        }
    }

    fn custom_menu(&mut self, ui: &mut Ui, look: &Look, targets: &[(PathBuf, bool)]) {
        let borrowed: Vec<(&Path, bool)> = targets
            .iter()
            .map(|(path, folder)| (path.as_path(), *folder))
            .collect();
        let actions: Vec<CustomAction> = self
            .config
            .custom_actions
            .iter()
            .filter(|action| {
                if targets.is_empty() {
                    action.matches_background()
                } else {
                    action.matches_selection(&borrowed)
                }
            })
            .cloned()
            .collect();
        if actions.is_empty() {
            return;
        }
        menu_line(ui, look);
        let paths: Vec<PathBuf> = targets.iter().map(|(path, _)| path.clone()).collect();
        for action in actions {
            if menu_item(ui, look, None, &action.name, "", true) {
                self.status = Some(match action.launch(&self.current().path, &paths) {
                    Ok(()) => (format!("Started {}", action.name), false),
                    Err(error) => (format!("Custom action failed: {error}"), true),
                });
            }
        }
    }
}

pub(super) fn new_folder_name(skin: Skin) -> &'static str {
    match skin {
        Skin::Ten | Skin::Phantom => i18n::tr("New folder"),
        Skin::Luna => i18n::tr("New Folder"),
        Skin::Mac => i18n::tr("untitled folder"),
    }
}

/// The profile RiceBowl hands to programs of its session.
pub(in crate::app) fn session_profile() -> Option<PathBuf> {
    std::env::var_os("RICEBOWL_RICEFIELD_THEME_FILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}
