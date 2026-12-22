//! The file dialog in the Phantom look: the same red title and navigation
//! bands, black sidebar and white file column as RiceField's own Phantom
//! window. It only paints and forwards; opening, saving and every check stay
//! in the shared dialog.

use super::*;
use crate::{
    app::native::{
        Look, PH_BLACK, PH_MUTED_ON_WHITE, PH_RED, PH_RED_HOVER, Skin, bold_family, date,
        drop_menu, file_picture, hot, maximized, menu_check, phantom::*, pressed, resize_edges,
        short_size, text, text_width,
    },
    i18n::tr,
    shell_art,
};
use egui::{
    Align2, Color32, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, ViewportCommand, pos2,
    vec2,
};

const TITLE: f32 = 54.0;
const NAV: f32 = 60.0;
const ACTIONS: f32 = 44.0;
const ROW: f32 = 30.0;
const SIZE: f32 = 82.0;
const MODIFIED: f32 = 142.0;

/// Messages of the shared dialog that have a translation.
const MESSAGES: [&str; 9] = [
    "Enter a valid filename",
    "Cannot overwrite a directory",
    "File exists. Click Replace to confirm (no file is changed yet).",
    "Choose a valid destination folder",
    "Destination contains a requested filename. Choose another folder.",
    "Choose at least one file",
    "Select one item",
    "Folder is not accessible",
    "Enter a valid folder name without slashes",
];

fn message(value: &str) -> &str {
    match MESSAGES.into_iter().find(|known| *known == value) {
        Some(known) => tr(known),
        None => value,
    }
}

/// Path steps from the home folder, or from the root outside of it.
fn crumbs(folder: &Path, home: &Path) -> Vec<(String, PathBuf)> {
    let (mut at, mut steps, rest) = match folder.strip_prefix(home) {
        Ok(rest) if home != Path::new("/") => (
            home.to_path_buf(),
            vec![(tr("Home").to_owned(), home.to_path_buf())],
            rest,
        ),
        _ => (
            PathBuf::from("/"),
            vec![(tr("Filesystem").to_owned(), PathBuf::from("/"))],
            folder.strip_prefix("/").unwrap_or(folder),
        ),
    };
    for part in rest.components() {
        at.push(part);
        steps.push((part.as_os_str().to_string_lossy().into_owned(), at.clone()));
    }
    steps
}

/// Scroll offset that shows `row` when it is outside of the visible part.
fn offset_for(row: usize, offset: f32, height: f32) -> Option<f32> {
    let (top, bottom) = (row as f32 * ROW, (row + 1) as f32 * ROW);
    if top < offset {
        Some(top)
    } else if bottom > offset + height {
        Some(bottom - height)
    } else {
        None
    }
}

fn place_glyph(label: &str) -> &'static str {
    match label {
        "Home" => "glyph/home",
        "Desktop" => "glyph/desktop",
        "Documents" => "glyph/documents",
        "Downloads" => "glyph/downloads",
        "Pictures" => "glyph/pictures",
        "Music" => "glyph/music",
        "Videos" => "glyph/video",
        "Filesystem" => "glyph/drive",
        _ => "glyph/folder",
    }
}

fn last_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// White slanted field with a black rim, as the address and search bars.
fn field(ui: &Ui, rect: Rect) {
    slanted(
        ui.painter(),
        rect,
        SKEW,
        Color32::WHITE,
        Stroke::new(3.0, PH_BLACK),
    );
}

/// Red line inside a `field` that has the keyboard.
fn field_ring(ui: &Ui, rect: Rect) {
    slanted(
        ui.painter(),
        rect.shrink(4.0),
        SKEW,
        Color32::TRANSPARENT,
        Stroke::new(2.0, PH_RED),
    );
}

/// Text input without a frame of its own; `hint` is shown while it is empty.
fn input(ui: &mut Ui, rect: Rect, value: &mut String, hint: &str) -> Response {
    ui.scope(|ui| {
        // The hint sits on white: egui takes its colour from the weak text.
        ui.visuals_mut().weak_text_color = Some(PH_MUTED_ON_WHITE);
        ui.put(
            rect,
            egui::TextEdit::singleline(value)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::symmetric(4, 0))
                .font(FontId::proportional(13.0))
                .text_color(PH_BLACK)
                .align(Align2::LEFT_CENTER)
                .hint_text(egui::RichText::new(hint).color(PH_MUTED_ON_WHITE)),
        )
    })
    .inner
}

