//! Windows XP Explorer in Luna blue: gradient title bar, menu bar, button
//! bar, address line, task pane and the white file area.

use super::*;

const TITLE: f32 = 30.0;
const EDGE: f32 = 4.0;

/// Title bar from top to bottom, active and inactive.
const TITLE_ON: &[(f32, Color32)] = &[
    (0.0, rgb(0x0058ee)),
    (0.04, rgb(0x3593ff)),
    (0.06, rgb(0x288eff)),
    (0.10, rgb(0x127dff)),
    (0.18, rgb(0x036ffc)),
    (0.24, rgb(0x0262ee)),
    (0.45, rgb(0x0057e5)),
    (0.60, rgb(0x0054e3)),
    (0.76, rgb(0x0060f8)),
    (0.91, rgb(0x0066ff)),
    (0.95, rgb(0x005bff)),
    (1.0, rgb(0x003dd7)),
];
const TITLE_OFF: &[(f32, Color32)] = &[
    (0.0, rgb(0x7697e7)),
    (0.05, rgb(0xa3bcf4)),
    (0.12, rgb(0x94b0ee)),
    (0.30, rgb(0x7b9be3)),
    (0.60, rgb(0x7a96df)),
    (0.90, rgb(0x86a5ea)),
    (1.0, rgb(0x6d87d2)),
];

