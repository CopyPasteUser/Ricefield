//! Windows 10 File Explorer: title row with quick access buttons, ribbon,
//! address row, navigation pane, details view and status line.

use super::*;

const TITLE: f32 = 30.0;
const TABS: f32 = 24.0;
const RIBBON: f32 = 92.0;

/// Lays out one ribbon page from left to right.
struct Ribbon<'a> {
    ui: &'a Ui,
    look: &'a Look,
    x: f32,
    top: f32,
    group: f32,
}

impl Ribbon<'_> {
    fn back(&self, rect: Rect, response: &Response, enabled: bool) {
        if enabled && response.hovered() {
            let (fill, line) = if self.look.dark {
                (rgb(0x4d4d4d), rgb(0x4d4d4d))
            } else {
                (rgb(0xe8eff7), rgb(0xa4cef9))
            };
            self.ui.painter().rect_filled(rect, 0.0, fill);
            self.ui
                .painter()
                .rect_stroke(rect, 0.0, Stroke::new(1.0, line), StrokeKind::Inside);
        }
    }

    fn ink(&self, enabled: bool) -> Color32 {
        if enabled {
            self.look.text
        } else {
            self.look.muted.gamma_multiply(0.7)
        }
    }

    /// Large button: picture above a label of one or two lines.
    fn big(&mut self, icon: &str, label: &str, enabled: bool) -> Response {
        let font = self.look.sized(11.5);
        // As narrow as the best break into two lines allows.
        let wide = |part: &str| text_width(self.ui.painter(), part, font.clone());
        let best = label
            .match_indices(' ')
            .map(|(at, _)| wide(&label[..at]).max(wide(&label[at + 1..])))
            .fold(wide(label), f32::min);
        let width = best.max(34.0) + 12.0;
        let rect = Rect::from_min_size(pos2(self.x, self.top + 3.0), vec2(width, 66.0));
        self.x += width + 2.0;
        let response = hot(self.ui, rect, ("ribbon", label), label, enabled);
        self.back(rect, &response, enabled);
        let tint = Color32::from_white_alpha(if enabled { 255 } else { 90 });
        shell_art::paint(
            self.ui.painter(),
            icon,
            Rect::from_center_size(pos2(rect.center().x, rect.top() + 18.0), vec2(30.0, 30.0)),
            tint,
        );
        caption(
            self.ui.painter(),
            pos2(rect.center().x, rect.top() + 35.0),
            label,
            font,
            self.ink(enabled),
            width - 2.0,
            2,
        );
        response
    }

    /// Up to three small buttons below each other.
    fn column(&mut self, rows: &[(&str, &str, bool, bool)]) -> Option<usize> {
        let font = self.look.sized(11.5);
        let width = rows
            .iter()
            .map(|row| text_width(self.ui.painter(), row.1, font.clone()))
            .fold(0.0, f32::max)
            + 34.0;
        let mut chosen = None;
        for (index, (icon, label, enabled, on)) in rows.iter().enumerate() {
            let rect = Rect::from_min_size(
                pos2(self.x, self.top + 4.0 + index as f32 * 22.0),
                vec2(width, 21.0),
            );
            let response = hot(self.ui, rect, ("ribbon", label), label, *enabled);
            if *on {
                let fill = if self.look.dark {
                    rgb(0x5a5a5a)
                } else {
                    rgb(0xc9e0f7)
                };
                self.ui.painter().rect_filled(rect, 0.0, fill);
            }
            self.back(rect, &response, *enabled);
            shell_art::paint(
                self.ui.painter(),
                icon,
                Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(16.0, 16.0)),
                Color32::from_white_alpha(if *enabled { 255 } else { 90 }),
            );
            text(
                self.ui.painter(),
                pos2(rect.left() + 26.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                font.clone(),
                self.ink(*enabled),
                width,
            );
            if pressed(self.ui, &response) {
                chosen = Some(index);
            }
        }
        self.x += width + 2.0;
        chosen
    }

    /// Name below the buttons and the line to the next group.
    fn end(&mut self, title: &str) {
        let caption = text_width(self.ui.painter(), title, self.look.sized(11.0));
        let right = (self.x + 3.0).max(self.group + caption + 8.0);
        let painter = self.ui.painter();
        text(
            painter,
            pos2((self.group + right) * 0.5, self.top + RIBBON - 12.0),
            Align2::CENTER_CENTER,
            title,
            self.look.sized(11.0),
            self.look.muted,
            right - self.group,
        );
        painter.vline(
            right + 0.5,
            self.top + 4.0..=self.top + RIBBON - 5.0,
            Stroke::new(
                1.0,
                if self.look.dark {
                    rgb(0x4a4a4a)
                } else {
                    rgb(0xe2e3e4)
                },
            ),
        );
        self.x = right + 5.0;
        self.group = self.x;
    }
}