fn inside(rect: Rect) -> Rect {
    Rect::from_min_max(
        pos2(rect.left() + SKEW + 6.0, rect.top() + 2.0),
        pos2(rect.right() - SKEW - 6.0, rect.bottom() - 2.0),
    )
}

/// Width of an `action_button` with this label.
fn button_width(ui: &Ui, label: &str) -> f32 {
    text_width(ui.painter(), &caps(label), FontId::new(12.5, bold_family())) + 34.0
}

fn band(id: &'static str, height: f32, fill: Color32) -> egui::Panel {
    egui::Panel::top(id)
        .exact_size(height)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(fill))
}

impl Picker {
    pub(super) fn phantom_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let full = ctx.content_rect();
        let look = Look::new(Skin::Phantom, &self.theme);
        let mut active = None;
        band("pp_title", TITLE, PH_RED).show(ui, |ui| self.phantom_title(ui));
        band("pp_nav", NAV, PH_RED).show(ui, |ui| self.phantom_navigation(ui));
        egui::Panel::left("pp_places")
            .resizable(true)
            .default_size(200.0)
            .size_range(150.0..=300.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(PH_BLACK))
            .show(ui, |ui| self.phantom_places(ui, &mut active));
        egui::Panel::bottom("pp_footer")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(PH_BLACK)
                    .inner_margin(egui::Margin::symmetric(14, 10)),
            )
            .show(ui, |ui| self.phantom_footer(ui, &look));
        self.update_image_preview(&ctx);
        if full.width() > 860.0 && self.preview_texture.is_some() {
            egui::Panel::right("pp_preview")
                .resizable(false)
                .exact_size(226.0)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(PH_BLACK))
                .show(ui, |ui| self.phantom_preview(ui));
        }
        // The buttons are painted last, over the edge of the white column.
        let actions = band("pp_actions", ACTIONS, PH_RED)
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let (_, white) = rect.split_top_bottom_at_fraction(0.5);
                ui.painter().rect_filled(white, 0.0, Color32::WHITE);
                rect
            })
            .inner;
        if self.new_folder_open {
            band("pp_new", 48.0, Color32::WHITE).show(ui, |ui| self.phantom_new_folder(ui));
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::same(6)),
            )
            .show(ui, |ui| {
                let area = ui.max_rect().expand(6.0);
                self.phantom_list(ui);
                let panel = Rect::from_min_max(pos2(area.left(), actions.center().y), area.max);
                for (inset, color) in [(0.0, PH_RED), (3.0, PH_BLACK)] {
                    ui.ctx()
                        .layer_painter(ui.layer_id())
                        .with_clip_rect(panel)
                        .rect_stroke(
                            panel.shrink(inset),
                            0.0,
                            Stroke::new(3.0, color),
                            StrokeKind::Inside,
                        );
                }
            });
        self.phantom_actions(ui, actions);
        if let Some(row) = active {
            active_banner(ui, &row);
        }
        if !ui.input(maximized) {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Background,
                egui::Id::unique("pp_frame"),
            ));
            painter.rect_stroke(full, 0.0, Stroke::new(2.0, PH_BLACK), StrokeKind::Inside);
            painter.rect_stroke(
                full.shrink(2.0),
                0.0,
                Stroke::new(3.0, Color32::WHITE),
                StrokeKind::Inside,
            );
        }
        if resize_edges(ui) {
            self.release_primary = true;
        }
    }

    fn phantom_title(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let bar = ui.interact(rect, ui.scope_id().with("title"), Sense::click_and_drag());
        if bar.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            self.release_primary = true;
        }
        if bar.double_clicked() {
            let large = ui.input(maximized);
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Maximized(!large));
        }
        let painter = ui.painter().clone();
        let area =
            Rect::from_center_size(pos2(rect.right() - 34.0, rect.center().y), vec2(40.0, 44.0));
        let close = hot(ui, area, "close", tr("Close"), true).on_hover_text(tr("Close"));
        if close.has_focus() {
            painter.rect_stroke(area, 0.0, Stroke::new(2.0, PH_BLACK), StrokeKind::Inside);
        }
        cross(
            &painter,
            area.center(),
            if close.hovered() {
                PH_BLACK
            } else {
                Color32::WHITE
            },
        );
        if pressed(ui, &close) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        let title = match self.request.title.trim() {
            "" if self.request.mode == "save" => tr("Save"),
            "" => tr("Open"),
            title => title,
        };
        title_plate(
            &painter,
            rect,
            area.left() - rect.left() - 24.0,
            None,
            &format!("{} //", caps(title)),
            &last_name(&self.folder),
        );
    }

    fn phantom_navigation(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let middle = rect.center().y - 2.0;
        halftone(
            ui.painter(),
            Rect::from_min_max(
                pos2(rect.right() - rect.width() * 0.4, rect.top()),
                rect.max,
            ),
        );
        let mut x = rect.left() + 16.0;
        for (heading, name, keys, enabled) in [
            (Heading::Left, tr("Back"), "Alt+←", !self.back.is_empty()),
            (
                Heading::Right,
                tr("Forward"),
                "Alt+→",
                !self.forward.is_empty(),
            ),
            (
                Heading::Up,
                tr("Up"),
                "Alt+↑",
                self.folder.parent().is_some(),
            ),
        ] {
            let area = Rect::from_min_size(pos2(x, middle - 17.0), vec2(38.0, 34.0));
            x += 52.0;
            let response = arrow_button(ui, area, heading, name, enabled).on_hover_text(keys);
            if pressed(ui, &response) {
                match heading {
                    Heading::Left => self.go_back(),
                    Heading::Right => self.go_forward(),
                    Heading::Up => {
                        if let Some(parent) = self.folder.parent() {
                            self.navigate(parent.to_path_buf());
                        }
                    }
                }
            }
        }
        x += 6.0;
        let wide = (rect.width() * 0.26).clamp(150.0, 260.0);
        let search = Rect::from_min_max(
            pos2(rect.right() - 20.0 - wide, middle - 17.0),
            pos2(rect.right() - 20.0, middle + 17.0),
        );
        let address = Rect::from_min_max(
            pos2(x, middle - 18.0),
            pos2((search.left() - 18.0).max(x + 80.0), middle + 18.0),
        );
        self.phantom_address(ui, address);
        self.phantom_search(ui, search);
    }

    fn phantom_address(&mut self, ui: &mut Ui, rect: Rect) {
        field(ui, rect);
        rimmed_star(ui.painter(), pos2(rect.left() + 2.0, rect.top() - 1.0), 7.0);
        rimmed_star(
            ui.painter(),
            pos2(rect.right() - SKEW, rect.bottom() + 1.0),
            7.0,
        );
        let inner = inside(rect);
        if self.editing_address {
            field_ring(ui, rect);
            let edit = input(ui, inner, &mut self.address, "");
            if std::mem::take(&mut self.focus_address) {
                edit.request_focus();
            } else if edit.lost_focus() {
                self.editing_address = false;
                if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    self.navigate(PathBuf::from(&self.address));
                } else {
                    self.address = self.folder.to_string_lossy().into_owned();
                }
            }
            return;
        }
        let ground = hot(ui, inner, "address", tr("Address"), true).on_hover_text("Ctrl+L");
        if pressed(ui, &ground) {
            self.editing_address = true;
            self.focus_address = true;
        }
        let steps = crumbs(&self.folder, &config::home());
        let font = FontId::new(12.5, bold_family());
        let gap = 18.0;
        let widths: Vec<f32> = steps
            .iter()
            .map(|(label, _)| {
                text_width(ui.painter(), &caps(label), font.clone()).min(200.0) + 10.0
            })
            .collect();
        // Drop the outer folders first when the path does not fit.
        let mut first = 0;
        while first + 1 < steps.len()
            && widths[first..].iter().map(|width| width + gap).sum::<f32>() > inner.width() - 16.0
        {
            first += 1;
        }
        let mut x = inner.left() + 4.0;
        let mut target = None;
        for (index, (label, path)) in steps.iter().enumerate().skip(first) {
            if index > 0 {
                let c = pos2(x + gap * 0.5, inner.center().y);
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![
                        c + vec2(-3.0, -6.0),
                        c + vec2(4.0, 0.0),
                        c + vec2(-3.0, 6.0),
                    ],
                    PH_RED,
                    Stroke::NONE,
                ));
                x += gap;
            }
            let area = Rect::from_min_size(
                pos2(x, inner.top()),
                vec2(widths[index].min(inner.right() - x), inner.height()),
            );
            if area.width() < 14.0 {
                break;
            }
            let response = hot(ui, area, ("crumb", index), label, true);
            let lit = response.hovered() || response.has_focus();
            text(
                ui.painter(),
                pos2(area.left() + 4.0, area.center().y),
                Align2::LEFT_CENTER,
                &caps(label),
                font.clone(),
                if lit { PH_RED } else { PH_BLACK },
                area.width() - 6.0,
            );
            if pressed(ui, &response) {
                target = Some(path.clone());
            }
            x = area.right();
        }
        if let Some(path) = target {
            self.navigate(path);
        }
    }

    fn phantom_search(&mut self, ui: &mut Ui, rect: Rect) {
        field(ui, rect);
        let mark = Rect::from_center_size(
            pos2(rect.right() - SKEW - 12.0, rect.center().y),
            vec2(20.0, 20.0),
        );
        let mut inner = inside(rect);
        inner.max.x = mark.left() - 2.0;
        let search = input(ui, inner, &mut self.search_query, &caps(tr("Search files")));
        if search.has_focus() {
            field_ring(ui, rect);
        }
        if std::mem::take(&mut self.focus_search) {
            search.request_focus();
        }
        if search.changed() {
            self.refresh();
        }
        if self.search_query.is_empty() {
            shell_art::paint(ui.painter(), "glyph/search", mark.shrink(2.0), PH_BLACK);
            return;
        }
        let clear = hot(ui, mark, "clear search", tr("Clear"), true).on_hover_text(tr("Clear"));
        shell_art::paint(
            ui.painter(),
            "glyph/close",
            mark.shrink(4.0),
            if clear.hovered() { PH_RED } else { PH_BLACK },
        );
        if pressed(ui, &clear) {
            self.search_query.clear();
            self.refresh();
            search.request_focus();
        }
    }

    fn phantom_places(&mut self, ui: &mut Ui, active: &mut Option<ActiveRow>) {
        ui.style_mut().spacing.scroll = egui::style::ScrollStyle::floating();
        let edge = ui.max_rect();
        ui.painter().rect_filled(edge, 0.0, PH_BLACK);
        let mut target = None;
        egui::ScrollArea::vertical()
            .id_salt("pp_places")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                ui.add_space(8.0);
                let mut taken = false;
                let mut row = |ui: &mut Ui, glyph: &str, label: &str, path: &Path| {
                    let here = !taken && self.folder == path;
                    taken |= here;
                    let response = side_row(ui, active, glyph, label, here, 1.0);
                    if pressed(ui, &response) {
                        target = Some(path.to_path_buf());
                    }
                };
                side_heading(ui, tr("Places"));
                for (label, path) in &self.places {
                    row(ui, place_glyph(label), tr(label), path);
                }
                if !self.bookmarks.is_empty() {
                    ui.add_space(8.0);
                    side_heading(ui, tr("Bookmarks"));
                    for path in &self.bookmarks {
                        row(ui, "glyph/folder", &last_name(path), path);
                    }
                }
                let mut volumes = self.shown_volumes().peekable();
                if volumes.peek().is_some() {
                    ui.add_space(8.0);
                    side_heading(ui, tr("Devices"));
                    for volume in volumes {
                        row(ui, "glyph/drive", &last_name(&volume.path), &volume.path);
                    }
                }
                let free = ui.cursor().top();
                for (u, v, radius) in [(0.72, 0.15, 9.0), (0.24, 0.55, 13.0), (0.6, 0.9, 7.0)] {
                    let y = free + 20.0 + (edge.bottom() - free - 40.0).max(0.0) * v;
                    if y - radius > free + 6.0 && y + radius < edge.bottom() - 6.0 {
                        paint_star(
                            ui.painter(),
                            pos2(edge.left() + edge.width() * u, y),
                            radius,
                            Color32::WHITE,
                        );
                    }
                }
            });
        if let Some(path) = target {
            self.navigate(path);
        }
    }

    fn phantom_actions(&mut self, ui: &mut Ui, rect: Rect) {
        let mut x = rect.left() + 24.0;
        let hidden = if self.show_hidden { "Hide" } else { "Show" };
        let hidden = format!("{} // {}", tr("Hidden items"), tr(hidden));
        for (index, (id, label, keys)) in [
            ("new", tr("New Folder"), "Ctrl+N"),
            ("hidden", hidden.as_str(), "Ctrl+H"),
            ("reload", tr("Refresh"), "F5"),
        ]
        .into_iter()
        .enumerate()
        {
            let area = Rect::from_min_size(
                pos2(x, rect.center().y - 16.0),
                vec2(button_width(ui, label), 32.0),
            );
            x = area.right() + 14.0;
            let skew = [8.0, 12.0, 6.0][index];
            let response =
                action_button(ui, area, id, label, true, index % 2 == 0, skew).on_hover_text(keys);
            if pressed(ui, &response) {
                match id {
                    "new" => {
                        self.new_folder_open = !self.new_folder_open;
                        self.focus_new_folder = self.new_folder_open;
                    }
                    "hidden" => {
                        self.show_hidden = !self.show_hidden;
                        self.refresh();
                    }
                    _ => self.refresh(),
                }
            }
        }
    }

    fn phantom_new_folder(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect().shrink2(vec2(22.0, 8.0));
        let (create, cancel) = (tr("Create"), tr("Cancel"));
        let widths = [button_width(ui, create), button_width(ui, cancel)];
        let mut right = rect.right() - 4.0;
        let mut chosen = None;
        for (index, label) in [(1, cancel), (0, create)] {
            let area = Rect::from_min_max(
                pos2(right - widths[index], rect.top()),
                pos2(right, rect.bottom() - 3.0),
            );
            right = area.left() - 12.0;
            let response = action_button(ui, area, label, label, true, index == 0, SKEW);
            if pressed(ui, &response) {
                chosen = Some(index);
            }
        }
        let area = Rect::from_min_max(rect.min, pos2(right, rect.bottom()));
        field(ui, area);
        field_ring(ui, area);
        let edit = input(
            ui,
            inside(area),
            &mut self.new_folder_name,
            &caps(tr("New folder")),
        );
        if std::mem::take(&mut self.focus_new_folder) {
            edit.request_focus();
        }
        if edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            chosen = Some(0);
        }
        match chosen {
            Some(0) => {
                if let Err(error) = self.create_new_folder() {
                    self.message = error;
                }
            }
            Some(_) => {
                self.new_folder_open = false;
                self.new_folder_name.clear();
            }
            None => {}
        }
    }

    fn phantom_preview(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let Some(texture) = &self.preview_texture else {
            return;
        };
        ui.add_space(10.0);
        side_heading(ui, tr("Preview"));
        let size = texture.size_vec2();
        let scale = (182.0 / size.x.max(1.0))
            .min(220.0 / size.y.max(1.0))
            .min(1.0);
        let middle = rect.center().x;
        let top = ui.cursor().top() + 16.0;
        let image = Rect::from_min_size(pos2(middle - size.x * scale * 0.5, top), size * scale);
        framed_thumbnail(ui.painter(), texture.id(), image, false);
        rimmed_star(ui.painter(), image.right_bottom() + vec2(2.0, 2.0), 10.0);
        let mut lines = vec![
            self.preview_path
                .as_deref()
                .map(last_name)
                .unwrap_or_default(),
        ];
        lines.extend(
            self.preview_dimensions
                .map(|(width, height)| format!("{width} × {height}")),
        );
        for (index, line) in lines.iter().enumerate() {
            text(
                ui.painter(),
                pos2(middle, image.bottom() + 28.0 + index as f32 * 20.0),
                Align2::CENTER_CENTER,
                line,
                FontId::proportional(12.5),
                Color32::WHITE,
                rect.width() - 24.0,
            );
        }
    }

    fn phantom_header(&mut self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, PH_BLACK);
        painter.hline(
            rect.x_range(),
            rect.bottom() - 1.5,
            Stroke::new(3.0, PH_RED),
        );
        let name = rect.width() - SIZE - MODIFIED;
        let mut x = rect.left();
        for (kind, title, width, inset) in [
            (SortBy::Name, tr("Name"), name, 50.0),
            (SortBy::Size, tr("Size"), SIZE, 8.0),
            (SortBy::Modified, tr("Date modified"), MODIFIED, 8.0),
        ] {
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(width, rect.height()));
            x += width;
            let response = hot(ui, cell, title, title, true);
            if response.hovered() || response.has_focus() {
                painter.rect_filled(cell.shrink2(vec2(0.0, 1.0)), 0.0, PH_RED);
            }
            if kind != SortBy::Name {
                painter.vline(
                    cell.left(),
                    cell.shrink2(vec2(0.0, 6.0)).y_range(),
                    Stroke::new(2.0, Color32::WHITE),
                );
            }
            text(
                &painter,
                pos2(cell.left() + inset, cell.center().y - 1.0),
                Align2::LEFT_CENTER,
                &caps(title),
                FontId::new(11.0, bold_family()),
                Color32::WHITE,
                width - inset - 22.0,
            );
            if self.sort_by == kind {
                shell_art::paint(
                    &painter,
                    if self.sort_desc {
                        "glyph/chevron-down"
                    } else {
                        "glyph/chevron-up"
                    },
                    Rect::from_center_size(
                        pos2(cell.right() - 14.0, cell.center().y - 1.0),
                        vec2(9.0, 9.0),
                    ),
                    Color32::WHITE,
                );
            }
            if pressed(ui, &response) {
                if self.sort_by == kind {
                    self.sort_desc = !self.sort_desc;
                } else {
                    self.sort_by = kind;
                    self.sort_desc = false;
                }
                self.sort_entries();
            }
        }
    }

    fn phantom_list(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        self.phantom_header(ui);
        let area = ui.available_rect_before_wrap();
        if self.entries.is_empty() {
            let center = area.center() - vec2(0.0, 20.0);
            for (radius, color) in [(27.0, PH_BLACK), (20.0, PH_RED)] {
                paint_star(ui.painter(), center - vec2(0.0, 34.0), radius, color);
            }
            text(
                ui.painter(),
                center + vec2(0.0, 14.0),
                Align2::CENTER_CENTER,
                &caps(if self.search_query.is_empty() {
                    tr("This folder is empty.")
                } else {
                    tr("No items match your search.")
                }),
                FontId::new(16.0, bold_family()),
                PH_BLACK,
                area.width() - 40.0,
            );
            return;
        }
        ui.visuals_mut().extreme_bg_color = Color32::WHITE;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("pp_list", &self.folder))
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.reveal_selected)
            && let Some(row) = self.last_selected
            && let Some(offset) = offset_for(row, self.list_view.0, self.list_view.1)
        {
            scroll = scroll.vertical_scroll_offset(offset);
        }
        let mut clicked = None;
        let mut opened = None;
        let output = scroll.show_rows(ui, ROW, self.entries.len(), |ui, rows| {
            for index in rows {
                let entry = &self.entries[index];
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let response = hot(ui, rect, ("entry", &entry.path), &entry.name, true);
                let marked = self.selected.contains(&entry.path);
                self.phantom_entry(ui, rect, entry, marked, &response);
                if response.double_clicked() {
                    opened = Some(index);
                } else if pressed(ui, &response) {
                    clicked = Some(index);
                }
            }
        });
        self.list_view = (output.state.clamped_offset().y, output.inner_rect.height());
        if let Some(entry) = opened.and_then(|index| self.entries.get(index)).cloned() {
            if entry.directory {
                self.navigate(entry.path);
            } else {
                self.select_index(opened.unwrap_or(0), egui::Modifiers::default());
                if self.request.mode == "open" && !self.folder_mode() {
                    self.choose(ui.ctx());
                }
            }
        } else if let Some(index) = clicked {
            let modifiers = ui.input(|input| input.modifiers);
            self.select_index(index, modifiers);
        }
    }

    fn phantom_entry(&self, ui: &Ui, rect: Rect, entry: &Entry, marked: bool, response: &Response) {
        let painter = ui.painter();
        let banner = Rect::from_min_max(
            pos2(rect.left() + 4.0, rect.top() + 1.0),
            pos2(rect.right() - 6.0, rect.bottom() - 1.0),
        );
        if marked {
            selection_banner(painter, banner);
        }
        if response.hovered() && !marked || response.has_focus() {
            hover_outline(painter, banner.shrink(1.0));
        }
        let middle = rect.center().y;
        let picture = picture_for(
            entry.directory.then_some(entry.name.as_str()),
            file_picture(&entry.name),
        );
        entry_icon(
            painter,
            Rect::from_center_size(pos2(rect.left() + 35.0, middle), vec2(22.0, 22.0)),
            picture,
            false,
            false,
        );
        let (ink, quiet) = if marked {
            (Color32::WHITE, Color32::WHITE)
        } else {
            (PH_BLACK, PH_MUTED_ON_WHITE)
        };
        let name = rect.width() - SIZE - MODIFIED;
        let size = if entry.directory {
            String::new()
        } else {
            short_size(entry.size, Skin::Phantom)
        };
        for (x, value, font, color, width) in [
            (50.0, entry.name.as_str(), 13.0, ink, name - 56.0),
            (name + 8.0, size.as_str(), 12.0, quiet, SIZE - 12.0),
            (
                name + SIZE + 8.0,
                date(entry.modified, Skin::Phantom).as_str(),
                12.0,
                quiet,
                MODIFIED - 18.0,
            ),
        ] {
            text(
                painter,
                pos2(rect.left() + x, middle),
                Align2::LEFT_CENTER,
                value,
                FontId::proportional(font),
                color,
                width,
            );
        }
    }

    fn phantom_footer(&mut self, ui: &mut Ui, look: &Look) {
        ui.spacing_mut().item_spacing.y = 8.0;
        if !self.message.is_empty() {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            let font = FontId::proportional(12.5);
            let label = message(&self.message);
            let wide = text_width(ui.painter(), label, font.clone()).min(rect.width() - 44.0);
            let tag = Rect::from_min_size(rect.min, vec2(wide + 40.0, rect.height()));
            slanted(
                ui.painter(),
                tag.shrink(1.0),
                SKEW,
                PH_RED,
                Stroke::new(2.0, Color32::WHITE),
            );
            text(
                ui.painter(),
                tag.center(),
                Align2::CENTER_CENTER,
                label,
                font,
                Color32::WHITE,
                wide,
            );
        }
        if self.request.mode == "save" {
            self.phantom_name(ui);
        }
        if !self.request.choices.is_empty() {
            self.choice_controls(ui);
        }
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        let mut right = rect.right() - 6.0;
        let accept = if self.overwrite_pending.is_some() {
            tr("Replace").to_owned()
        } else if !self.request.accept_label.is_empty() {
            self.request.accept_label.clone()
        } else if self.request.mode == "open" {
            tr("Open").to_owned()
        } else {
            tr("Save").to_owned()
        };
        // The answer the dialog is for: large, red and with the star.
        let font = FontId::new(16.0, bold_family());
        let wide = text_width(ui.painter(), &caps(&accept), font.clone()).min(170.0) + 68.0;
        let area = Rect::from_min_max(
            pos2(right - wide, rect.top()),
            pos2(right, rect.bottom() - 3.0),
        );
        let response = hot(ui, area, "accept", &accept, true);
        let lit = response.hovered() || response.has_focus();
        slanted(
            ui.painter(),
            area,
            10.0,
            if lit { PH_RED_HOVER } else { PH_RED },
            Stroke::new(if lit { 3.0 } else { 2.0 }, Color32::WHITE),
        );
        paint_star(
            ui.painter(),
            pos2(area.left() + 26.0, area.center().y),
            10.0,
            Color32::WHITE,
        );
        text(
            ui.painter(),
            pos2(area.left() + 44.0, area.center().y),
            Align2::LEFT_CENTER,
            &caps(&accept),
            font,
            Color32::WHITE,
            wide - 58.0,
        );
        if pressed(ui, &response) {
            self.accept(ui.ctx());
        }
        right = area.left() - 14.0;
        let cancel = tr("Cancel");
        let area = Rect::from_min_max(
            pos2(right - button_width(ui, cancel), rect.top() + 2.0),
            pos2(right, rect.bottom() - 5.0),
        );
        if pressed(
            ui,
            &action_button(ui, area, "cancel", cancel, true, false, SKEW),
        ) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        right = area.left() - 14.0;
        let mut x = rect.left() + 2.0;
        if !self.request.filters.is_empty() {
            x = self.phantom_filter(ui, look, pos2(x, rect.top() + 3.0), right) + 14.0;
        }
        let count = |one: &'static str, many: &'static str, count: usize| match count {
            1 => tr(one).to_owned(),
            _ => tr(many).replace("{count}", &count.to_string()),
        };
        let mut status = count("1 item", "{count} items", self.entries.len());
        if !self.selected.is_empty() {
            status = count(
                "1 item selected",
                "{count} items selected",
                self.selected.len(),
            );
        } else if self.request.multiple {
            status = format!("{status} // {}", tr("Multiple files"));
        }
        if right - x > 60.0 {
            text(
                ui.painter(),
                pos2(x, rect.center().y - 1.0),
                Align2::LEFT_CENTER,
                &caps(&status),
                FontId::new(11.5, bold_family()),
                Color32::WHITE,
                right - x,
            );
        }
    }

    fn phantom_name(&mut self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        let label = text(
            ui.painter(),
            pos2(rect.left() + 2.0, rect.center().y),
            Align2::LEFT_CENTER,
            &caps(tr("Filename:")),
            FontId::new(13.0, bold_family()),
            Color32::WHITE,
            140.0,
        );
        let area = Rect::from_min_max(
            pos2(label.right() + 12.0, rect.top()),
            pos2(rect.right() - 6.0, rect.bottom()),
        );
        field(ui, area);
        let edit = input(ui, inside(area), &mut self.file_name, "");
        if edit.has_focus() {
            field_ring(ui, area);
        }
        if edit.changed() {
            self.overwrite_pending = None;
        }
        if edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            self.choose(ui.ctx());
        }
    }

    /// File type button with its menu; returns the right edge.
    fn phantom_filter(&mut self, ui: &mut Ui, look: &Look, at: egui::Pos2, limit: f32) -> f32 {
        let label = &self.request.filters[self.current_filter].name;
        let font = FontId::proportional(12.5);
        let wide = (text_width(ui.painter(), label, font.clone()) + 52.0)
            .min(220.0)
            .min((limit - at.x).max(60.0));
        let area = Rect::from_min_size(at, vec2(wide, 30.0));
        let response = hot(ui, area, "filter", label, true);
        let lit = response.hovered() || response.has_focus();
        let (fill, ink) = if lit {
            (PH_RED_HOVER, Color32::WHITE)
        } else {
            (Color32::WHITE, PH_BLACK)
        };
        slanted(ui.painter(), area, SKEW, fill, Stroke::NONE);
        text(
            ui.painter(),
            pos2(area.left() + 14.0, area.center().y),
            Align2::LEFT_CENTER,
            label,
            font,
            ink,
            wide - 46.0,
        );
        shell_art::paint(
            ui.painter(),
            "glyph/chevron-down",
            Rect::from_center_size(pos2(area.right() - 20.0, area.center().y), vec2(11.0, 11.0)),
            ink,
        );
        let mut next = self.current_filter;
        drop_menu(look, &response, |ui| {
            for (index, filter) in self.request.filters.iter().enumerate() {
                if menu_check(ui, look, index == next, &filter.name) {
                    next = index;
                }
            }
        });
        if next != self.current_filter {
            self.current_filter = next;
            self.selected.clear();
            self.refresh();
        }
        area.right()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bundled_phantom_theme_gets_this_dialog() {
        assert!(own_frame(&Theme::builtin("phantom").unwrap()));
        for id in ["win10", "xp-luna", "macos"] {
            assert!(!own_frame(&Theme::builtin(id).unwrap()), "{id}");
        }
    }

    #[test]
    fn path_steps_start_at_home_or_at_the_root() {
        let home = Path::new("/home/someone");
        let steps = crumbs(Path::new("/home/someone/Documents/Invoices"), home);
        let paths: Vec<_> = steps.iter().map(|(_, path)| path.as_path()).collect();
        assert_eq!(
            paths,
            [
                Path::new("/home/someone"),
                Path::new("/home/someone/Documents"),
                Path::new("/home/someone/Documents/Invoices"),
            ]
        );
        assert_eq!(steps[2].0, "Invoices");
        let steps = crumbs(Path::new("/home/someoneelse"), home);
        assert_eq!(steps[0].1, Path::new("/"));
        assert_eq!(steps.len(), 3);
        assert_eq!(crumbs(Path::new("/"), home).len(), 1);
    }

    #[test]
    fn the_keyboard_selection_scrolls_into_view() {
        assert_eq!(offset_for(3, 0.0, 300.0), None);
        assert_eq!(offset_for(12, 0.0, 300.0), Some(90.0));
        assert_eq!(offset_for(1, 90.0, 300.0), Some(30.0));
    }

    #[test]
    fn known_messages_are_translated_and_others_kept() {
        assert_eq!(message("Permission denied"), "Permission denied");
        for known in MESSAGES {
            assert!(!message(known).is_empty());
        }
    }
}
