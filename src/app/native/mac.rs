//! macOS Big Sur Finder: a sidebar over the full height, one toolbar with the
//! title and the window buttons at its right end, and an inset list or icon view.

use super::*;

const TOOLBAR: f32 = 52.0;
const RADIUS: u8 = 10;
/// Width of the minimise, zoom and close group.
const LIGHTS_WIDTH: f32 = 60.0;

impl Explorer {
    pub(super) fn mac_shell(&mut self, ui: &mut Ui, look: &Look) {
        let full = ui.ctx().content_rect();
        let large = ui.input(maximized);
        let round = if large { 0 } else { RADIUS };
        ui.painter().rect_filled(full, round, look.content);
        let sidebar = self.config.show_sidebar && full.width() > 560.0;
        if sidebar {
            egui::Panel::left("mac_sidebar")
                .resizable(true)
                .default_size(190.0)
                .size_range(150.0..=320.0)
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    let rect = ui.max_rect();
                    let corners = egui::CornerRadius {
                        nw: round,
                        sw: round,
                        ne: 0,
                        se: 0,
                    };
                    let fill = if look.dark {
                        rgb(0x29292b)
                    } else {
                        rgb(0xebeaec)
                    };
                    ui.painter().rect_filled(rect, corners, fill);
                    ui.painter().vline(
                        rect.right() - 0.5,
                        rect.y_range(),
                        Stroke::new(
                            1.0,
                            if look.dark {
                                rgb(0x0c0c0d)
                            } else {
                                rgb(0xd5d4d6)
                            },
                        ),
                    );
                    self.mac_sidebar(ui, look);
                });
        }
        egui::Panel::top("mac_toolbar")
            .exact_size(TOOLBAR)
            .show_separator_line(false)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let corners = egui::CornerRadius {
                    nw: if sidebar { 0 } else { round },
                    ne: round,
                    sw: 0,
                    se: 0,
                };
                ui.painter().rect_filled(rect, corners, look.chrome);
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(1.0, look.line),
                );
                self.mac_toolbar(ui, look);
            });
        self.native_tabs(ui, look);
        self.recovery_banner(ui);
        self.transfer_strip(ui);
        let foot = egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: if sidebar { 0 } else { round },
            se: round,
        };
        // The Finder has no status bar by default. A short line appears while
        // something runs or failed, so no result is ever lost.
        let note = self.activity();
        if note.is_some() {
            egui::Panel::bottom("mac_status")
                .exact_size(24.0)
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| self.mac_status(ui, look, foot, note));
        } else if round > 0 {
            // Keep rows out of the round lower corners.
            egui::Panel::bottom("mac_foot")
                .exact_size(8.0)
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    // A radius is cut to half the height of its rectangle, so
                    // draw a taller one and show only its lower end.
                    let rect = ui.max_rect();
                    let tall = Rect::from_min_max(rect.min - vec2(0.0, 24.0), rect.max);
                    ui.painter()
                        .with_clip_rect(rect)
                        .rect_filled(tall, foot, look.content);
                });
        }
        self.preview_panel(ui);
        self.native_main(ui, look);
        if !large {
            let line = if look.dark {
                rgb(0x4a4a4c)
            } else {
                rgb(0xc4c4c6)
            };
            ui.painter()
                .rect_stroke(full, round, Stroke::new(1.0, line), StrokeKind::Inside);
        }
    }

    /// Minimise, zoom and close at the right end of the toolbar, close in the
    /// outer corner (owner decision 2026-12-17); the signs appear when
    /// pointing at them. `right` is the right edge of the group.
    fn mac_lights(&mut self, ui: &mut Ui, right: f32, middle: f32) {
        let active = focused(ui);
        let left = right - LIGHTS_WIDTH + 3.0;
        let area = Rect::from_min_size(pos2(left - 3.0, middle - 10.0), vec2(LIGHTS_WIDTH, 20.0));
        let over = ui.rect_contains_pointer(area);
        let painter = ui.painter().clone();
        for (index, (name, command, color, line)) in [
            (
                i18n::tr("Minimize"),
                WindowCommand::Minimize,
                0xfebc2e,
                0xe0a025,
            ),
            (
                i18n::tr("Maximize"),
                WindowCommand::Maximize,
                0x28c840,
                0x1fac2f,
            ),
            (i18n::tr("Close"), WindowCommand::Close, 0xff5f57, 0xe14942),
        ]
        .into_iter()
        .enumerate()
        {
            let center = pos2(left + 6.0 + index as f32 * 20.0, middle);
            let response = hot(
                ui,
                Rect::from_center_size(center, vec2(16.0, 18.0)),
                ("light", index),
                name,
                true,
            );
            let (fill, edge) = if active || over {
                (rgb(color), rgb(line))
            } else if self.theme.is_dark() {
                (rgb(0x565658), rgb(0x636365))
            } else {
                (rgb(0xcfcdd0), rgb(0xbcbabd))
            };
            painter.circle(center, 6.0, fill, Stroke::new(0.6, edge));
            if over {
                let ink = Stroke::new(1.2, Color32::from_black_alpha(140));
                match command {
                    WindowCommand::Close => {
                        for side in [-1.0, 1.0] {
                            painter.line_segment(
                                [
                                    center + vec2(-2.6, -2.6 * side),
                                    center + vec2(2.6, 2.6 * side),
                                ],
                                ink,
                            );
                        }
                    }
                    WindowCommand::Minimize => {
                        painter.hline(center.x - 3.4..=center.x + 3.4, center.y, ink);
                    }
                    WindowCommand::Maximize => {
                        for side in [-1.0, 1.0] {
                            painter.add(egui::Shape::convex_polygon(
                                vec![
                                    center + vec2(3.0, -3.0) * side,
                                    center + vec2(-1.2, -3.0) * side,
                                    center + vec2(3.0, 1.2) * side,
                                ],
                                ink.color,
                                Stroke::NONE,
                            ));
                        }
                    }
                }
            }
            if pressed(ui, &response) {
                self.window_command(ui.ctx(), command);
            }
        }
    }

    fn mac_toolbar(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        self.title_area(ui, look, rect, "title");
        let middle = rect.center().y;
        let mut x = rect.left() + 12.0;
        self.mac_lights(ui, rect.right() - 12.0, middle);
        let (back, forward) = (
            !self.current().back.is_empty(),
            !self.current().forward.is_empty(),
        );
        for (glyph, name, enabled, backwards) in [
            ("chevron-left", i18n::tr("Back"), back, true),
            ("chevron-right", i18n::tr("Forward"), forward, false),
        ] {
            let area = Rect::from_min_size(pos2(x, middle - 14.0), vec2(30.0, 28.0));
            x += 32.0;
            let response = self.glyph_button(ui, look, area, glyph, 15.0, name, enabled, false);
            if pressed(ui, &response) {
                self.history(backwards);
            }
            context_menu(look, &response, |ui| self.history_menu(ui, look));
        }
        x += 8.0;

        // From the right: search, more, sort, view switcher.
        let open = self.native.search_open || !self.current().query.is_empty();
        let mut right = rect.right() - 12.0 - LIGHTS_WIDTH - 10.0;
        if open || self.focus_search {
            self.native.search_open = true;
            let width = (rect.width() * 0.34).clamp(120.0, 220.0);
            let field = Rect::from_min_max(
                pos2(right - width, middle - 14.0),
                pos2(right, middle + 14.0),
            );
            right -= width + 8.0;
            self.mac_search(ui, look, field);
        } else {
            let area = Rect::from_min_size(pos2(right - 32.0, middle - 14.0), vec2(32.0, 28.0));
            right -= 38.0;
            let name = i18n::tr("Search");
            if self
                .glyph_button(ui, look, area, "search", 16.0, name, true, false)
                .clicked()
            {
                self.native.search_open = true;
                self.focus_search = true;
            }
        }
        let more = Rect::from_min_size(pos2(right - 40.0, middle - 14.0), vec2(40.0, 28.0));
        right -= 46.0;
        let response = self.glyph_button(
            ui,
            look,
            more,
            "more",
            17.0,
            i18n::tr("Actions"),
            true,
            false,
        );
        drop_menu(look, &response, |ui| self.mac_actions(ui, look));
        if rect.width() > 430.0 {
            let sort = Rect::from_min_size(pos2(right - 34.0, middle - 14.0), vec2(34.0, 28.0));
            right -= 40.0;
            let response = self.glyph_button(
                ui,
                look,
                sort,
                "sort",
                16.0,
                i18n::tr("Sort By"),
                true,
                false,
            );
            drop_menu(look, &response, |ui| self.sort_menu(ui, look));
        }
        if rect.width() > 380.0 {
            for (glyph, view, name) in [
                ("compact", "compact", i18n::tr("as Compact List")),
                ("list", "list", i18n::tr("as List")),
                ("grid", "grid", i18n::tr("as Icons")),
            ] {
                let area = Rect::from_min_size(pos2(right - 32.0, middle - 14.0), vec2(32.0, 28.0));
                right -= 33.0;
                let on = self.config.view == view;
                if self
                    .glyph_button(ui, look, area, glyph, 16.0, name, true, on)
                    .clicked()
                {
                    self.set_view(view);
                }
            }
        }
        if self.breadcrumb_edit_address || self.focus_address {
            self.breadcrumb_edit_address = true;
            let field =
                Rect::from_min_max(pos2(x, middle - 13.0), pos2(right - 10.0, middle + 13.0));
            mac_field(ui.painter(), look, field, true);
            self.address_edit(ui, look, field.shrink2(vec2(4.0, 1.0)));
            return;
        }
        let title = text(
            ui.painter(),
            pos2(x, middle),
            Align2::LEFT_CENTER,
            &self.current_title(look),
            look.bold_sized(15.0),
            if focused(ui) { look.text } else { look.muted },
            right - x - 12.0,
        );
        // The way up hides behind the title, as Command-click does.
        let response = ui.interact(
            title.expand(4.0),
            ui.scope_id().with("title path"),
            Sense::click(),
        );
        context_menu(look, &response, |ui| {
            for (label, target) in self.crumbs(look).into_iter().rev() {
                let picture = match &target {
                    Target::Local(path) => self.path_picture(look, path),
                    Target::Remote(_) => look.picture("network"),
                };
                if menu_item(ui, look, Some(&picture), &label, "", true) {
                    self.go(&target);
                }
            }
        });
        if response.double_clicked() {
            self.window_command(ui.ctx(), WindowCommand::Maximize);
        }
    }

    fn mac_search(&mut self, ui: &mut Ui, look: &Look, rect: Rect) {
        mac_field(ui.painter(), look, rect, false);
        shell_art::paint(
            ui.painter(),
            "glyph/search",
            Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(13.0, 13.0)),
            look.muted,
        );
        let field = Rect::from_min_max(
            pos2(rect.left() + 23.0, rect.top() + 1.0),
            pos2(rect.right() - 24.0, rect.bottom() - 1.0),
        );
        let search = self.search_edit(ui, look, field, i18n::tr("Search").to_owned());
        if search.has_focus() {
            ui.painter().rect_stroke(
                rect,
                6.0,
                Stroke::new(2.0, look.accent.gamma_multiply(0.6)),
                StrokeKind::Outside,
            );
        }
        let close =
            Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y), vec2(18.0, 18.0));
        let cleared = !self.current().query.is_empty()
            && self
                .glyph_button(
                    ui,
                    look,
                    close,
                    "close",
                    8.0,
                    i18n::tr("Clear"),
                    true,
                    false,
                )
                .clicked();
        if cleared {
            self.clear_query();
            search.request_focus();
        } else if search.lost_focus() && self.current().query.is_empty() {
            self.native.search_open = false;
        }
    }

    fn mac_actions(&mut self, ui: &mut Ui, look: &Look) {
        let chosen = !self.current().selected.is_empty();
        let folder = self.in_folder();
        if menu_item(
            ui,
            look,
            None,
            i18n::tr("New Folder"),
            "Ctrl+Shift+N",
            folder,
        ) {
            self.create_folder(menus::new_folder_name(Skin::Mac));
        }
        if menu_item(ui, look, None, i18n::tr("New Window"), "Ctrl+N", true) {
            self.spawn_window();
        }
        if menu_item(ui, look, None, i18n::tr("New Tab"), "Ctrl+T", true) {
            self.tab_command(TabCommand::New);
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Open"), "", chosen) {
            self.open_selected();
        }
        if menu_item(ui, look, None, i18n::tr("Get Info"), "", chosen || folder) {
            self.show_properties();
        }
        if menu_item(ui, look, None, i18n::tr("Move to Trash"), "Del", chosen) {
            self.ask_trash();
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, copy_label(), "Ctrl+C", chosen) {
            self.copy_selection(false);
        }
        if menu_item(ui, look, None, i18n::tr("Paste"), "Ctrl+V", folder) {
            self.paste();
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Enclosing Folder"), "Alt+Up", true) {
            self.parent();
        }
        if menu_check(ui, look, self.config.show_sidebar, i18n::tr("Show Sidebar")) {
            self.config.show_sidebar = !self.config.show_sidebar;
            self.dirty_config = true;
        }
        menu_line(ui, look);
        self.more_menu(ui, look, None);
    }

    fn mac_heading(&self, ui: &mut Ui, look: &Look, title: &str) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        text(
            ui.painter(),
            pos2(rect.left() + 18.0, rect.center().y + 1.0),
            Align2::LEFT_CENTER,
            title,
            look.bold_sized(11.0),
            if look.dark {
                rgb(0x8e8e92)
            } else {
                rgb(0x9b999d)
            },
            rect.width() - 30.0,
        );
    }

    fn mac_row(
        &self,
        ui: &mut Ui,
        look: &Look,
        glyph: &str,
        label: &str,
        selected: bool,
        opacity: f32,
    ) -> Response {
        let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        let rect = slot.shrink2(vec2(10.0, 0.0));
        let response = hot(ui, rect, ("side", glyph, label), label, true);
        if selected {
            let fill = if look.dark {
                Color32::from_white_alpha(28)
            } else {
                Color32::from_black_alpha(24)
            };
            ui.painter().rect_filled(rect, 6.0, fill);
        }
        shell_art::paint(
            ui.painter(),
            glyph,
            Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(17.0, 17.0)),
            look.accent.gamma_multiply(opacity),
        );
        text(
            ui.painter(),
            pos2(rect.left() + 32.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            look.font(),
            look.text.gamma_multiply(opacity),
            rect.width() - 54.0,
        );
        response
    }

    fn mac_sidebar(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        let top = Rect::from_min_size(rect.min, vec2(rect.width(), TOOLBAR));
        self.title_area(ui, look, top, "sidebar title");
        ui.add_space(TOOLBAR);
        let here = match &self.current().remote_uri {
            Some(_) => None,
            None => Some(self.current().path.clone()),
        };
        egui::ScrollArea::vertical()
            .id_salt("mac_sidebar")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                self.mac_heading(ui, look, i18n::tr("Favorites"));
                let mut taken = false;
                for label in [
                    "Home",
                    "Desktop",
                    "Documents",
                    "Downloads",
                    "Pictures",
                    "Music",
                    "Videos",
                ] {
                    let Some(path) = self.place(label) else {
                        continue;
                    };
                    let glyph = match label {
                        "Home" => "glyph/home",
                        "Desktop" => "glyph/desktop",
                        "Documents" => "glyph/documents",
                        "Downloads" => "glyph/downloads",
                        "Pictures" => "glyph/pictures",
                        "Music" => "glyph/music",
                        _ => "glyph/video",
                    };
                    let name = if label == "Home" {
                        self.folder_title(look, &path)
                    } else {
                        i18n::tr(label).to_owned()
                    };
                    let selected = here.as_ref() == Some(&path);
                    taken |= selected;
                    let response = self.mac_row(ui, look, glyph, &name, selected, 1.0);
                    self.native_place(ui, look, &response, &path);
                }
                for path in self.config.bookmarks.clone() {
                    let selected = !taken && here.as_ref() == Some(&path);
                    taken |= selected;
                    let name = self.folder_title(look, &path);
                    let opacity = self.place_opacity(&path);
                    let response = self.mac_row(ui, look, "glyph/folder", &name, selected, opacity);
                    self.native_place(ui, look, &response, &path);
                }
                ui.add_space(10.0);
                self.mac_heading(ui, look, i18n::tr("Locations"));
                let computer = PathBuf::from(COMPUTER);
                let at_computer = here.as_deref().is_some_and(is_computer);
                let response = self.mac_row(
                    ui,
                    look,
                    "glyph/computer",
                    i18n::tr("Computer"),
                    at_computer,
                    1.0,
                );
                self.native_place(ui, look, &response, &computer);
                for drive in self.drives() {
                    let selected = !taken && here.as_ref() == Some(&drive.path);
                    let opacity = if drive.reachable { 1.0 } else { 0.45 };
                    let response =
                        self.mac_row(ui, look, drive.glyph(), &drive.title, selected, opacity);
                    let eject = Rect::from_center_size(
                        pos2(response.rect.right() - 13.0, response.rect.center().y),
                        vec2(18.0, 18.0),
                    );
                    if drive.can_eject() {
                        let name = format!("{} {}", i18n::tr("Eject"), drive.title);
                        if self
                            .glyph_button(ui, look, eject, "eject", 10.0, &name, true, false)
                            .clicked()
                        {
                            self.eject_drive(&drive);
                        }
                    }
                    if pressed(ui, &response) {
                        self.open_drive(&drive);
                    }
                    context_menu(look, &response, |ui| self.any_drive_menu(ui, look, &drive));
                }
                let response =
                    self.mac_row(ui, look, "glyph/network", i18n::tr("Network"), false, 1.0);
                if pressed(ui, &response) {
                    self.open_discovery();
                }
                context_menu(look, &response, |ui| self.network_menu(ui, look));
                ui.add_space(10.0);
            });
    }

    fn mac_status(
        &self,
        ui: &mut Ui,
        look: &Look,
        corners: egui::CornerRadius,
        note: Option<(String, bool)>,
    ) {
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, corners, look.chrome);
        ui.painter().hline(
            rect.x_range(),
            rect.top() + 0.5,
            Stroke::new(1.0, look.line),
        );
        if let Some((message, error)) = note {
            text(
                ui.painter(),
                rect.center(),
                Align2::CENTER_CENTER,
                &message,
                look.sized(11.5),
                if error { rgb(0xe0443a) } else { look.muted },
                rect.width() - 30.0,
            );
        }
    }
}

fn mac_field(painter: &Painter, look: &Look, rect: Rect, focused: bool) {
    let (fill, line) = if look.dark {
        (rgb(0x1f1f21), rgb(0x4a4a4c))
    } else {
        (Color32::WHITE, rgb(0xd4d4d6))
    };
    painter.rect(rect, 6.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    if focused {
        painter.rect_stroke(
            rect,
            6.0,
            Stroke::new(2.0, look.accent.gamma_multiply(0.6)),
            StrokeKind::Outside,
        );
    }
}