impl Explorer {
    pub(super) fn ten_shell(&mut self, ui: &mut Ui, look: &Look) {
        let full = ui.ctx().content_rect();
        let bar = |id: &'static str, height: f32, fill: Color32| {
            egui::Panel::top(id)
                .exact_size(height)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(fill))
        };
        let title = if look.dark {
            rgb(0x202020)
        } else {
            Color32::WHITE
        };
        bar("ten_title", TITLE, title).show(ui, |ui| self.ten_title(ui, look));
        bar("ten_tabs", TABS, title).show(ui, |ui| self.ten_tab_row(ui, look));
        if self.config.ribbon_expanded {
            bar("ten_ribbon", RIBBON, self.ten_ribbon_fill(look)).show(ui, |ui| {
                let rect = ui.max_rect();
                self.ten_ribbon(ui, look, rect);
            });
        }
        let below = look.content;
        bar("ten_address", 33.0, below).show(ui, |ui| self.ten_address(ui, look));
        self.native_tabs(ui, look);
        self.recovery_banner(ui);
        self.transfer_strip(ui);
        egui::Panel::bottom("ten_status")
            .exact_size(22.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(if look.dark {
                rgb(0x333333)
            } else {
                Color32::WHITE
            }))
            .show(ui, |ui| self.ten_status(ui, look));
        if self.config.show_sidebar {
            egui::Panel::left("ten_navigation")
                .resizable(true)
                .default_size(186.0)
                .size_range(120.0..=420.0)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(look.content))
                .show(ui, |ui| self.ten_navigation(ui, look));
        }
        self.preview_panel(ui);
        self.native_main(ui, look);
        if self.native.ribbon_overlay && !self.config.ribbon_expanded {
            self.ten_ribbon_overlay(ui, look);
        }
        // The exact frame colour of the RiceBowl session: its window switcher
        // recognises the edges of a window without a system frame by it.
        let line = if !focused(ui) {
            if look.dark {
                rgb(0x3a3a3a)
            } else {
                rgb(0xaaaaaa)
            }
        } else if look.dark {
            rgb(0x3a3a3a)
        } else {
            look.accent
        };
        if !ui.input(maximized) {
            ui.painter()
                .rect_stroke(full, 0.0, Stroke::new(1.0, line), StrokeKind::Inside);
        }
    }

    fn ten_title(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        self.title_area(ui, look, rect, "title");
        let active = focused(ui);
        let ink = if active { look.text } else { rgb(0x999999) };
        let middle = rect.center().y;
        let painter = ui.painter().clone();
        let icon = self.path_picture(look, &self.current().path);
        let at = |x: f32| Rect::from_center_size(pos2(rect.left() + x, middle), vec2(16.0, 16.0));
        shell_art::paint(&painter, &icon, at(17.0), Color32::WHITE);
        let divider = Stroke::new(1.0, look.muted.gamma_multiply(0.6));
        painter.vline(rect.left() + 32.5, middle - 7.0..=middle + 7.0, divider);
        for (x, picture, name, folder) in [
            (45.0, "cmd/properties", i18n::tr("Properties"), false),
            (67.0, "cmd/new-folder", i18n::tr("New folder"), true),
        ] {
            let area = Rect::from_center_size(at(x).center(), vec2(22.0, 22.0));
            let enabled = self.in_folder();
            let response = hot(ui, area, ("quick", x as i32), name, enabled).on_hover_text(name);
            if response.hovered() && enabled {
                painter.rect_filled(area, 0.0, look.hover);
            }
            let tint = Color32::from_white_alpha(if enabled { 255 } else { 90 });
            shell_art::paint(&painter, picture, at(x), tint);
            if pressed(ui, &response) {
                if folder {
                    self.create_folder(menus::new_folder_name(Skin::Ten));
                } else {
                    self.show_properties();
                }
            }
        }
        painter.vline(rect.left() + 82.5, middle - 7.0..=middle + 7.0, divider);
        text(
            &painter,
            pos2(rect.left() + 91.0, middle),
            Align2::LEFT_CENTER,
            &self.current_title(look),
            look.font(),
            ink,
            rect.width() - 240.0,
        );
        let large = ui.input(maximized);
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
                pos2(rect.right() - 46.0 * (index + 1) as f32, rect.top()),
                vec2(46.0, TITLE),
            );
            let response = hot(ui, area, ("window", index), name, true);
            let down = response.is_pointer_button_down_on();
            let mut line = ink;
            if response.hovered() {
                let fill = match command {
                    WindowCommand::Close if down => rgb(0xf1707a),
                    WindowCommand::Close => rgb(0xe81123),
                    _ if look.dark => Color32::from_white_alpha(if down { 51 } else { 26 }),
                    _ => Color32::from_black_alpha(if down { 51 } else { 26 }),
                };
                painter.rect_filled(area, 0.0, fill);
                if command == WindowCommand::Close {
                    line = Color32::WHITE;
                }
            }
            let stroke = Stroke::new(1.0, line);
            let center = area.center().round();
            match command {
                WindowCommand::Minimize => {
                    painter.hline(center.x - 5.0..=center.x + 5.0, center.y + 0.5, stroke);
                }
                WindowCommand::Maximize if large => {
                    let front = Rect::from_min_size(center + vec2(-5.0, -3.0), vec2(8.0, 8.0));
                    painter.rect_stroke(front, 0.0, stroke, StrokeKind::Inside);
                    painter.hline(center.x - 3.0..=center.x + 5.0, center.y - 4.5, stroke);
                    painter.vline(center.x + 4.5, center.y - 5.0..=center.y + 3.0, stroke);
                }
                WindowCommand::Maximize => {
                    let square = Rect::from_center_size(center, vec2(10.0, 10.0));
                    painter.rect_stroke(square, 0.0, stroke, StrokeKind::Inside);
                }
                WindowCommand::Close => {
                    for side in [-1.0, 1.0] {
                        painter.line_segment(
                            [
                                center + vec2(-5.0, -5.0 * side),
                                center + vec2(5.0, 5.0 * side),
                            ],
                            stroke,
                        );
                    }
                }
            }
            if pressed(ui, &response) {
                self.window_command(ui.ctx(), command);
            }
        }
    }

    fn ten_ribbon_fill(&self, look: &Look) -> Color32 {
        if look.dark {
            rgb(0x2b2b2b)
        } else {
            look.chrome
        }
    }

    fn ten_tab_row(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        self.title_area(ui, look, rect, "tab row");
        let painter = ui.painter().clone();
        let line = if look.dark { rgb(0x3d3d3d) } else { look.line };
        painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, line));
        let file = Rect::from_min_size(rect.min + vec2(1.0, 0.0), vec2(56.0, TABS - 1.0));
        let response = hot(ui, file, "file tab", i18n::tr("File"), true);
        painter.rect_filled(
            file,
            0.0,
            if response.hovered() {
                rgb(0x298ce1)
            } else {
                rgb(0x1979ca)
            },
        );
        text(
            &painter,
            file.center(),
            Align2::CENTER_CENTER,
            i18n::tr("File"),
            look.font(),
            Color32::WHITE,
            54.0,
        );
        drop_menu(look, &response, |ui| self.ten_file_menu(ui, look));
        let computer = is_computer(&self.current().path) && self.current().remote_uri.is_none();
        let pages: &[(RibbonPage, &'static str)] = if computer {
            &[(RibbonPage::Home, "Computer"), (RibbonPage::View, "View")]
        } else {
            &[
                (RibbonPage::Home, "Home"),
                (RibbonPage::Share, "Share"),
                (RibbonPage::View, "View"),
            ]
        };
        let shown = self.config.ribbon_expanded || self.native.ribbon_overlay;
        let mut x = file.right() + 2.0;
        for (page, label) in pages {
            let label = match *label {
                "Home" if i18n::german() => "Start",
                label => i18n::tr(label),
            };
            let width = text_width(&painter, label, look.font()) + 26.0;
            let tab = Rect::from_min_size(pos2(x, rect.top()), vec2(width, TABS));
            x += width;
            let response = hot(ui, tab, ("ribbon tab", label), label, true);
            let open = shown && self.win10_ribbon_page == *page;
            if open {
                painter.rect_filled(tab, 0.0, self.ten_ribbon_fill(look));
                let stroke = Stroke::new(1.0, line);
                painter.vline(tab.left() + 0.5, tab.y_range(), stroke);
                painter.vline(tab.right() - 0.5, tab.y_range(), stroke);
                painter.hline(tab.x_range(), tab.top() + 0.5, stroke);
            }
            let ink = if response.hovered() && !look.dark && !open {
                rgb(0x1979ca)
            } else {
                look.text
            };
            text(
                &painter,
                tab.center(),
                Align2::CENTER_CENTER,
                label,
                look.font(),
                ink,
                width,
            );
            if response.double_clicked() {
                self.config.ribbon_expanded = !self.config.ribbon_expanded;
                self.native.ribbon_overlay = false;
                self.dirty_config = true;
            } else if pressed(ui, &response) {
                let same = self.win10_ribbon_page == *page;
                self.win10_ribbon_page = *page;
                if !self.config.ribbon_expanded {
                    self.native.ribbon_overlay = !(same && self.native.ribbon_overlay);
                }
            }
        }
        let help =
            Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(20.0, 20.0));
        let response = hot(ui, help, "help", i18n::tr("Keyboard shortcuts"), true);
        painter.circle_filled(help.center(), 7.5, rgb(0x1979ca));
        text(
            &painter,
            help.center(),
            Align2::CENTER_CENTER,
            "?",
            look.bold_sized(11.0),
            Color32::WHITE,
            12.0,
        );
        if pressed(ui, &response) {
            self.dialog = Some(Dialog::Shortcuts {
                filter: String::new(),
            });
        }
        let expanded = self.config.ribbon_expanded;
        let arrow =
            Rect::from_center_size(pos2(rect.right() - 39.0, rect.center().y), vec2(22.0, 20.0));
        let (glyph, name) = if expanded {
            ("chevron-up", i18n::tr("Minimize the Ribbon"))
        } else {
            ("chevron-down", i18n::tr("Expand the Ribbon"))
        };
        if self
            .glyph_button(ui, look, arrow, glyph, 9.0, name, true, false)
            .clicked()
        {
            self.config.ribbon_expanded = !expanded;
            self.native.ribbon_overlay = false;
            self.dirty_config = true;
        }
    }

    fn ten_file_menu(&mut self, ui: &mut Ui, look: &Look) {
        ui.set_min_width(230.0);
        if menu_item(ui, look, None, i18n::tr("Open new window"), "Ctrl+N", true) {
            self.spawn_window();
        }
        if menu_item(ui, look, None, i18n::tr("Open new tab"), "Ctrl+T", true) {
            self.tab_command(TabCommand::New);
        }
        if menu_item(
            ui,
            look,
            None,
            i18n::tr("Open terminal here"),
            "F4",
            self.in_folder(),
        ) {
            self.open_terminal_for(self.current().path.clone());
        }
        menu_line(ui, look);
        self.more_menu(ui, look, None);
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Close"), "Alt+F4", true) {
            self.window_command(ui.ctx(), WindowCommand::Close);
        }
    }

    /// The minimised ribbon opens over the file area and closes on the next
    /// click outside, as in the original.
    fn ten_ribbon_overlay(&mut self, ui: &mut Ui, look: &Look) {
        let full = ui.ctx().content_rect();
        let rect = Rect::from_min_size(
            full.min + vec2(1.0, TITLE + TABS),
            vec2(full.width() - 2.0, RIBBON),
        );
        let before = (self.status.clone(), self.dialog.is_some());
        let area = egui::Area::new(ui.scope_id().with("ribbon overlay"))
            .order(egui::Order::Middle)
            .fixed_pos(rect.min)
            .constrain(false)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(rect.size());
                ui.interact(rect, ui.scope_id().with("ribbon ground"), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, self.ten_ribbon_fill(look));
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(1.0, look.line),
                );
                self.ten_ribbon(ui, look, rect)
            });
        let used = area.inner;
        let outside = ui.input(|input| {
            input.pointer.any_pressed()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|at| at.y > rect.bottom() || at.y < rect.top() - TABS)
        });
        let menu_open = Popup::is_any_open(ui.ctx());
        if used
            || (self.dialog.is_some() && !before.1)
            || (outside && !menu_open)
            || ui.input(|input| input.key_pressed(Key::Escape))
        {
            self.native.ribbon_overlay = false;
        }
    }

    /// Draws the open page. Returns whether a command ran.
    fn ten_ribbon(&mut self, ui: &mut Ui, look: &Look, rect: Rect) -> bool {
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, look.line),
        );
        let mut ribbon = Ribbon {
            ui,
            look,
            x: rect.left() + 5.0,
            top: rect.top(),
            group: rect.left() + 5.0,
        };
        if is_computer(&self.current().path)
            && self.current().remote_uri.is_none()
            && self.win10_ribbon_page != RibbonPage::View
        {
            return self.ten_computer_page(&mut ribbon);
        }
        match self.win10_ribbon_page {
            RibbonPage::Home => self.ten_home_page(&mut ribbon),
            RibbonPage::Share => self.ten_share_page(&mut ribbon),
            RibbonPage::View => self.ten_view_page(&mut ribbon),
        }
    }

    fn ten_home_page(&mut self, ribbon: &mut Ribbon<'_>) -> bool {
        let look = ribbon.look;
        let context = ribbon.ui.ctx().clone();
        let chosen = !self.current().selected.is_empty() && self.in_folder();
        let folder = self.in_folder();
        let mut used = false;
        if ribbon
            .big("cmd/pin", i18n::tr("Pin to Quick access"), folder)
            .clicked()
        {
            let path = self.current().path.clone();
            self.pin(&path);
            used = true;
        }
        if ribbon.big("cmd/copy", copy_label(), chosen).clicked() {
            self.copy_selection(false);
            used = true;
        }
        if ribbon.big("cmd/paste", i18n::tr("Paste"), folder).clicked() {
            self.paste();
            used = true;
        }
        match ribbon.column(&[
            ("cmd/cut", i18n::tr("Cut"), chosen, false),
            ("cmd/path", i18n::tr("Copy path"), chosen, false),
        ]) {
            Some(0) => {
                self.copy_selection(true);
                used = true;
            }
            Some(_) => {
                self.copy_selected_paths(&context);
                used = true;
            }
            None => {}
        }
        ribbon.end(i18n::tr("Clipboard"));
        for (icon, label, moving) in [
            ("cmd/move", i18n::tr("Move to"), true),
            ("cmd/copy-to", i18n::tr("Copy to"), false),
        ] {
            let response = ribbon.big(icon, label, chosen);
            drop_menu(look, &response, |ui| {
                for (name, path) in self.places.clone() {
                    if name == "Filesystem" || path == self.current().path {
                        continue;
                    }
                    let picture = look.picture(place_picture(name));
                    if menu_item(ui, look, Some(&picture), i18n::tr(name), "", true) {
                        let sources = self.selected_paths();
                        self.run_action(if moving {
                            Action::Move {
                                sources,
                                destination: path,
                                conflict: ConflictPolicy::KeepBoth,
                            }
                        } else {
                            Action::Copy {
                                sources,
                                destination: path,
                                conflict: ConflictPolicy::KeepBoth,
                            }
                        });
                        used = true;
                    }
                }
            });
        }
        if ribbon
            .big("cmd/delete", i18n::tr("Delete"), chosen)
            .clicked()
        {
            self.ask_trash();
            used = true;
        }
        if ribbon
            .big("cmd/rename", i18n::tr("Rename"), chosen)
            .clicked()
        {
            self.rename_selected();
            used = true;
        }
        ribbon.end(i18n::tr("Organize"));
        if ribbon
            .big("cmd/new-folder", i18n::tr("New folder"), folder)
            .clicked()
        {
            self.create_folder(menus::new_folder_name(Skin::Ten));
            used = true;
        }
        let item = ribbon.big("cmd/new-item", i18n::tr("New item"), folder);
        drop_menu(look, &item, |ui| self.new_menu(ui, look));
        ribbon.end(i18n::tr("New"));
        if ribbon
            .big("cmd/properties", i18n::tr("Properties"), folder)
            .clicked()
        {
            self.show_properties();
            used = true;
        }
        match ribbon.column(&[
            ("cmd/open", i18n::tr("Open"), chosen, false),
            ("cmd/edit", i18n::tr("Open with…"), chosen, false),
        ]) {
            Some(0) => {
                self.open_selected();
                used = true;
            }
            Some(_) => {
                self.choose_open_with();
                used = true;
            }
            None => {}
        }
        ribbon.end(i18n::tr("Open"));
        match ribbon.column(&[
            ("cmd/select-all", i18n::tr("Select all"), folder, false),
            ("cmd/select-none", i18n::tr("Select none"), chosen, false),
            ("cmd/invert", i18n::tr("Invert selection"), folder, false),
        ]) {
            Some(0) => self.select_everything(),
            Some(1) => self.current_mut().selected.clear(),
            Some(_) => self.invert_selection(),
            None => {}
        }
        ribbon.end(i18n::tr("Select"));
        used
    }

    fn ten_share_page(&mut self, ribbon: &mut Ribbon<'_>) -> bool {
        let chosen = !self.current().selected.is_empty() && self.in_folder();
        let mut used = false;
        if ribbon.big("cmd/zip", i18n::tr("Zip"), chosen).clicked() {
            self.open_archive_create();
            used = true;
        }
        if ribbon
            .big("cmd/share", i18n::tr("Drag to another app…"), chosen)
            .clicked()
        {
            self.start_external_drag();
            used = true;
        }
        ribbon.end(i18n::tr("Send"));
        used
    }

    fn ten_view_page(&mut self, ribbon: &mut Ribbon<'_>) -> bool {
        let look = ribbon.look;
        let sidebar = self.config.show_sidebar;
        match ribbon.column(&[
            ("cmd/pane-nav", i18n::tr("Navigation pane"), true, sidebar),
            (
                "cmd/pane-preview",
                i18n::tr("Preview pane"),
                !self.current().selected.is_empty(),
                self.preview_path.is_some(),
            ),
        ]) {
            Some(0) => {
                self.config.show_sidebar = !sidebar;
                self.dirty_config = true;
            }
            Some(_) => self.toggle_preview(),
            None => {}
        }
        ribbon.end(i18n::tr("Panes"));
        let view = self.config.view.clone();
        if let Some(index) = ribbon.column(&[
            (
                "cmd/view-grid",
                i18n::tr("Large icons"),
                true,
                view == "grid",
            ),
            ("cmd/view-list", i18n::tr("List"), true, view == "compact"),
        ]) {
            self.set_view(["grid", "compact"][index]);
        }
        if let Some(index) = ribbon.column(&[
            (
                "cmd/view-details",
                i18n::tr("Details"),
                true,
                view == "list",
            ),
            ("cmd/view-tiles", i18n::tr("Tiles"), true, view == "tiles"),
        ]) {
            self.set_view(["list", "tiles"][index]);
        }
        ribbon.end(i18n::tr("Layout"));
        let sort = ribbon.big("cmd/sort", i18n::tr("Sort by"), true);
        drop_menu(look, &sort, |ui| self.sort_menu(ui, look));
        ribbon.end(i18n::tr("Current view"));
        let hidden = self.config.show_hidden;
        if ribbon
            .column(&[("cmd/hidden", i18n::tr("Hidden items"), true, hidden)])
            .is_some()
        {
            self.toggle_hidden();
        }
        ribbon.end(i18n::tr("Show/hide"));
        let options = ribbon.big("cmd/options", i18n::tr("Options"), true);
        drop_menu(look, &options, |ui| self.more_items(ui, look, None));
        ribbon.x += 3.0;
        false
    }

    fn ten_computer_page(&mut self, ribbon: &mut Ribbon<'_>) -> bool {
        let chosen = self
            .native
            .page_selected
            .clone()
            .filter(|path| path.is_absolute());
        let mut used = false;
        if ribbon
            .big("cmd/properties", i18n::tr("Properties"), chosen.is_some())
            .clicked()
            && let Some(path) = chosen.clone()
        {
            self.open_properties(path);
            used = true;
        }
        if ribbon
            .big("cmd/open", i18n::tr("Open"), chosen.is_some())
            .clicked()
            && let Some(path) = chosen
        {
            self.navigate(path);
            used = true;
        }
        ribbon.end(i18n::tr("Location"));
        if ribbon
            .big("cmd/connect", i18n::tr("Map network drive…"), true)
            .clicked()
        {
            self.open_network_login(String::new());
            used = true;
        }
        if ribbon
            .big(
                "cmd/folders",
                i18n::tr("Search for network computers"),
                true,
            )
            .clicked()
        {
            self.open_discovery();
            used = true;
        }
        ribbon.end(i18n::tr("Network"));
        used
    }

    fn ten_address(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        let middle = rect.center().y + 1.0;
        let button = |x: f32, width: f32| {
            Rect::from_center_size(pos2(rect.left() + x, middle), vec2(width, 24.0))
        };
        let (back, forward) = (
            !self.current().back.is_empty(),
            !self.current().forward.is_empty(),
        );
        if self
            .glyph_button(
                ui,
                look,
                button(18.0, 26.0),
                "arrow-left",
                14.0,
                i18n::tr("Back"),
                back,
                false,
            )
            .clicked()
        {
            self.history(true);
        }
        if self
            .glyph_button(
                ui,
                look,
                button(45.0, 26.0),
                "arrow-right",
                14.0,
                i18n::tr("Forward"),
                forward,
                false,
            )
            .clicked()
        {
            self.history(false);
        }
        let recent = self.glyph_button(
            ui,
            look,
            button(67.0, 17.0),
            "chevron-down",
            8.0,
            i18n::tr("Recent locations"),
            back || forward,
            false,
        );
        drop_menu(look, &recent, |ui| self.history_menu(ui, look));
        let up = !is_computer(&self.current().path) || self.current().remote_uri.is_some();
        if self
            .glyph_button(
                ui,
                look,
                button(88.0, 24.0),
                "arrow-up",
                14.0,
                i18n::tr("Up"),
                up,
                false,
            )
            .clicked()
        {
            self.parent();
        }
        let search_width = (rect.width() * 0.24).clamp(120.0, 240.0);
        let line = if look.dark {
            rgb(0x535353)
        } else {
            rgb(0xd9d9d9)
        };
        let fill = look.content;
        let field = |left: f32, right: f32| {
            Rect::from_min_max(pos2(left, middle - 12.5), pos2(right, middle + 12.5))
        };
        let search = field(rect.right() - search_width - 10.0, rect.right() - 10.0);
        let address = field(rect.left() + 106.0, search.left() - 8.0);
        for area in [address, search] {
            ui.painter().rect_filled(area, 0.0, fill);
            ui.painter()
                .rect_stroke(area, 0.0, Stroke::new(1.0, line), StrokeKind::Inside);
        }
        let refresh = Rect::from_min_max(pos2(address.right() - 26.0, address.top()), address.max);
        ui.painter()
            .vline(refresh.left(), refresh.y_range(), Stroke::new(1.0, line));
        if self
            .glyph_button(
                ui,
                look,
                refresh.shrink(1.0),
                "refresh",
                13.0,
                i18n::tr("Refresh"),
                true,
                false,
            )
            .clicked()
        {
            self.refresh_drives();
            if self.current().remote_uri.is_some() || self.in_folder() {
                self.scan(self.active);
            }
        }
        let inside = Rect::from_min_max(
            address.min + vec2(1.0, 1.0),
            pos2(refresh.left() - 1.0, address.bottom() - 1.0),
        );
        self.ten_crumbs(ui, look, inside);
        self.ten_search(ui, look, search);
    }

    fn ten_crumbs(&mut self, ui: &mut Ui, look: &Look, rect: Rect) {
        let icon =
            Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(16.0, 16.0));
        let picture = if self.current().remote_uri.is_some() {
            look.picture("network")
        } else {
            self.path_picture(look, &self.current().path)
        };
        shell_art::paint(ui.painter(), &picture, icon, Color32::WHITE);
        let inside = Rect::from_min_max(pos2(rect.left() + 24.0, rect.top()), rect.max);
        if self.breadcrumb_edit_address || self.focus_address {
            self.breadcrumb_edit_address = true;
            self.address_edit(ui, look, inside);
            return;
        }
        let empty = ui.interact(inside, ui.scope_id().with("address ground"), Sense::click());
        if empty.clicked() {
            self.breadcrumb_edit_address = true;
            self.focus_address = true;
        }
        let crumbs = self.crumbs(look);
        let arrow = 16.0;
        let widths: Vec<f32> = crumbs
            .iter()
            .map(|(label, _)| text_width(ui.painter(), label, look.font()).min(220.0) + 10.0)
            .collect();
        // Drop steps from the left until the rest fits.
        let mut first = 0;
        while first + 1 < crumbs.len()
            && widths[first..]
                .iter()
                .map(|width| width + arrow)
                .sum::<f32>()
                > inside.width() - 24.0
        {
            first += 1;
        }
        let mut x = inside.left();
        let lead = Rect::from_min_size(pos2(x, inside.top()), vec2(arrow, inside.height()));
        let response = self.glyph_button(
            ui,
            look,
            lead,
            "chevron-right",
            8.0,
            i18n::tr("Locations"),
            true,
            false,
        );
        drop_menu(look, &response, |ui| {
            for (label, target) in &crumbs[..first.max(1)] {
                if menu_item(ui, look, None, label, "", true) {
                    self.go(target);
                }
            }
        });
        x += arrow;
        for (index, (label, target)) in crumbs.iter().enumerate().skip(first) {
            let area = Rect::from_min_size(
                pos2(x, inside.top()),
                vec2(widths[index].min(inside.right() - x), inside.height()),
            );
            if area.width() < 12.0 {
                break;
            }
            let response = hot(ui, area, ("crumb", index), label, true);
            if response.hovered() {
                ui.painter().rect_filled(area, 0.0, look.hover);
            }
            text(
                ui.painter(),
                pos2(area.left() + 5.0, area.center().y),
                Align2::LEFT_CENTER,
                label,
                look.font(),
                look.text,
                area.width() - 6.0,
            );
            if pressed(ui, &response) {
                self.go(target);
            }
            if self.drop_targets_active
                && let Target::Local(path) = target
                && !is_computer(path)
            {
                self.drop_areas.push(DropArea {
                    tab_id: self.current().id,
                    destination: path.clone(),
                    rect: area,
                    folder: true,
                });
            }
            x = area.right();
            if matches!(target, Target::Local(_)) && x + arrow < inside.right() {
                let area = Rect::from_min_size(pos2(x, inside.top()), vec2(arrow, inside.height()));
                let response = hot(ui, area, ("crumb arrow", index), label, true);
                let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
                if response.hovered() || open {
                    ui.painter().rect_filled(area, 0.0, look.hover);
                }
                if response.clicked() {
                    self.native.crumb_list = None;
                }
                shell_art::paint(
                    ui.painter(),
                    if open {
                        "glyph/chevron-down"
                    } else {
                        "glyph/chevron-right"
                    },
                    Rect::from_center_size(area.center(), vec2(8.0, 8.0)),
                    look.text,
                );
                drop_menu(look, &response, |ui| self.crumb_menu(ui, look, target));
                x = area.right();
            }
        }
    }

    fn ten_search(&mut self, ui: &mut Ui, look: &Look, rect: Rect) {
        let searching = !self.current().query.is_empty();
        let end = Rect::from_min_max(pos2(rect.right() - 26.0, rect.top()), rect.max).shrink(1.0);
        let hint = i18n::template("Search {name}", &[("name", self.current_title(look))]);
        let field = Rect::from_min_max(
            rect.min + vec2(3.0, 1.0),
            pos2(end.left(), rect.bottom() - 1.0),
        );
        let search = self.search_edit(ui, look, field, hint);
        if search.has_focus() {
            ui.painter().rect_stroke(
                rect,
                0.0,
                Stroke::new(1.0, rgb(0x0078d7)),
                StrokeKind::Inside,
            );
        }
        let (glyph, name) = if searching {
            ("close", i18n::tr("Clear"))
        } else {
            ("search", i18n::tr("Search"))
        };
        let side = if searching { 9.0 } else { 14.0 };
        if self
            .glyph_button(ui, look, end, glyph, side, name, true, false)
            .clicked()
        {
            if searching {
                self.clear_query();
            }
            search.request_focus();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ten_row(
        &mut self,
        ui: &mut Ui,
        look: &Look,
        depth: f32,
        picture: &str,
        label: &str,
        node: Option<&'static str>,
        selected: bool,
        opacity: f32,
    ) -> Response {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let response = hot(ui, rect, ("navigation", depth as i32, label), label, true);
        let painter = ui.painter().clone();
        let painter = &painter;
        if selected {
            painter.rect_filled(
                rect,
                0.0,
                if look.dark {
                    look.select
                } else {
                    rgb(0xcce8ff)
                },
            );
        } else if response.hovered() {
            painter.rect_filled(rect, 0.0, look.hover);
        }
        let left = rect.left() + 20.0 + depth * 12.0;
        let middle = rect.center().y;
        if let Some(node) = node {
            let closed = self.native.closed_nodes.contains(node);
            let arrow = Rect::from_center_size(pos2(left - 8.0, middle), vec2(16.0, 22.0));
            let toggle = hot(
                ui,
                arrow,
                ("toggle", node),
                i18n::tr("Expand or collapse"),
                true,
            );
            shell_art::paint(
                painter,
                if closed {
                    "glyph/chevron-right"
                } else {
                    "glyph/chevron-down"
                },
                Rect::from_center_size(arrow.center(), vec2(8.0, 8.0)),
                if toggle.hovered() {
                    rgb(0x1979ca)
                } else {
                    look.muted
                },
            );
            if toggle.clicked() {
                if closed {
                    self.native.closed_nodes.remove(node);
                } else {
                    self.native.closed_nodes.insert(node);
                }
            }
        }
        let tint = Color32::from_white_alpha((255.0 * opacity) as u8);
        let icon = Rect::from_center_size(pos2(left + 10.0, middle), vec2(16.0, 16.0));
        if picture == "glyph/star" {
            shell_art::paint(painter, picture, icon, rgb(0x2f8ad8));
        } else {
            shell_art::paint(painter, picture, icon, tint);
        }
        text(
            painter,
            pos2(left + 24.0, middle),
            Align2::LEFT_CENTER,
            label,
            look.font(),
            look.text.gamma_multiply(opacity),
            rect.right() - left - 28.0,
        );
        response
    }

    fn ten_navigation(&mut self, ui: &mut Ui, look: &Look) {
        let edge = ui.max_rect();
        ui.painter().vline(
            edge.right() - 0.5,
            edge.y_range(),
            Stroke::new(
                1.0,
                if look.dark {
                    rgb(0x2b2b2b)
                } else {
                    rgb(0xe9e9e9)
                },
            ),
        );
        let here = match &self.current().remote_uri {
            Some(_) => None,
            None => Some(self.current().path.clone()),
        };
        egui::ScrollArea::vertical()
            .id_salt("ten_navigation")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.add_space(5.0);
                let quick = "quick";
                let response = self.ten_row(
                    ui,
                    look,
                    0.0,
                    "glyph/star",
                    i18n::tr("Quick access"),
                    Some(quick),
                    false,
                    1.0,
                );
                if pressed(ui, &response) {
                    self.navigate(config::home());
                }
                let mut taken = false;
                if !self.native.closed_nodes.contains(quick) {
                    let mut pinned: Vec<(String, PathBuf)> =
                        ["Desktop", "Downloads", "Documents", "Pictures"]
                            .into_iter()
                            .filter_map(|label| {
                                Some((i18n::tr(label).to_owned(), self.place(label)?))
                            })
                            .collect();
                    for path in &self.config.bookmarks {
                        if pinned.iter().all(|(_, known)| known != path) {
                            pinned.push((self.folder_title(look, path), path.clone()));
                        }
                    }
                    // Own id scope: the same folders appear again under This PC,
                    // and equal ids made these rows unclickable and lit together.
                    ui.push_id("quick-access", |ui| {
                        for (label, path) in pinned {
                            let selected = here.as_ref() == Some(&path);
                            taken |= selected;
                            let picture = self.path_picture(look, &path);
                            let opacity = self.place_opacity(&path);
                            let response = self
                                .ten_row(ui, look, 1.0, &picture, &label, None, selected, opacity);
                            if response.rect.width() > 130.0 {
                                shell_art::paint(
                                    ui.painter(),
                                    "glyph/pin",
                                    Rect::from_center_size(
                                        pos2(
                                            response.rect.right() - 14.0,
                                            response.rect.center().y,
                                        ),
                                        vec2(10.0, 10.0),
                                    ),
                                    look.muted,
                                );
                            }
                            self.native_place(ui, look, &response, &path);
                        }
                    });
                }
                ui.add_space(8.0);
                let pc = "pc";
                let computer = look.picture("computer");
                let at_pc = here.as_deref().is_some_and(is_computer);
                let response = self.ten_row(
                    ui,
                    look,
                    0.0,
                    &computer,
                    i18n::tr("This PC"),
                    Some(pc),
                    at_pc,
                    1.0,
                );
                self.native_place(ui, look, &response, Path::new(COMPUTER));
                let drives = self.drives();
                if !self.native.closed_nodes.contains(pc) {
                    let mut folders: Vec<(String, PathBuf)> = self
                        .places
                        .iter()
                        .filter(|(label, _)| *label != "Filesystem")
                        .map(|(label, path)| (i18n::tr(label).to_owned(), path.clone()))
                        .collect();
                    folders.sort_by_key(|(label, _)| label.to_lowercase());
                    for (label, path) in folders {
                        let selected = !taken && here.as_ref() == Some(&path);
                        taken |= selected;
                        let picture = self.path_picture(look, &path);
                        let response =
                            self.ten_row(ui, look, 1.0, &picture, &label, None, selected, 1.0);
                        self.native_place(ui, look, &response, &path);
                    }
                    for drive in drives.iter().filter(|drive| !drive.network) {
                        let selected = !taken && here.as_ref() == Some(&drive.path);
                        self.ten_drive_row(ui, look, drive, selected);
                    }
                }
                ui.add_space(8.0);
                let node = "network";
                let picture = look.picture("network");
                let response = self.ten_row(
                    ui,
                    look,
                    0.0,
                    &picture,
                    i18n::tr("Network"),
                    Some(node),
                    false,
                    1.0,
                );
                if pressed(ui, &response) {
                    self.open_discovery();
                }
                context_menu(look, &response, |ui| self.network_menu(ui, look));
                if !self.native.closed_nodes.contains(node) {
                    for drive in drives.iter().filter(|drive| drive.network) {
                        let selected = here.as_ref() == Some(&drive.path);
                        self.ten_drive_row(ui, look, drive, selected);
                    }
                }
                ui.add_space(8.0);
            });
    }

    fn ten_drive_row(&mut self, ui: &mut Ui, look: &Look, drive: &computer::Drive, selected: bool) {
        let picture = look.picture(drive.picture());
        let opacity = if drive.reachable { 1.0 } else { 0.45 };
        let response = self.ten_row(
            ui,
            look,
            1.0,
            &picture,
            &drive.title,
            None,
            selected,
            opacity,
        );
        if pressed(ui, &response) {
            self.open_drive(drive);
        }
        context_menu(look, &response, |ui| self.any_drive_menu(ui, look, drive));
    }

    fn ten_status(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        let middle = rect.center().y;
        let painter = ui.painter().clone();
        let ink = if look.dark { look.text } else { rgb(0x191970) };
        let (all, chosen) = self.counts(look);
        let first = text(
            &painter,
            pos2(rect.left() + 10.0, middle),
            Align2::LEFT_CENTER,
            &all,
            look.font(),
            ink,
            160.0,
        );
        let mut x = first.right() + 14.0;
        if let Some(chosen) = chosen {
            painter.vline(
                x - 7.0,
                middle - 7.0..=middle + 7.0,
                Stroke::new(1.0, look.line),
            );
            x = text(
                &painter,
                pos2(x, middle),
                Align2::LEFT_CENTER,
                &chosen,
                look.font(),
                ink,
                260.0,
            )
            .right()
                + 14.0;
        }
        let right = rect.right() - 52.0;
        if let Some((message, error)) = self.activity() {
            painter.vline(
                x - 7.0,
                middle - 7.0..=middle + 7.0,
                Stroke::new(1.0, look.line),
            );
            text(
                &painter,
                pos2(x, middle),
                Align2::LEFT_CENTER,
                &message,
                look.font(),
                if error { rgb(0xc42b1c) } else { look.muted },
                right - x - 8.0,
            );
        }
        for (index, (glyph, view, name)) in [
            ("grid", "grid", i18n::tr("Large icons")),
            ("list", "list", i18n::tr("Details")),
        ]
        .into_iter()
        .enumerate()
        {
            let area = Rect::from_min_size(
                pos2(rect.right() - 25.0 * (index + 1) as f32, rect.top()),
                vec2(24.0, 21.0),
            );
            let on = self.config.view == view;
            if on {
                painter.rect_filled(
                    area,
                    0.0,
                    if look.dark {
                        rgb(0x5a5a5a)
                    } else {
                        look.select
                    },
                );
            }
            if self
                .glyph_button(ui, look, area, glyph, 13.0, name, true, false)
                .clicked()
            {
                self.set_view(view);
            }
        }
    }
}