impl Explorer {
    pub(super) fn luna_shell(&mut self, ui: &mut Ui, look: &Look) {
        let full = ui.ctx().content_rect();
        let large = ui.input(maximized);
        let active = focused(ui);
        let edge = if large { 0.0 } else { EDGE };
        let border = if active { rgb(0x0831d9) } else { rgb(0x7a8fdc) };
        // The window has no system frame. Only the two upper corners are
        // round; behind them the desktop shows through.
        ui.painter().rect_filled(
            full,
            egui::CornerRadius {
                nw: if large { 0 } else { 8 },
                ne: if large { 0 } else { 8 },
                sw: 0,
                se: 0,
            },
            border,
        );
        egui::Panel::top("luna_title")
            .exact_size(TITLE)
            .show_separator_line(false)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.luna_title(ui, look, full, large, active));
        for (id, side) in [("luna_left", true), ("luna_right", false)] {
            if edge > 0.0 {
                let panel = if side {
                    egui::Panel::left(id)
                } else {
                    egui::Panel::right(id)
                };
                panel
                    .exact_size(edge)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        let rect = ui.max_rect();
                        let bright = if active { rgb(0x166aee) } else { rgb(0x9db4f0) };
                        let x = if side {
                            rect.left() + 1.5
                        } else {
                            rect.right() - 1.5
                        };
                        ui.painter()
                            .vline(x, rect.y_range(), Stroke::new(1.0, bright));
                    });
            }
        }
        if edge > 0.0 {
            egui::Panel::bottom("luna_bottom")
                .exact_size(edge)
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show(ui, |_| {});
        }
        let chrome = look.chrome;
        let bar = |id: &'static str, height: f32| {
            egui::Panel::top(id)
                .exact_size(height)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(chrome))
        };
        bar("luna_menu", 22.0).show(ui, |ui| self.luna_menu(ui, look));
        bar("luna_buttons", 38.0).show(ui, |ui| self.luna_buttons(ui, look));
        bar("luna_address", 24.0).show(ui, |ui| self.luna_address(ui, look));
        self.native_tabs(ui, look);
        self.recovery_banner(ui);
        self.transfer_strip(ui);
        if self.native.status_bar {
            bar_bottom("luna_status", 21.0, chrome).show(ui, |ui| self.luna_status(ui, look));
        }
        if self.native.folders_pane || self.native.search_open {
            egui::Panel::left("luna_folders")
                .resizable(true)
                .default_size(210.0)
                .size_range(140.0..=420.0)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(Color32::WHITE))
                .show(ui, |ui| {
                    if self.native.search_open {
                        self.luna_search(ui, look);
                    } else {
                        self.luna_folders(ui, look);
                    }
                });
        } else if self.config.show_sidebar && ui.available_width() > 480.0 {
            egui::Panel::left("luna_tasks")
                .exact_size(201.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| self.luna_tasks(ui, look));
        }
        self.preview_panel(ui);
        self.native_main(ui, look);
    }

    fn luna_title(&mut self, ui: &mut Ui, look: &Look, full: Rect, large: bool, active: bool) {
        let rect = Rect::from_min_size(full.min, vec2(full.width(), TITLE));
        let painter = ui.painter().clone();
        let stops = if active { TITLE_ON } else { TITLE_OFF };
        // Row by row, so the two upper corners stay transparent.
        let radius = if large { 0.0 } else { 8.0 };
        let scale = ui.ctx().pixels_per_point();
        let rows = (TITLE * scale).round() as usize;
        for row in 0..rows {
            let y = (row as f32 + 0.5) / scale;
            let inset = if y < radius {
                radius
                    - (radius * radius - (radius - y) * (radius - y))
                        .max(0.0)
                        .sqrt()
            } else {
                0.0
            };
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(rect.left() + inset, rect.top() + row as f32 / scale),
                    pos2(rect.right() - inset, rect.top() + (row + 1) as f32 / scale),
                ),
                0.0,
                gradient_at(stops, y / TITLE),
            );
        }
        self.title_area(ui, look, rect, "title");
        let middle = rect.center().y + 1.0;
        let icon = self.path_picture(look, &self.current().path);
        shell_art::paint(
            &painter,
            &icon,
            Rect::from_center_size(pos2(rect.left() + 15.0, middle), vec2(16.0, 16.0)),
            Color32::WHITE,
        );
        let title = self.current_title(look);
        let room = rect.width() - 120.0;
        let at = pos2(rect.left() + 28.0, middle);
        if active {
            text(
                &painter,
                at + vec2(1.0, 1.0),
                Align2::LEFT_CENTER,
                &title,
                look.bold_sized(13.0),
                rgb(0x0a1883),
                room,
            );
        }
        text(
            &painter,
            at,
            Align2::LEFT_CENTER,
            &title,
            look.bold_sized(13.0),
            if active {
                Color32::WHITE
            } else {
                rgb(0xd8e4f8)
            },
            room,
        );
        for (index, (name, command)) in [
            (i18n::tr("Close"), WindowCommand::Close),
            (
                if large {
                    i18n::tr("Restore")
                } else {
                    i18n::tr("Maximize")
                },
                WindowCommand::Maximize,
            ),
            (i18n::tr("Minimize"), WindowCommand::Minimize),
        ]
        .into_iter()
        .enumerate()
        {
            let area = Rect::from_min_size(
                pos2(
                    rect.right() - 5.0 - 23.0 * (index + 1) as f32 + 2.0,
                    rect.top() + 5.0,
                ),
                vec2(21.0, 21.0),
            );
            let response = hot(ui, area, ("window", index), name, true);
            let down = response.is_pointer_button_down_on();
            let (light, base, dark) = match (command, down, response.hovered()) {
                (WindowCommand::Close, true, _) => (rgb(0xb0543c), rgb(0x9c2f12), rgb(0xb5482c)),
                (WindowCommand::Close, _, true) => (rgb(0xf8a48e), rgb(0xf0603c), rgb(0xe04c28)),
                (WindowCommand::Close, ..) => (rgb(0xf0a08c), rgb(0xe04a26), rgb(0xc33a16)),
                (_, true, _) => (rgb(0x2a54c4), rgb(0x1540b4), rgb(0x3a68d8)),
                (_, _, true) => (rgb(0x9cbcff), rgb(0x4f84fa), rgb(0x3c74f0)),
                _ => (rgb(0x7ea6ff), rgb(0x3169f0), rgb(0x2257e0)),
            };
            let fade = |color: Color32| {
                if active {
                    color
                } else {
                    color.lerp_to_gamma(rgb(0x9db4f0), 0.45)
                }
            };
            painter.rect_filled(
                area,
                3.0,
                Color32::WHITE.gamma_multiply(if active { 1.0 } else { 0.7 }),
            );
            let inner = area.shrink(1.0);
            painter.rect_filled(inner, 2.0, fade(base));
            gradient(
                &painter,
                inner.shrink(1.0),
                &[(0.0, fade(light)), (0.45, fade(base)), (1.0, fade(dark))],
            );
            let white = Stroke::new(2.0, Color32::WHITE);
            let center = area.center();
            match command {
                WindowCommand::Minimize => {
                    painter.hline(
                        center.x - 5.0..=center.x + 2.0,
                        center.y + 5.0,
                        Stroke::new(3.0, Color32::WHITE),
                    );
                }
                WindowCommand::Maximize => {
                    let boxes: &[(f32, f32, f32)] = if large {
                        &[(-2.0, -5.5, 8.0), (-5.5, -2.0, 8.0)]
                    } else {
                        &[(-5.5, -5.5, 11.0)]
                    };
                    for &(x, y, side) in boxes {
                        let square = Rect::from_min_size(center + vec2(x, y), vec2(side, side));
                        painter.rect(
                            square,
                            0.0,
                            fade(base),
                            Stroke::new(1.0, Color32::WHITE),
                            StrokeKind::Inside,
                        );
                        painter.hline(
                            square.x_range(),
                            square.top() + 1.5,
                            Stroke::new(3.0, Color32::WHITE),
                        );
                    }
                }
                WindowCommand::Close => {
                    for side in [-1.0, 1.0] {
                        painter.line_segment(
                            [
                                center + vec2(-4.5, -4.5 * side),
                                center + vec2(4.5, 4.5 * side),
                            ],
                            white,
                        );
                    }
                }
            }
            if pressed(ui, &response) {
                self.window_command(ui.ctx(), command);
            }
        }
    }

    fn luna_menu(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        let mark = Rect::from_min_max(pos2(rect.right() - 38.0, rect.top()), rect.max);
        painter.rect_filled(mark, 0.0, Color32::WHITE);
        // An own mark in the corner: a bowl, as RiceField's icon.
        let center = mark.center() + vec2(0.0, -2.0);
        painter.add(egui::Shape::convex_polygon(
            (0..=12)
                .map(|step| {
                    let angle = std::f32::consts::PI * step as f32 / 12.0;
                    center + vec2(angle.cos() * 8.0, angle.sin() * 8.0)
                })
                .collect(),
            rgb(0x316ac5),
            Stroke::NONE,
        ));
        painter.add(egui::Shape::convex_polygon(
            (0..=12)
                .map(|step| {
                    let angle = std::f32::consts::PI * (1.0 + step as f32 / 12.0);
                    center + vec2(angle.cos() * 6.5, angle.sin() * 5.0 - 1.0)
                })
                .collect(),
            rgb(0xe9c46a),
            Stroke::NONE,
        ));
        painter.vline(mark.left(), mark.y_range(), Stroke::new(1.0, rgb(0xd8d2bd)));
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, rgb(0xd8d2bd)),
        );
        let mut x = rect.left() + 2.0;
        let mut buttons = Vec::new();
        for name in ["File", "Edit", "View", "Favorites", "Tools", "Help"] {
            let label = i18n::tr(name);
            let width = text_width(&painter, label, look.font()) + 13.0;
            let area = Rect::from_min_size(pos2(x, rect.top() + 1.0), vec2(width, 19.0));
            x += width;
            let response = hot(ui, area, ("menu", name), label, true);
            let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
            let lit = open || response.hovered();
            if lit {
                painter.rect_filled(area, 0.0, look.select);
            }
            text(
                &painter,
                area.center(),
                Align2::CENTER_CENTER,
                label,
                look.font(),
                if lit { Color32::WHITE } else { look.text },
                width,
            );
            buttons.push((name, response, open));
        }
        // With one menu open, pointing at another opens that one.
        if buttons.iter().any(|(_, _, open)| *open) {
            for (_, response, open) in &buttons {
                if !open && response.contains_pointer() {
                    Popup::open_id(ui.ctx(), Popup::default_response_id(response));
                }
            }
        }
        for (name, response, _) in &buttons {
            drop_menu(look, response, |ui| {
                ui.set_min_width(150.0);
                match *name {
                    "File" => self.luna_file(ui, look),
                    "Edit" => self.luna_edit(ui, look),
                    "View" => self.luna_view(ui, look),
                    "Favorites" => self.luna_favorites(ui, look),
                    "Tools" => self.luna_tools(ui, look),
                    _ => self.luna_help(ui, look),
                }
            });
        }
    }

    fn luna_file(&mut self, ui: &mut Ui, look: &Look) {
        let chosen = !self.current().selected.is_empty();
        let folder = self.in_folder();
        if menu_item(ui, look, None, i18n::tr("Open"), "", chosen) {
            self.open_selected();
        }
        if folder {
            menu_sub(ui, look, None, i18n::tr("New"), |ui| {
                self.new_menu(ui, look)
            });
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Create shortcut"), "", chosen) {
            self.link_selected(self.current().path.clone());
        }
        if menu_item(ui, look, None, i18n::tr("Delete"), "Del", chosen) {
            self.ask_trash();
        }
        if menu_item(ui, look, None, i18n::tr("Rename"), "F2", chosen) {
            self.rename_selected();
        }
        if menu_item(ui, look, None, i18n::tr("Properties"), "", chosen || folder) {
            self.show_properties();
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Open new window"), "Ctrl+N", true) {
            self.spawn_window();
        }
        if menu_item(ui, look, None, i18n::tr("Close"), "", true) {
            self.window_command(ui.ctx(), WindowCommand::Close);
        }
    }

    fn luna_edit(&mut self, ui: &mut Ui, look: &Look) {
        let chosen = !self.current().selected.is_empty();
        let folder = self.in_folder();
        if menu_item(
            ui,
            look,
            None,
            i18n::tr("Undo"),
            "Ctrl+Z",
            self.latest_undo().is_some() && !self.busy,
        ) {
            self.undo_latest();
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Cut"), "Ctrl+X", chosen) {
            self.copy_selection(true);
        }
        if menu_item(ui, look, None, copy_label(), "Ctrl+C", chosen) {
            self.copy_selection(false);
        }
        if menu_item(ui, look, None, i18n::tr("Paste"), "Ctrl+V", folder) {
            self.paste();
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Select All"), "Ctrl+A", folder) {
            self.select_everything();
        }
        if menu_item(
            ui,
            look,
            None,
            i18n::tr("Invert Selection"),
            "Ctrl+I",
            folder,
        ) {
            self.invert_selection();
        }
    }

    fn luna_view(&mut self, ui: &mut Ui, look: &Look) {
        if menu_check(ui, look, self.native.status_bar, i18n::tr("Status Bar")) {
            self.native.status_bar = !self.native.status_bar;
        }
        menu_sub(ui, look, None, i18n::tr("Explorer Bar"), |ui| {
            if menu_check(ui, look, self.native.search_open, i18n::tr("Search")) {
                self.luna_toggle_search();
            }
            if menu_check(ui, look, self.native.folders_pane, i18n::tr("Folders")) {
                self.luna_toggle_folders();
            }
            if menu_check(ui, look, self.config.show_sidebar, i18n::tr("Common Tasks")) {
                self.config.show_sidebar = !self.config.show_sidebar;
                self.dirty_config = true;
            }
        });
        menu_line(ui, look);
        self.view_menu(ui, look);
        menu_line(ui, look);
        menu_sub(ui, look, None, i18n::tr("Arrange Icons By"), |ui| {
            self.sort_menu(ui, look);
        });
        menu_sub(ui, look, None, i18n::tr("Go To"), |ui| {
            let (back, forward) = (
                !self.current().back.is_empty(),
                !self.current().forward.is_empty(),
            );
            if menu_item(ui, look, None, i18n::tr("Back"), "Alt+Left", back) {
                self.history(true);
            }
            if menu_item(ui, look, None, i18n::tr("Forward"), "Alt+Right", forward) {
                self.history(false);
            }
            if menu_item(ui, look, None, i18n::tr("Up One Level"), "", true) {
                self.parent();
            }
            menu_line(ui, look);
            if menu_item(ui, look, None, i18n::tr("My Computer"), "", true) {
                self.navigate(PathBuf::from(COMPUTER));
            }
        });
        if menu_item(ui, look, None, i18n::tr("Refresh"), "F5", true) {
            self.luna_refresh();
        }
    }

    fn luna_favorites(&mut self, ui: &mut Ui, look: &Look) {
        let path = self.current().path.clone();
        let kept = self.config.bookmarks.contains(&path);
        let label = if kept {
            i18n::tr("Remove from Favorites")
        } else {
            i18n::tr("Add to Favorites")
        };
        if menu_item(ui, look, None, label, "", self.in_folder()) {
            self.pin(&path);
        }
        if !self.config.bookmarks.is_empty() {
            menu_line(ui, look);
        }
        for path in self.config.bookmarks.clone() {
            let picture = self.path_picture(look, &path);
            let title = self.folder_title(look, &path);
            if menu_item(ui, look, Some(&picture), &title, "", true) {
                self.navigate(path);
            }
        }
    }

    fn luna_tools(&mut self, ui: &mut Ui, look: &Look) {
        if menu_item(ui, look, None, i18n::tr("Map network drive…"), "", true) {
            self.open_network_login(String::new());
        }
        if menu_item(
            ui,
            look,
            None,
            i18n::tr("Search for network computers"),
            "",
            true,
        ) {
            self.open_discovery();
        }
        menu_line(ui, look);
        self.more_menu(ui, look, None);
    }

    fn luna_help(&mut self, ui: &mut Ui, look: &Look) {
        if menu_item(ui, look, None, i18n::tr("Keyboard shortcuts"), "F1", true) {
            self.dialog = Some(Dialog::Shortcuts {
                filter: String::new(),
            });
        }
        menu_line(ui, look);
        let about = format!("RiceField {}", env!("CARGO_PKG_VERSION"));
        menu_item(ui, look, None, &about, "", false);
    }

    fn luna_toggle_folders(&mut self) {
        self.native.folders_pane = !self.native.folders_pane;
        self.native.search_open = false;
    }

    fn luna_toggle_search(&mut self) {
        self.native.search_open = !self.native.search_open;
        self.native.folders_pane = false;
        self.focus_search = self.native.search_open;
        if !self.native.search_open && !self.current().query.is_empty() {
            self.clear_query();
        }
    }

    fn luna_refresh(&mut self) {
        self.refresh_drives();
        if self.current().remote_uri.is_some() || self.in_folder() {
            self.scan(self.active);
        }
    }

    /// Frame of a raised (hovered) or sunken (pressed) bar button.
    fn luna_frame(painter: &Painter, rect: Rect, response: &Response, on: bool, enabled: bool) {
        let down = response.is_pointer_button_down_on() && enabled;
        if !(on || down || response.hovered() && enabled) {
            return;
        }
        let fill = if on || down {
            rgb(0xe3e0d2)
        } else {
            rgb(0xf7f6f0)
        };
        let line = if on || down {
            rgb(0x9d9c99)
        } else {
            rgb(0xcecab9)
        };
        painter.rect(rect, 3.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    }

    fn luna_buttons(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        painter.hline(
            rect.x_range(),
            rect.top() + 0.5,
            Stroke::new(1.0, Color32::WHITE),
        );
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, rgb(0xd8d2bd)),
        );
        let mut x = rect.left() + 4.0;
        let (top, height) = (rect.top() + 3.0, rect.height() - 6.0);
        let (back, forward) = (
            !self.current().back.is_empty(),
            !self.current().forward.is_empty(),
        );
        let up = self.current().remote_uri.is_some() || !is_computer(&self.current().path);
        let (search, folders) = (self.native.search_open, self.native.folders_pane);
        let roomy = rect.width() >= 520.0;
        // Name, picture, label, arrow, enabled, pressed in, line before it.
        for (name, icon, label, arrow, enabled, on, line) in [
            ("Back", "cmd/nav-back", true, true, back, false, false),
            (
                "Forward",
                "cmd/nav-forward",
                false,
                true,
                forward,
                false,
                false,
            ),
            ("Up", "cmd/nav-up", false, false, up, false, false),
            ("Search", "luna/search", roomy, false, true, search, true),
            ("Folders", "cmd/folders", roomy, false, true, folders, false),
            ("Views", "cmd/view-tiles", false, true, true, false, true),
        ] {
            if line {
                let (at, rows) = (x + 2.0, top + 3.0..=top + height - 3.0);
                painter.vline(at, rows.clone(), Stroke::new(1.0, rgb(0xc5c2b2)));
                painter.vline(at + 1.0, rows, Stroke::new(1.0, Color32::WHITE));
                x += 7.0;
            }
            let words = if label {
                text_width(&painter, i18n::tr(name), look.font()) + 7.0
            } else {
                0.0
            };
            let width = 31.0 + words + if arrow { 13.0 } else { 0.0 };
            let area = Rect::from_min_size(pos2(x, top), vec2(width, height));
            x += width + 2.0;
            let title = i18n::tr(name);
            let response = hot(ui, area, ("bar", name), title, enabled).on_hover_text(title);
            Self::luna_frame(&painter, area, &response, on, enabled);
            shell_art::paint(
                &painter,
                icon,
                Rect::from_center_size(pos2(area.left() + 16.0, area.center().y), vec2(24.0, 24.0)),
                Color32::from_white_alpha(if enabled { 255 } else { 90 }),
            );
            let ink = if enabled { look.text } else { rgb(0xa5a294) };
            if label {
                text(
                    &painter,
                    pos2(area.left() + 31.0, area.center().y),
                    Align2::LEFT_CENTER,
                    title,
                    look.font(),
                    ink,
                    area.width(),
                );
            }
            if arrow {
                luna_arrow(&painter, pos2(area.right() - 8.0, area.center().y), ink);
            }
            let on_arrow = arrow
                && ui
                    .input(|input| input.pointer.interact_pos())
                    .is_some_and(|at| at.x > area.right() - 15.0);
            match name {
                "Back" | "Forward" => {
                    if pressed(ui, &response) && !on_arrow {
                        self.history(name == "Back");
                    }
                    let menu = hot(
                        ui,
                        Rect::from_min_max(pos2(area.right() - 15.0, area.top()), area.max),
                        ("recent", name),
                        i18n::tr("Recent locations"),
                        enabled,
                    );
                    drop_menu(look, &menu, |ui| self.history_menu(ui, look));
                }
                "Up" if pressed(ui, &response) => self.parent(),
                "Search" if pressed(ui, &response) => self.luna_toggle_search(),
                "Folders" if pressed(ui, &response) => self.luna_toggle_folders(),
                "Views" => drop_menu(look, &response, |ui| self.view_menu(ui, look)),
                _ => {}
            }
        }
    }

    fn luna_address(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        let middle = rect.center().y;
        painter.hline(
            rect.x_range(),
            rect.top() + 0.5,
            Stroke::new(1.0, Color32::WHITE),
        );
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, rgb(0xaca899)),
        );
        let label = text(
            &painter,
            pos2(rect.left() + 8.0, middle),
            Align2::LEFT_CENTER,
            i18n::tr("Address"),
            look.font(),
            look.muted,
            90.0,
        );
        let go_word = i18n::tr("Go");
        let go_width = text_width(&painter, go_word, look.font()) + 30.0;
        let go = Rect::from_min_max(
            pos2(rect.right() - go_width - 4.0, rect.top() + 2.0),
            pos2(rect.right() - 4.0, rect.bottom() - 2.0),
        );
        let field = Rect::from_min_max(
            pos2(label.right() + 7.0, rect.top() + 1.5),
            pos2(go.left() - 5.0, rect.bottom() - 2.5),
        );
        painter.rect(
            field,
            0.0,
            Color32::WHITE,
            Stroke::new(1.0, rgb(0x7f9db9)),
            StrokeKind::Inside,
        );
        let icon = Rect::from_center_size(pos2(field.left() + 12.0, middle), vec2(16.0, 16.0));
        let picture = if self.current().remote_uri.is_some() {
            look.picture("network")
        } else {
            self.path_picture(look, &self.current().path)
        };
        shell_art::paint(&painter, &picture, icon, Color32::WHITE);
        let arrow = Rect::from_min_max(
            pos2(field.right() - 18.0, field.top() + 1.0),
            field.max - vec2(1.0, 1.0),
        );
        let inside = Rect::from_min_max(
            pos2(field.left() + 21.0, field.top() + 1.0),
            pos2(arrow.left(), field.bottom() - 1.0),
        );
        // Like the original: known folders show their name, others the path.
        let named = self.current().remote_uri.is_none()
            && !self.breadcrumb_edit_address
            && !self.focus_address
            && (is_computer(&self.current().path)
                || self
                    .places
                    .iter()
                    .any(|(name, path)| *name != "Filesystem" && *path == self.current().path));
        if named {
            let response = ui.interact(inside, ui.scope_id().with("address name"), Sense::click());
            text(
                &painter,
                pos2(inside.left() + 4.0, middle),
                Align2::LEFT_CENTER,
                &self.current_title(look),
                look.font(),
                look.text,
                inside.width() - 6.0,
            );
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            if response.clicked() {
                self.breadcrumb_edit_address = true;
                self.focus_address = true;
            }
        } else {
            self.address_edit(ui, look, inside);
        }
        let drop = hot(ui, arrow, "address list", i18n::tr("Locations"), true);
        let (light, deep) = if drop.hovered() {
            (rgb(0xfdfeff), rgb(0xbdd3fc))
        } else {
            (rgb(0xe1eafe), rgb(0xaec8f7))
        };
        painter.rect_filled(arrow, 2.0, deep);
        gradient(&painter, arrow.shrink(1.0), &[(0.0, light), (1.0, deep)]);
        luna_arrow(&painter, arrow.center(), rgb(0x4d6185));
        drop_menu(look, &drop, |ui| {
            ui.set_min_width((field.width() - 4.0).min(420.0));
            for (title, target) in self.crumbs(look) {
                let picture = match &target {
                    Target::Local(path) => self.path_picture(look, path),
                    Target::Remote(_) => look.picture("network"),
                };
                if menu_item(ui, look, Some(&picture), &title, "", true) {
                    self.go(&target);
                }
            }
            menu_line(ui, look);
            self.crumb_menu(ui, look, &Target::Local(PathBuf::from(COMPUTER)));
        });
        let response = hot(ui, go, "go", go_word, true);
        Self::luna_frame(&painter, go, &response, false, true);
        shell_art::paint(
            &painter,
            "cmd/go",
            Rect::from_center_size(pos2(go.left() + 12.0, middle), vec2(17.0, 17.0)),
            Color32::WHITE,
        );
        text(
            &painter,
            pos2(go.left() + 24.0, middle),
            Align2::LEFT_CENTER,
            go_word,
            look.font(),
            look.text,
            go_width,
        );
        if pressed(ui, &response) {
            let address = self.current().address.clone();
            self.navigate_address(address);
        }
    }

    /// One box of the task pane. `content` paints its rows.
    fn luna_box(
        &mut self,
        ui: &mut Ui,
        look: &Look,
        title: &'static str,
        content: impl FnOnce(&mut Self, &mut Ui),
    ) {
        let width = ui.available_width() - 24.0;
        let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
        let head = Rect::from_min_size(slot.min + vec2(12.0, 0.0), vec2(width, 25.0));
        let response = hot(ui, head, ("box", title), i18n::tr(title), true);
        let closed = self.native.closed_nodes.contains(title);
        let painter = ui.painter().clone();
        // White on the left, light blue on the right, round upper corners.
        for row in 0..25 {
            let inset = match row {
                0 => 3.0,
                1 => 2.0,
                2 | 3 => 1.0,
                _ => 0.0,
            };
            let mut mesh = egui::Mesh::default();
            let y = head.top() + row as f32;
            for (x, color) in [
                (head.left() + inset, Color32::WHITE),
                (head.right() - inset, rgb(0xc6d3f7)),
            ] {
                mesh.colored_vertex(pos2(x, y), color);
                mesh.colored_vertex(pos2(x, y + 1.0), color);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(1, 2, 3);
            painter.add(mesh);
        }
        let ink = if response.hovered() {
            rgb(0x428eff)
        } else {
            rgb(0x215dc6)
        };
        text(
            &painter,
            pos2(head.left() + 12.0, head.center().y),
            Align2::LEFT_CENTER,
            i18n::tr(title),
            // German headings are longer; a smaller size beats "Aufga…".
            if text_width(&painter, i18n::tr(title), look.bold()) > width - 42.0 {
                egui::FontId::new(look.bold().size - 1.5, look.font().family)
            } else {
                look.bold()
            },
            ink,
            width - 38.0,
        );
        let knob = pos2(head.right() - 14.0, head.center().y);
        painter.circle(knob, 8.5, Color32::WHITE, Stroke::new(1.0, rgb(0xb0c1ef)));
        for offset in [-3.0, 1.0] {
            let tip = if closed { 1.5 } else { -1.5 };
            painter.add(egui::Shape::line(
                vec![
                    knob + vec2(-3.0, offset + 1.0 - tip),
                    knob + vec2(0.0, offset + 1.0 + tip),
                    knob + vec2(3.0, offset + 1.0 - tip),
                ],
                Stroke::new(1.2, ink),
            ));
        }
        if pressed(ui, &response) {
            if closed {
                self.native.closed_nodes.remove(title);
            } else {
                self.native.closed_nodes.insert(title);
            }
        }
        if !closed {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                egui::Frame::new()
                    .fill(rgb(0xd6dff7))
                    .stroke(Stroke::new(1.0, Color32::WHITE))
                    .inner_margin(egui::Margin::symmetric(11, 7))
                    .show(ui, |ui| {
                        ui.set_width(width - 24.0);
                        ui.vertical(|ui| content(self, ui));
                    });
            });
        }
        ui.add_space(14.0);
    }

    fn luna_task(&self, ui: &mut Ui, look: &Look, icon: &str, label: &str) -> Response {
        let width = ui.available_width();
        let hovered_id = ui.scope_id().with(("task hover", label));
        let was = ui.data(|data| data.get_temp::<bool>(hovered_id).unwrap_or(false));
        let ink = if was { rgb(0x428eff) } else { rgb(0x215dc6) };
        let mut job = LayoutJob::simple(label.to_owned(), look.font(), ink, width - 22.0);
        if was {
            job.sections[0].format.underline = Stroke::new(1.0, ink);
        }
        let galley = ui.painter().layout_job(job);
        let height = galley.size().y.max(16.0) + 4.0;
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let response = hot(ui, rect, ("task", label), label, true);
        ui.data_mut(|data| data.insert_temp(hovered_id, response.hovered()));
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        shell_art::paint(
            ui.painter(),
            icon,
            Rect::from_min_size(rect.min + vec2(0.0, 1.0), vec2(16.0, 16.0)),
            Color32::WHITE,
        );
        ui.painter()
            .galley(pos2(rect.left() + 22.0, rect.top() + 2.0), galley, ink);
        response
    }

    fn luna_tasks(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        gradient(
            ui.painter(),
            rect,
            &[(0.0, rgb(0x7ba2e7)), (1.0, rgb(0x6375d6))],
        );
        egui::ScrollArea::vertical()
            .id_salt("luna_tasks")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.add_space(12.0);
                if is_computer(&self.current().path) && self.current().remote_uri.is_none() {
                    self.luna_box(ui, look, "System Tasks", |this, ui| {
                        this.luna_system(ui, look)
                    });
                } else if self.in_folder() {
                    self.luna_box(ui, look, "File and Folder Tasks", |this, ui| {
                        this.luna_file_tasks(ui, look);
                    });
                }
                self.luna_box(ui, look, "Other Places", |this, ui| {
                    this.luna_places(ui, look)
                });
                self.luna_box(ui, look, "Details", |this, ui| this.luna_details(ui, look));
            });
    }

    fn luna_system(&mut self, ui: &mut Ui, look: &Look) {
        let chosen = self
            .native
            .page_selected
            .clone()
            .and_then(|path| self.drives().into_iter().find(|drive| drive.path == path));
        if let Some(drive) = chosen {
            if drive.path.is_absolute()
                && self
                    .luna_task(ui, look, "cmd/info", i18n::tr("View drive information"))
                    .clicked()
            {
                self.open_properties(drive.path.clone());
            }
            if drive.can_eject()
                && self
                    .luna_task(ui, look, "cmd/eject", i18n::tr("Eject this disk"))
                    .clicked()
            {
                self.eject_drive(&drive);
            }
        }
        if self
            .luna_task(ui, look, "cmd/connect", i18n::tr("Map network drive…"))
            .clicked()
        {
            self.open_network_login(String::new());
        }
        if self
            .luna_task(ui, look, "cmd/refresh-luna", i18n::tr("Refresh"))
            .clicked()
        {
            self.refresh_drives();
        }
    }

    fn luna_file_tasks(&mut self, ui: &mut Ui, look: &Look) {
        let count = self.current().selected.len();
        if count == 0 {
            if self
                .luna_task(ui, look, "cmd/new-folder", i18n::tr("Make a new folder"))
                .clicked()
            {
                self.create_folder(menus::new_folder_name(Skin::Luna));
            }
            if self
                .luna_task(ui, look, "cmd/paste", i18n::tr("Paste files here"))
                .clicked()
            {
                self.paste();
            }
            return;
        }
        let folder = count == 1
            && self
                .current()
                .entries
                .iter()
                .any(|entry| entry.is_dir && self.current().selected.contains(&entry.path));
        let (rename, cut, copy, zip, delete) = if count > 1 {
            (
                "Rename the selected items",
                "Move the selected items",
                "Copy the selected items",
                "Compress the selected items",
                "Delete the selected items",
            )
        } else if folder {
            (
                "Rename this folder",
                "Move this folder",
                "Copy this folder",
                "Compress this folder",
                "Delete this folder",
            )
        } else {
            (
                "Rename this file",
                "Move this file",
                "Copy this file",
                "Compress this file",
                "Delete this file",
            )
        };
        if self
            .luna_task(ui, look, "cmd/rename", i18n::tr(rename))
            .clicked()
        {
            self.rename_selected();
        }
        if self
            .luna_task(ui, look, "cmd/move", i18n::tr(cut))
            .clicked()
        {
            self.copy_selection(true);
        }
        if self
            .luna_task(ui, look, "cmd/copy", i18n::tr(copy))
            .clicked()
        {
            self.copy_selection(false);
        }
        if self.luna_task(ui, look, "cmd/zip", i18n::tr(zip)).clicked() {
            self.open_archive_create();
        }
        if self
            .luna_task(ui, look, "cmd/delete-luna", i18n::tr(delete))
            .clicked()
        {
            self.ask_trash();
        }
    }

    fn luna_places(&mut self, ui: &mut Ui, look: &Look) {
        let here = self.current().path.clone();
        let mut places: Vec<(String, PathBuf)> = Vec::new();
        if self.in_folder()
            && let Some(parent) = here.parent()
            && parent != Path::new("/")
        {
            places.push((self.folder_title(look, parent), parent.to_path_buf()));
        }
        for label in ["Desktop", "Documents", "Pictures", "Music"] {
            if let Some(path) = self.place(label) {
                places.push((i18n::tr(label).to_owned(), path));
            }
        }
        places.push((i18n::tr("My Computer").to_owned(), PathBuf::from(COMPUTER)));
        let mut seen = BTreeSet::from([here]);
        for (label, path) in places {
            if !seen.insert(path.clone()) {
                continue;
            }
            let picture = self.path_picture(look, &path);
            let response = self.luna_task(ui, look, &picture, &label);
            self.native_place(ui, look, &response, &path);
        }
        if self
            .luna_task(ui, look, "luna/network", i18n::tr("My Network Places"))
            .clicked()
        {
            self.open_discovery();
        }
    }

    fn luna_details(&mut self, ui: &mut Ui, look: &Look) {
        let entries = Arc::clone(&self.current().entries);
        let chosen: Vec<&Entry> = entries
            .iter()
            .filter(|entry| self.current().selected.contains(&entry.path))
            .collect();
        let mut lines: Vec<(String, bool)> = Vec::new();
        match chosen.as_slice() {
            [] => {
                lines.push((self.current_title(look), true));
                lines.push((
                    if is_computer(&self.current().path) {
                        i18n::tr("System Folder")
                    } else {
                        i18n::tr("File folder")
                    }
                    .to_owned(),
                    false,
                ));
            }
            [entry] => {
                lines.push((entry.name().into_owned(), true));
                lines.push((type_name(entry, Skin::Luna), false));
                lines.push((
                    format!(
                        "{}: {}",
                        i18n::tr("Date Modified"),
                        date(entry.modified, Skin::Luna)
                    ),
                    false,
                ));
                if !entry.is_dir {
                    lines.push((
                        format!(
                            "{}: {}",
                            i18n::tr("Size"),
                            short_size(entry.size, Skin::Luna)
                        ),
                        false,
                    ));
                }
            }
            many => {
                let bytes = many.iter().map(|entry| entry.size).sum();
                lines.push((
                    i18n::template(
                        "{count} items selected",
                        &[("count", many.len().to_string())],
                    ),
                    true,
                ));
                lines.push((
                    format!(
                        "{}: {}",
                        i18n::tr("Total Size"),
                        short_size(bytes, Skin::Luna)
                    ),
                    false,
                ));
            }
        }
        for (line, strong) in lines {
            let font = if strong { look.bold() } else { look.font() };
            let job = LayoutJob::simple(line, font, look.text, ui.available_width());
            let galley = ui.painter().layout_job(job);
            let (rect, _) = ui.allocate_exact_size(
                vec2(
                    ui.available_width(),
                    galley.size().y + if strong { 2.0 } else { 5.0 },
                ),
                Sense::hover(),
            );
            ui.painter().galley(rect.min, galley, look.text);
        }
    }

    /// Header of the folder tree or the search companion.
    fn luna_pane_head(&mut self, ui: &mut Ui, look: &Look, title: &'static str) -> bool {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, look.chrome);
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, look.line),
        );
        text(
            &painter,
            pos2(rect.left() + 8.0, rect.center().y),
            Align2::LEFT_CENTER,
            i18n::tr(title),
            look.font(),
            look.text,
            rect.width() - 34.0,
        );
        let close =
            Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y), vec2(18.0, 18.0));
        self.glyph_button(
            ui,
            look,
            close,
            "close",
            8.0,
            i18n::tr("Close"),
            true,
            false,
        )
        .clicked()
    }

    fn luna_folders(&mut self, ui: &mut Ui, look: &Look) {
        let edge = ui.max_rect();
        ui.painter().vline(
            edge.right() - 0.5,
            edge.y_range(),
            Stroke::new(1.0, look.line),
        );
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if self.luna_pane_head(ui, look, "Folders") {
            self.native.folders_pane = false;
        }
        egui::ScrollArea::vertical()
            .id_salt("luna_folders")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.add_space(3.0);
                for label in ["Desktop", "Documents"] {
                    if let Some(path) = self.place(label) {
                        self.luna_tree(ui, look, &path, i18n::tr(label), 0);
                    }
                }
                let computer = PathBuf::from(COMPUTER);
                self.luna_tree(ui, look, &computer, i18n::tr("My Computer"), 0);
            });
    }

    fn luna_tree(&mut self, ui: &mut Ui, look: &Look, path: &Path, label: &str, depth: usize) {
        let computer = is_computer(path);
        let open = if computer {
            !self.native.closed_nodes.contains("tree computer")
        } else {
            self.tree_expanded.contains(path)
        };
        let silent = network_mounts::covers(&self.unreachable_mounts, path);
        if open && !computer && !silent {
            self.folder_tree.request(path.to_path_buf(), false);
        }
        let children: Option<Vec<PathBuf>> = if computer || silent {
            None
        } else {
            let hidden = self.config.show_hidden;
            match self.folder_tree.get(path) {
                Some(Ok(list)) => Some(
                    list.iter()
                        .filter(|child| {
                            hidden
                                || child
                                    .file_name()
                                    .is_none_or(|name| !name.to_string_lossy().starts_with('.'))
                        })
                        .cloned()
                        .collect(),
                ),
                Some(Err(_)) => Some(Vec::new()),
                None => None,
            }
        };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::hover());
        let response = hot(ui, rect, ("tree", path), label, true);
        let left = rect.left() + 6.0 + depth as f32 * 17.0;
        let painter = ui.painter().clone();
        let knob = Rect::from_center_size(pos2(left + 5.0, rect.center().y), vec2(9.0, 9.0));
        if !silent && children.as_ref().is_none_or(|list| !list.is_empty()) {
            let toggle = hot(
                ui,
                knob.expand(3.0),
                ("tree knob", path),
                i18n::tr("Expand or collapse"),
                true,
            );
            painter.rect(
                knob,
                1.0,
                rgb(0xf5f4ec),
                Stroke::new(1.0, rgb(0x7898b5)),
                StrokeKind::Inside,
            );
            let ink = Stroke::new(1.0, Color32::BLACK);
            let center = knob.center();
            painter.hline(center.x - 2.5..=center.x + 2.5, center.y, ink);
            if !open {
                painter.vline(center.x, center.y - 2.5..=center.y + 2.5, ink);
            }
            if toggle.clicked() {
                if computer {
                    if open {
                        self.native.closed_nodes.insert("tree computer");
                    } else {
                        self.native.closed_nodes.remove("tree computer");
                    }
                } else if open {
                    self.tree_expanded.remove(path);
                } else {
                    self.tree_expanded.insert(path.to_path_buf());
                }
            }
        }
        shell_art::paint(
            &painter,
            &self.path_picture(look, path),
            Rect::from_center_size(pos2(left + 20.0, rect.center().y), vec2(16.0, 16.0)),
            Color32::WHITE.gamma_multiply(self.place_opacity(path)),
        );
        let here = self.current().remote_uri.is_none() && self.current().path == path;
        let area = Rect::from_min_max(pos2(left + 30.0, rect.top()), rect.max);
        self.line_pill(&painter, look, area, label, here);
        self.native_place(ui, look, &response, path);
        if !open || depth > 24 {
            return;
        }
        if computer {
            for drive in self.drives() {
                if drive.path.is_absolute() {
                    self.luna_tree(ui, look, &drive.path, &drive.title, depth + 1);
                }
            }
            return;
        }
        for child in children.unwrap_or_default() {
            let name = child
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.luna_tree(ui, look, &child, &name, depth + 1);
        }
    }

    fn luna_search(&mut self, ui: &mut Ui, look: &Look) {
        let edge = ui.max_rect();
        ui.painter().vline(
            edge.right() - 0.5,
            edge.y_range(),
            Stroke::new(1.0, look.line),
        );
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if self.luna_pane_head(ui, look, "Search") {
            self.luna_toggle_search();
            return;
        }
        let rest = ui.available_rect_before_wrap();
        gradient(
            ui.painter(),
            rest,
            &[(0.0, rgb(0x7ba2e7)), (1.0, rgb(0x6375d6))],
        );
        let width = ui.available_width() - 24.0;
        ui.add_space(12.0);
        let left = ui.cursor().left() + 12.0;
        let card = Rect::from_min_size(pos2(left, ui.cursor().top()), vec2(width, 150.0));
        ui.painter().rect(
            card,
            4.0,
            rgb(0xd6dff7),
            Stroke::new(1.0, Color32::WHITE),
            StrokeKind::Inside,
        );
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(card.shrink(10.0))
                .layout(UiLayout::top_down(Align::Min)),
        );
        let ui = &mut inner;
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.label(
            egui::RichText::new(i18n::tr("All or part of the file name:"))
                .font(look.bold())
                .color(rgb(0x215dc6)),
        );
        let (field, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
        ui.painter().rect(
            field,
            0.0,
            Color32::WHITE,
            Stroke::new(1.0, rgb(0x7f9db9)),
            StrokeKind::Inside,
        );
        self.search_edit(ui, look, field.shrink(1.0), String::new());
        let (mut deep, mut inside) = (
            self.current().recursive_search,
            self.current().content_search,
        );
        let local = self.current().remote_uri.is_none();
        let changed = ui
            .checkbox(&mut deep, i18n::tr("Search in subfolders"))
            .changed()
            | ui.add_enabled(
                local,
                egui::Checkbox::new(&mut inside, i18n::tr("Search in file contents")),
            )
            .changed();
        if changed {
            let tab = self.current_mut();
            (tab.recursive_search, tab.content_search) = (deep, inside);
            tab.search_pending = None;
            self.scan(self.active);
        }
        if ui.button(i18n::tr("Clear")).clicked() {
            self.clear_query();
        }
    }

    fn luna_status(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        painter.hline(
            rect.x_range(),
            rect.top() + 0.5,
            Stroke::new(1.0, rgb(0xaca899)),
        );
        painter.hline(
            rect.x_range(),
            rect.top() + 1.5,
            Stroke::new(1.0, Color32::WHITE),
        );
        let middle = rect.center().y + 1.0;
        let (all, chosen) = self.counts(look);
        let (message, error) = match (self.activity(), chosen) {
            (Some(activity), _) => activity,
            (None, Some(chosen)) => (chosen, false),
            (None, None) => (all, false),
        };
        let place = if self.current().remote_uri.is_some() {
            ("network", i18n::tr("Network"))
        } else {
            ("computer", i18n::tr("My Computer"))
        };
        let right = rect.right() - 168.0;
        text(
            &painter,
            pos2(rect.left() + 6.0, middle),
            Align2::LEFT_CENTER,
            &message,
            look.font(),
            if error { rgb(0xb02a1a) } else { look.text },
            right - rect.left() - 14.0,
        );
        for x in [right, rect.right() - 16.0] {
            painter.vline(
                x,
                rect.top() + 4.0..=rect.bottom() - 3.0,
                Stroke::new(1.0, rgb(0xc5c2b2)),
            );
            painter.vline(
                x + 1.0,
                rect.top() + 4.0..=rect.bottom() - 3.0,
                Stroke::new(1.0, Color32::WHITE),
            );
        }
        shell_art::paint(
            &painter,
            &look.picture(place.0),
            Rect::from_center_size(pos2(right + 13.0, middle), vec2(16.0, 16.0)),
            Color32::WHITE,
        );
        text(
            &painter,
            pos2(right + 25.0, middle),
            Align2::LEFT_CENTER,
            place.1,
            look.font(),
            look.text,
            120.0,
        );
        for step in 0..3 {
            for dot in 0..=step {
                let at = pos2(
                    rect.right() - 4.0 - dot as f32 * 4.0,
                    rect.bottom() - 12.0 + step as f32 * 4.0,
                );
                painter.rect_filled(
                    Rect::from_center_size(at, vec2(2.0, 2.0)),
                    0.0,
                    rgb(0xb8b4a2),
                );
            }
        }
    }
}

fn bar_bottom(id: &'static str, height: f32, fill: Color32) -> egui::Panel {
    egui::Panel::bottom(id)
        .exact_size(height)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(fill))
}

fn luna_arrow(painter: &Painter, center: Pos2, ink: Color32) {
    painter.add(egui::Shape::convex_polygon(
        vec![
            center + vec2(-3.5, -1.5),
            center + vec2(3.5, -1.5),
            center + vec2(0.0, 2.0),
        ],
        ink,
        Stroke::NONE,
    ));
}
