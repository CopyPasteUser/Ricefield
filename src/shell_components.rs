//! Presentation-only widgets shared by every rice.
//!
//! Widgets return semantic events; filesystem actions remain exclusively in
//! the Explorer controller. Themes may vary their layout without acquiring
//! write permissions or diverging in keyboard behavior.

use crate::theme::{ShellKind, SidebarSection, SidebarSectionMode, Theme};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

#[derive(Clone, Copy)]
pub enum LunaLinkIcon {
    Folder,
    File,
    Computer,
    Bookmark,
    Drive,
    Trash,
}

#[derive(Clone, Copy)]
pub enum LunaPanel {
    Search,
    FolderTree,
    Advanced,
}

#[derive(Clone, Copy)]
pub enum LunaToolbarIcon {
    Back,
    Forward,
    Up,
    Search,
    Folders,
}

pub fn luna_toolbar_button(
    ui: &mut egui::Ui,
    label: &str,
    icon: LunaToolbarIcon,
    enabled: bool,
) -> bool {
    let width = match icon {
        LunaToolbarIcon::Back => 80.0,
        LunaToolbarIcon::Forward => 100.0,
        LunaToolbarIcon::Up => 67.0,
        LunaToolbarIcon::Search => 93.0,
        LunaToolbarIcon::Folders => 97.0,
    };
    let (_, response) = ui
        .add_enabled_ui(enabled, |ui| {
            ui.allocate_exact_size(Vec2::new(width, 35.0), Sense::click())
        })
        .inner;
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let pressed = response.clicked()
        || (enabled
            && response.has_focus()
            && ui.input(|input| {
                input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
            }));
    let center = Pos2::new(response.rect.left() + 17.0, response.rect.center().y);
    let alpha = if enabled { 1.0 } else { 0.4 };
    let paint = ui.painter();
    if response.hovered() || response.has_focus() {
        paint.rect_filled(response.rect, 3, Color32::from_rgb(218, 228, 243));
    }
    match icon {
        LunaToolbarIcon::Back | LunaToolbarIcon::Forward => {
            paint.circle_filled(
                center,
                12.0,
                Color32::from_rgb(66, 158, 52).gamma_multiply(alpha),
            );
            // Authentic XP Luna glossy upper highlight inside the green nav orb.
            paint.circle_filled(
                center + Vec2::new(0.0, -4.5),
                7.2,
                Color32::from_rgba_unmultiplied(180, 238, 152, (95.0 * alpha) as u8),
            );
            paint.circle_stroke(
                center,
                12.0,
                Stroke::new(1.1, Color32::from_rgb(32, 102, 34).gamma_multiply(alpha)),
            );
            let direction = if matches!(icon, LunaToolbarIcon::Back) {
                -1.0
            } else {
                1.0
            };
            let vertices = vec![
                center + Vec2::new(direction * 8.0, 0.0),
                center + Vec2::new(-direction * 2.0, -7.0),
                center + Vec2::new(-direction * 2.0, 7.0),
            ];
            paint.add(egui::Shape::convex_polygon(
                vertices,
                Color32::WHITE.gamma_multiply(alpha),
                Stroke::NONE,
            ));
            paint.rect_filled(
                Rect::from_center_size(
                    center + Vec2::new(-direction * 5.0, 0.0),
                    Vec2::new(9.0, 6.0),
                ),
                0,
                Color32::WHITE.gamma_multiply(alpha),
            );
        }
        LunaToolbarIcon::Up => {
            paint.rect_filled(
                Rect::from_center_size(center + Vec2::new(0.0, 4.0), Vec2::new(22.0, 15.0)),
                2,
                Color32::from_rgb(249, 202, 77),
            );
            paint.line_segment(
                [center + Vec2::new(0.0, 4.0), center + Vec2::new(0.0, -9.0)],
                Stroke::new(3.0, Color32::from_rgb(52, 113, 188)),
            );
            paint.line_segment(
                [
                    center + Vec2::new(0.0, -9.0),
                    center + Vec2::new(-5.0, -3.0),
                ],
                Stroke::new(3.0, Color32::from_rgb(52, 113, 188)),
            );
            paint.line_segment(
                [center + Vec2::new(0.0, -9.0), center + Vec2::new(5.0, -3.0)],
                Stroke::new(3.0, Color32::from_rgb(52, 113, 188)),
            );
        }
        LunaToolbarIcon::Search => {
            paint.circle_filled(
                center + Vec2::new(-3.0, -3.0),
                8.0,
                Color32::from_rgb(116, 185, 216),
            );
            paint.circle_stroke(
                center + Vec2::new(-3.0, -3.0),
                8.0,
                Stroke::new(2.0, Color32::from_rgb(45, 92, 145)),
            );
            paint.line_segment(
                [center + Vec2::new(3.0, 3.0), center + Vec2::new(12.0, 12.0)],
                Stroke::new(4.0, Color32::from_rgb(172, 125, 74)),
            );
        }
        LunaToolbarIcon::Folders => {
            paint.rect_filled(
                Rect::from_min_max(
                    center + Vec2::new(-10.0, -9.0),
                    center + Vec2::new(1.0, -2.0),
                ),
                1,
                Color32::from_rgb(221, 151, 40),
            );
            paint.rect_filled(
                Rect::from_center_size(center + Vec2::new(0.0, 2.0), Vec2::new(23.0, 16.0)),
                2,
                Color32::from_rgb(249, 199, 69),
            );
            paint.line_segment(
                [
                    center + Vec2::new(-8.0, -1.0),
                    center + Vec2::new(9.0, -1.0),
                ],
                Stroke::new(1.0, Color32::from_rgb(255, 231, 139)),
            );
        }
    }
    paint.text(
        Pos2::new(response.rect.left() + 37.0, response.rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        Color32::from_rgb(38, 45, 56).gamma_multiply(alpha),
    );
    pressed
}

impl LunaPanel {
    fn id(self) -> egui::Id {
        let name = match self {
            Self::Search => "search",
            Self::FolderTree => "folders",
            Self::Advanced => "advanced",
        };
        egui::Id::unique(("ricefield-xp-luna", name))
    }
}

pub fn luna_panel_open(ctx: &egui::Context, panel: LunaPanel) -> bool {
    ctx.data_mut(|data| data.get_persisted::<bool>(panel.id()).unwrap_or(false))
}

pub fn luna_toggle_panel(ctx: &egui::Context, panel: LunaPanel) {
    let id = panel.id();
    ctx.data_mut(|data| {
        let open = data.get_persisted::<bool>(id).unwrap_or(false);
        data.insert_persisted(id, !open);
    });
}

/// Task-pane hyperlink with original vector artwork, no platform icon assets.
/// egui's regular Button keeps keyboard focus and activation behavior.
pub fn luna_link(ui: &mut egui::Ui, label: &str, enabled: bool, icon: LunaLinkIcon) -> bool {
    luna_link_response(ui, label, enabled, icon).clicked()
}

/// Full response for Places context menus; other Luna links keep their
/// existing bool-returning API and visual presentation.
pub fn luna_link_response(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    icon: LunaLinkIcon,
) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
        let painter = ui.painter();
        match icon {
            LunaLinkIcon::Folder => {
                painter.rect_filled(
                    Rect::from_min_max(
                        rect.min + Vec2::new(1.0, 3.0),
                        rect.min + Vec2::new(10.0, 8.0),
                    ),
                    0,
                    Color32::from_rgb(223, 158, 30),
                );
                painter.rect_filled(
                    Rect::from_min_max(
                        rect.min + Vec2::new(1.0, 6.0),
                        rect.max - Vec2::new(1.0, 2.0),
                    ),
                    1,
                    Color32::from_rgb(247, 194, 56),
                );
                painter.line_segment(
                    [
                        Pos2::new(rect.left() + 2.0, rect.top() + 8.0),
                        Pos2::new(rect.right() - 2.0, rect.top() + 8.0),
                    ],
                    Stroke::new(1.0, Color32::from_rgb(255, 238, 143)),
                );
            }
            LunaLinkIcon::File => {
                painter.rect_filled(
                    rect.shrink2(Vec2::new(3.0, 1.5)),
                    0,
                    Color32::from_rgb(245, 249, 255),
                );
                painter.rect_stroke(
                    rect.shrink2(Vec2::new(3.0, 1.5)),
                    0,
                    Stroke::new(1.0, Color32::from_rgb(65, 122, 188)),
                    egui::StrokeKind::Inside,
                );
                for y in [6.0, 9.0, 12.0] {
                    painter.line_segment(
                        [rect.min + Vec2::new(5.0, y), rect.min + Vec2::new(11.0, y)],
                        Stroke::new(1.0, Color32::from_rgb(110, 155, 200)),
                    );
                }
            }
            LunaLinkIcon::Computer => {
                painter.rect_filled(
                    Rect::from_min_max(
                        rect.min + Vec2::new(1.0, 2.0),
                        rect.min + Vec2::new(15.0, 12.0),
                    ),
                    1,
                    Color32::from_rgb(64, 99, 155),
                );
                painter.rect_filled(
                    Rect::from_min_max(
                        rect.min + Vec2::new(3.0, 4.0),
                        rect.min + Vec2::new(13.0, 10.0),
                    ),
                    0,
                    Color32::from_rgb(139, 213, 236),
                );
                painter.line_segment(
                    [
                        rect.min + Vec2::new(4.0, 14.0),
                        rect.min + Vec2::new(12.0, 14.0),
                    ],
                    Stroke::new(2.0, Color32::from_rgb(88, 101, 125)),
                );
            }
            LunaLinkIcon::Bookmark => {
                painter.circle_filled(rect.center(), 6.0, Color32::from_rgb(247, 204, 76));
                painter.circle_stroke(
                    rect.center(),
                    6.0,
                    Stroke::new(1.0, Color32::from_rgb(173, 133, 43)),
                );
                painter.circle_filled(rect.center(), 2.0, Color32::from_rgb(255, 244, 172));
            }
            LunaLinkIcon::Drive => {
                painter.rect_filled(
                    Rect::from_min_max(
                        rect.min + Vec2::new(1.0, 5.0),
                        rect.max - Vec2::new(1.0, 2.0),
                    ),
                    2,
                    Color32::from_rgb(176, 188, 205),
                );
                painter.line_segment(
                    [
                        rect.min + Vec2::new(3.0, 10.0),
                        rect.min + Vec2::new(13.0, 10.0),
                    ],
                    Stroke::new(1.0, Color32::from_rgb(83, 104, 137)),
                );
            }
            LunaLinkIcon::Trash => {
                // Windows XP Recycle Bin: translucent blue-grey bin, silver rim, green recycle arrow emblem.
                let body = Rect::from_min_max(
                    rect.min + Vec2::new(2.5, 4.0),
                    rect.max - Vec2::new(2.5, 1.0),
                );
                painter.rect_filled(body, 2, Color32::from_rgb(206, 222, 240));
                painter.rect_stroke(
                    body,
                    2,
                    Stroke::new(1.0, Color32::from_rgb(88, 114, 148)),
                    egui::StrokeKind::Inside,
                );
                painter.rect_filled(
                    Rect::from_min_max(
                        rect.min + Vec2::new(1.5, 2.0),
                        Pos2::new(rect.max.x - 1.5, rect.min.y + 4.5),
                    ),
                    1,
                    Color32::from_rgb(164, 186, 214),
                );
                painter.circle_filled(
                    rect.center() + Vec2::new(0.0, 1.5),
                    3.0,
                    Color32::from_rgb(56, 158, 68),
                );
                painter.circle_filled(
                    rect.center() + Vec2::new(0.0, 1.5),
                    1.1,
                    Color32::from_rgb(206, 222, 240),
                );
            }
        }
        ui.add_enabled(
            enabled,
            egui::Button::new(
                egui::RichText::new(label)
                    .color(if enabled {
                        Color32::from_rgb(24, 68, 155)
                    } else {
                        Color32::from_rgb(90, 108, 140)
                    })
                    .size(12.0),
            )
            .frame(false),
        )
    })
    .inner
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarAction {
    NewFolder,
    Copy,
    Cut,
    Paste,
    Rename,
    Trash,
    Properties,
    Bookmark,
    Refresh,
}

pub fn command_bar(ui: &mut egui::Ui, theme: &Theme, has_selection: bool) -> Option<ToolbarAction> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| match theme.shell_kind() {
        ShellKind::Ribbon | ShellKind::Finder => {
            let finder = theme.shell_kind() == ShellKind::Finder;
            ui.label(
                egui::RichText::new(if finder { "FINDER" } else { "HOME" })
                    .small()
                    .strong()
                    .color(theme.palette.text()),
            );
            ui.separator();
            if ui.small_button("New folder").clicked() {
                action = Some(ToolbarAction::NewFolder);
            }
            if ui
                .add_enabled(has_selection, egui::Button::new("Copy"))
                .clicked()
            {
                action = Some(ToolbarAction::Copy);
            }
            if !finder
                && ui
                    .add_enabled(has_selection, egui::Button::new("Cut"))
                    .clicked()
            {
                action = Some(ToolbarAction::Cut);
            }
            if ui.small_button("Paste").clicked() {
                action = Some(ToolbarAction::Paste);
            }
            if ui
                .add_enabled(has_selection, egui::Button::new("Rename"))
                .clicked()
            {
                action = Some(ToolbarAction::Rename);
            }
            if finder {
                if ui
                    .add_enabled(has_selection, egui::Button::new("Info"))
                    .clicked()
                {
                    action = Some(ToolbarAction::Properties);
                }
            } else if ui
                .add_enabled(has_selection, egui::Button::new("Trash"))
                .clicked()
            {
                action = Some(ToolbarAction::Trash);
            }
        }
        _ => {
            ui.label(
                egui::RichText::new("ORGANIZE")
                    .small()
                    .strong()
                    .color(theme.palette.text()),
            );
            ui.separator();
            if ui.small_button("New folder").clicked() {
                action = Some(ToolbarAction::NewFolder);
            }
            if ui.small_button("Add to favorites").clicked() {
                action = Some(ToolbarAction::Bookmark);
            }
            if ui.small_button("Refresh").clicked() {
                action = Some(ToolbarAction::Refresh);
            }
        }
    });
    action
}

#[derive(Clone, Copy)]
pub enum AeroNavIcon {
    Home,
    Folder,
    Favorite,
    Library,
    Computer,
    Network,
    Trash,
}

/// Explorer tree rows are full-width, left-aligned and keyboard-activatable.
/// Their original vector markers avoid OS-owned assets and font glyph gaps.
pub fn aero_sidebar_link(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    icon: AeroNavIcon,
) -> bool {
    let response = aero_sidebar_response(ui, label, selected, icon);
    response.clicked()
        || (response.has_focus()
            && ui.input(|input| {
                input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
            }))
}

pub fn aero_sidebar_response(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    icon: AeroNavIcon,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(80.0), 26.0),
        Sense::click(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let painter = ui.painter().with_clip_rect(rect);
    if selected || response.hovered() || response.has_focus() {
        painter.rect_filled(
            rect.shrink(1.0),
            2,
            if selected {
                Color32::from_rgb(196, 229, 249)
            } else {
                Color32::from_rgb(227, 241, 251)
            },
        );
        painter.rect_stroke(
            rect.shrink(1.0),
            2,
            Stroke::new(1.0, Color32::from_rgb(142, 189, 215)),
            egui::StrokeKind::Inside,
        );
    }
    let point = |x: f32, y: f32| Pos2::new(rect.left() + x, rect.top() + y);
    match icon {
        AeroNavIcon::Home => {
            painter.line_segment(
                [point(7.5, 13.0), point(14.0, 7.0)],
                Stroke::new(1.8, Color32::from_rgb(47, 114, 182)),
            );
            painter.line_segment(
                [point(14.0, 7.0), point(20.5, 13.0)],
                Stroke::new(1.8, Color32::from_rgb(47, 114, 182)),
            );
            painter.rect_filled(
                Rect::from_min_max(point(10.0, 12.5), point(18.0, 19.5)),
                1,
                Color32::from_rgb(232, 238, 246),
            );
            painter.rect_stroke(
                Rect::from_min_max(point(10.0, 12.5), point(18.0, 19.5)),
                1,
                Stroke::new(1.0, Color32::from_rgb(74, 123, 174)),
                egui::StrokeKind::Inside,
            );
            painter.rect_filled(
                Rect::from_min_max(point(13.0, 15.0), point(15.5, 19.5)),
                0,
                Color32::from_rgb(199, 138, 52),
            );
        }
        AeroNavIcon::Folder => {
            painter.rect_filled(
                Rect::from_min_max(point(8.0, 8.0), point(13.5, 10.5)),
                1,
                Color32::from_rgb(218, 166, 56),
            );
            painter.rect_filled(
                Rect::from_min_max(point(7.5, 10.0), point(20.5, 19.0)),
                1.5,
                Color32::from_rgb(245, 200, 88),
            );
            painter.rect_stroke(
                Rect::from_min_max(point(7.5, 10.0), point(20.5, 19.0)),
                1.5,
                Stroke::new(0.9, Color32::from_rgb(184, 132, 34)),
                egui::StrokeKind::Inside,
            );
        }
        AeroNavIcon::Favorite => {
            painter.circle_filled(point(14.0, 13.0), 6.5, Color32::from_rgb(228, 171, 49));
            painter.circle_filled(point(12.5, 11.0), 2.5, Color32::from_rgb(255, 239, 155));
        }
        AeroNavIcon::Library => {
            for (x, color) in [
                (8.0, Color32::from_rgb(73, 135, 197)),
                (12.0, Color32::from_rgb(99, 162, 100)),
                (16.0, Color32::from_rgb(221, 174, 72)),
            ] {
                painter.rect_filled(
                    Rect::from_min_max(point(x, 7.0), point(x + 4.0, 20.0)),
                    1,
                    color,
                );
                painter.line_segment(
                    [point(x + 1.0, 10.0), point(x + 3.0, 10.0)],
                    Stroke::new(1.0, Color32::WHITE),
                );
            }
        }
        AeroNavIcon::Computer => {
            let screen = Rect::from_min_max(point(7.5, 7.5), point(20.5, 16.5));
            painter.rect_filled(screen, 1.5, Color32::from_rgb(138, 193, 238));
            painter.rect_stroke(
                screen,
                1.5,
                Stroke::new(1.1, Color32::from_rgb(66, 98, 134)),
                egui::StrokeKind::Inside,
            );
            painter.line_segment(
                [point(12.0, 18.5), point(16.0, 18.5)],
                Stroke::new(1.8, Color32::from_rgb(86, 104, 126)),
            );
        }
        AeroNavIcon::Network => {
            painter.line_segment(
                [point(11.0, 9.0), point(19.0, 14.0)],
                Stroke::new(2.0, Color32::from_rgb(78, 139, 180)),
            );
            for (x, y) in [(10.0, 9.0), (20.0, 14.0), (10.0, 19.0)] {
                painter.circle_filled(point(x, y), 3.4, Color32::from_rgb(86, 158, 198));
                painter.circle_stroke(point(x, y), 3.4, Stroke::new(1.0, Color32::WHITE));
            }
        }
        AeroNavIcon::Trash => {
            // Windows 7 Aero clear-glass Recycle Bin with blue rim & specular glass reflection.
            let body = Rect::from_min_max(point(9.0, 7.5), point(20.0, 20.5));
            painter.rect_filled(body, 2, Color32::from_rgba_unmultiplied(198, 229, 248, 220));
            painter.rect_filled(
                Rect::from_min_max(point(10.0, 8.5), point(14.0, 19.0)),
                1,
                Color32::from_rgba_unmultiplied(255, 255, 255, 175),
            );
            painter.rect_stroke(
                body,
                2,
                Stroke::new(1.1, Color32::from_rgb(88, 144, 188)),
                egui::StrokeKind::Inside,
            );
            painter.rect_filled(
                Rect::from_min_max(point(7.5, 5.0), point(21.5, 7.8)),
                1,
                Color32::from_rgb(154, 201, 232),
            );
            painter.rect_stroke(
                Rect::from_min_max(point(7.5, 5.0), point(21.5, 7.8)),
                1,
                Stroke::new(1.0, Color32::from_rgb(88, 144, 188)),
                egui::StrokeKind::Inside,
            );
            painter.line_segment(
                [point(12.5, 10.5), point(12.5, 17.5)],
                Stroke::new(1.0, Color32::from_rgb(112, 165, 204)),
            );
            painter.line_segment(
                [point(16.5, 10.5), point(16.5, 17.5)],
                Stroke::new(1.0, Color32::from_rgb(112, 165, 204)),
            );
        }
    }
    painter.text(
        point(29.0, 13.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        Color32::from_rgb(36, 55, 72),
    );
    response.on_hover_text(label)
}

#[derive(Clone, Copy)]
pub enum Win10NavIcon {
    QuickAccess,
    Folder,
    Computer,
    Network,
    Trash,
}

/// Compact, left-aligned navigation used by the Windows 10 Explorer shell.
/// Icons and selection markers are drawn in egui, not borrowed from Windows.
pub fn win10_sidebar_link(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    selected: bool,
    icon: Win10NavIcon,
) -> bool {
    let response = win10_sidebar_response(ui, theme, label, selected, icon);
    win10_sidebar_activated(ui, &response)
}

pub fn win10_sidebar_activated(ui: &egui::Ui, response: &egui::Response) -> bool {
    response.clicked()
        || (response.has_focus()
            && ui.input(|input| {
                input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
            }))
}

/// Return the full response when a row also needs a device context menu.
pub fn win10_sidebar_response(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    selected: bool,
    icon: Win10NavIcon,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(85.0), 28.0),
        Sense::click(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let painter = ui.painter().with_clip_rect(rect);
    if selected || response.hovered() || response.has_focus() {
        painter.rect_filled(
            rect,
            0,
            if selected {
                theme.palette.selection()
            } else {
                Color32::from_rgb(236, 242, 247)
            },
        );
        if selected {
            painter.rect_filled(
                Rect::from_min_max(rect.left_top(), rect.left_bottom() + Vec2::new(3.0, 0.0)),
                0,
                theme.palette.accent(),
            );
        }
    }
    let center = Pos2::new(rect.left() + 15.0, rect.center().y);
    let blue = theme.palette.accent();
    match icon {
        Win10NavIcon::QuickAccess => {
            painter.circle_filled(center, 6.0, Color32::from_rgb(215, 167, 55));
            painter.line_segment(
                [center + Vec2::new(0.0, -4.0), center + Vec2::new(0.0, 4.0)],
                Stroke::new(1.8, Color32::WHITE),
            );
        }
        Win10NavIcon::Folder => {
            painter.rect_filled(
                Rect::from_center_size(center + Vec2::new(-3.0, -4.0), Vec2::new(13.0, 6.0)),
                1,
                Color32::from_rgb(225, 174, 72),
            );
            painter.rect_filled(
                Rect::from_center_size(center + Vec2::new(0.0, 2.0), Vec2::new(20.0, 12.0)),
                1,
                Color32::from_rgb(241, 197, 89),
            );
        }
        Win10NavIcon::Computer => {
            painter.rect_stroke(
                Rect::from_center_size(center + Vec2::new(0.0, -2.0), Vec2::new(20.0, 13.0)),
                1,
                Stroke::new(2.0, blue),
                egui::StrokeKind::Inside,
            );
            painter.line_segment(
                [center + Vec2::new(-6.0, 8.0), center + Vec2::new(6.0, 8.0)],
                Stroke::new(2.2, blue),
            );
        }
        Win10NavIcon::Network => {
            for (x, y) in [(-6.0, -6.0), (6.0, -2.0), (0.0, 7.0)] {
                painter.circle_filled(center + Vec2::new(x, y), 3.8, blue);
            }
            for (a, b) in [((-6.0, -6.0), (6.0, -2.0)), ((6.0, -2.0), (0.0, 7.0))] {
                painter.line_segment(
                    [center + Vec2::new(a.0, a.1), center + Vec2::new(b.0, b.1)],
                    Stroke::new(1.5, blue),
                );
            }
        }
        Win10NavIcon::Trash => {
            // Windows 10 flat-glass Recycle Bin: crisp silver-blue bin with subtle horizontal ribs.
            let body = Rect::from_center_size(center + Vec2::new(0.0, 1.5), Vec2::new(12.0, 13.0));
            painter.rect_filled(body, 1, Color32::from_rgb(218, 232, 245));
            painter.rect_stroke(body, 1, Stroke::new(1.3, blue), egui::StrokeKind::Inside);
            painter.line_segment(
                [
                    center + Vec2::new(-7.5, -5.5),
                    center + Vec2::new(7.5, -5.5),
                ],
                Stroke::new(1.6, blue),
            );
            painter.line_segment(
                [
                    center + Vec2::new(-2.5, -7.5),
                    center + Vec2::new(2.5, -7.5),
                ],
                Stroke::new(1.6, blue),
            );
            painter.line_segment(
                [
                    center + Vec2::new(-2.2, -2.0),
                    center + Vec2::new(-2.2, 5.5),
                ],
                Stroke::new(1.1, Color32::from_rgb(92, 138, 178)),
            );
            painter.line_segment(
                [center + Vec2::new(2.2, -2.0), center + Vec2::new(2.2, 5.5)],
                Stroke::new(1.1, Color32::from_rgb(92, 138, 178)),
            );
        }
    }
    painter.text(
        Pos2::new(rect.left() + 31.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        theme.palette.text(),
    );
    response.on_hover_text(label)
}

/// Modern Linux sidebar row with a dedicated vector trash-can icon.
pub fn modern_trash_sidebar_response(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(85.0), 29.0),
        Sense::click(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let p = ui.painter().with_clip_rect(rect);
    let radius = theme.metrics.rounding.min(10);
    if selected || response.hovered() || response.has_focus() {
        p.rect_filled(
            rect.shrink(1.0),
            radius,
            if selected {
                theme.palette.selection()
            } else {
                theme.palette.panel()
            },
        );
    }
    let c = Pos2::new(rect.left() + 16.0, rect.center().y);
    let ink = if selected {
        theme.palette.accent()
    } else {
        theme.palette.muted()
    };
    p.line_segment(
        [c + Vec2::new(-6.0, -4.5), c + Vec2::new(6.0, -4.5)],
        Stroke::new(1.6, ink),
    );
    p.rect_stroke(
        Rect::from_min_max(c + Vec2::new(-2.4, -7.0), c + Vec2::new(2.4, -4.5)),
        1,
        Stroke::new(1.3, ink),
        egui::StrokeKind::Inside,
    );
    p.rect_stroke(
        Rect::from_min_max(c + Vec2::new(-4.8, -4.5), c + Vec2::new(4.8, 6.8)),
        2,
        Stroke::new(1.5, ink),
        egui::StrokeKind::Inside,
    );
    p.line_segment(
        [c + Vec2::new(-1.6, -1.8), c + Vec2::new(-1.6, 4.2)],
        Stroke::new(1.2, ink),
    );
    p.line_segment(
        [c + Vec2::new(1.6, -1.8), c + Vec2::new(1.6, 4.2)],
        Stroke::new(1.2, ink),
    );
    p.text(
        Pos2::new(rect.left() + 31.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        theme.palette.text(),
    );
    response
}

fn sidebar_default_open(section: SidebarSection) -> bool {
    section != SidebarSection::Volumes
}

pub fn sidebar_section(
    ui: &mut egui::Ui,
    theme: &Theme,
    index: usize,
    section: SidebarSection,
    contents: impl FnOnce(&mut egui::Ui),
) {
    if theme.shell_kind() == ShellKind::Luna {
        // XP's Explorer uses individual task panes rather than a flat tree of
        // headings. Keep the expanded state in egui's persistent UI memory so
        // collapsing a pane never mutates file-manager or theme state.
        let id = ui.make_persistent_id(("luna-task-pane", theme.id.as_str(), index));
        let expanded = ui.data_mut(|data| {
            data.get_persisted::<bool>(id)
                .unwrap_or(sidebar_default_open(section))
        });
        let heading = luna_section_title(section);
        let display_title = if ui.available_width() < 185.0 {
            match section {
                SidebarSection::Tasks => "Tasks",
                SidebarSection::Places => "Places",
                SidebarSection::Favorites => "Details",
                SidebarSection::Volumes => "Drives",
            }
        } else {
            heading
        };
        let is_primary = section == SidebarSection::Tasks;
        let header_bg = if is_primary {
            Color32::from_rgb(30, 84, 186)
        } else {
            Color32::from_rgb(232, 240, 255)
        };
        let header_fg = if is_primary {
            Color32::WHITE
        } else {
            Color32::from_rgb(33, 93, 198)
        };
        let header_radius = egui::CornerRadius {
            nw: 5,
            ne: 5,
            sw: 0,
            se: 0,
        };
        let header = egui::Button::new(
            egui::RichText::new(display_title)
                .strong()
                .size(12.2)
                .color(header_fg),
        )
        .fill(header_bg)
        .stroke(egui::Stroke::new(
            1.0,
            if is_primary {
                Color32::from_rgb(22, 68, 158)
            } else {
                Color32::WHITE
            },
        ))
        .corner_radius(header_radius);
        let response = ui
            .add_sized([ui.available_width(), 27.0], header)
            .on_hover_text(format!("Toggle {heading}"));
        let center = Pos2::new(response.rect.right() - 14.0, response.rect.center().y);
        let badge_fill = if is_primary {
            Color32::from_rgb(16, 62, 152)
        } else {
            Color32::from_rgb(245, 249, 255)
        };
        let badge_stroke = if is_primary {
            Color32::from_rgb(138, 178, 244)
        } else {
            Color32::from_rgb(164, 188, 228)
        };
        let chevron_ink = if is_primary {
            Color32::WHITE
        } else {
            Color32::from_rgb(33, 93, 198)
        };
        ui.painter().circle_filled(center, 8.0, badge_fill);
        ui.painter()
            .circle_stroke(center, 8.0, Stroke::new(1.0, badge_stroke));
        // Iconic Windows XP double-chevron inside the circular toggle button.
        let dy = if expanded { -1.5 } else { 1.5 };
        for offset in [-2.2_f32, 1.8_f32] {
            let cy = center.y + offset;
            ui.painter().line_segment(
                [
                    Pos2::new(center.x - 3.0, cy - dy),
                    Pos2::new(center.x, cy + dy),
                ],
                Stroke::new(1.5, chevron_ink),
            );
            ui.painter().line_segment(
                [
                    Pos2::new(center.x, cy + dy),
                    Pos2::new(center.x + 3.0, cy - dy),
                ],
                Stroke::new(1.5, chevron_ink),
            );
        }
        if response.clicked() {
            ui.data_mut(|data| data.insert_persisted(id, !expanded));
        }
        if expanded {
            let body_width = (ui.available_width() - 16.0).max(0.0);
            egui::Frame::new()
                .fill(Color32::from_rgb(214, 223, 247))
                .stroke(egui::Stroke::new(1.0, Color32::WHITE))
                .inner_margin(egui::Margin::symmetric(7, 8))
                .show(ui, |ui| {
                    ui.set_min_width(body_width);
                    contents(ui);
                });
        }
        return;
    }
    let title = if theme.shell_kind() == ShellKind::Classic {
        match section {
            SidebarSection::Tasks => "File Tasks",
            SidebarSection::Places => "Folders",
            SidebarSection::Favorites => "Favorites",
            SidebarSection::Volumes => "Drives and Network",
        }
    } else if theme.shell_kind() == ShellKind::Chromeos {
        match section {
            SidebarSection::Tasks => "Tools",
            SidebarSection::Places => "My files",
            SidebarSection::Favorites => "Shortcuts",
            SidebarSection::Volumes => "Storage & network",
        }
    } else if theme.shell_kind() == ShellKind::Finder {
        match section {
            SidebarSection::Tasks => "Tools",
            SidebarSection::Places => "Places",
            SidebarSection::Favorites => "Favorites",
            SidebarSection::Volumes => "Locations",
        }
    } else if theme.shell_kind() == ShellKind::Aqua {
        match section {
            SidebarSection::Tasks => "CREATIVE TOOLS",
            SidebarSection::Places => "MY SPACES",
            SidebarSection::Favorites => "FAVORITE PLACES",
            SidebarSection::Volumes => "CONNECTED WORLDS",
        }
    } else if theme.shell_kind() == ShellKind::Ribbon {
        match section {
            SidebarSection::Tasks => "File tasks",
            SidebarSection::Places => "This PC",
            SidebarSection::Favorites => "Quick access",
            SidebarSection::Volumes => "Network & drives",
        }
    } else if theme.shell_kind() == ShellKind::Aero {
        match section {
            SidebarSection::Tasks => "File tasks",
            SidebarSection::Places => "Places",
            SidebarSection::Favorites => "Favorites",
            SidebarSection::Volumes => "Computer & Network",
        }
    } else {
        match section {
            SidebarSection::Tasks => "FILE TASKS",
            SidebarSection::Places => "PLACES",
            SidebarSection::Favorites => "FAVORITES",
            SidebarSection::Volumes => "VOLUMES",
        }
    };
    // Volumes is called Locations in Finder. Hide device/network inventories
    // until requested, across both flat and collapsible rice layouts.
    if section == SidebarSection::Volumes
        || theme.sidebar_section_mode() == SidebarSectionMode::Collapsible
    {
        egui::CollapsingHeader::new(title)
            .id_salt((theme.id.as_str(), index))
            .default_open(sidebar_default_open(section))
            .show(ui, contents);
    } else {
        ui.label(
            egui::RichText::new(title)
                .size(
                    if matches!(
                        theme.shell_kind(),
                        ShellKind::Aero
                            | ShellKind::Ribbon
                            | ShellKind::Aqua
                            | ShellKind::Finder
                            | ShellKind::Chromeos
                    ) {
                        12.5
                    } else {
                        10.5
                    },
                )
                .strong()
                .color(
                    if matches!(
                        theme.shell_kind(),
                        ShellKind::Aero
                            | ShellKind::Ribbon
                            | ShellKind::Aqua
                            | ShellKind::Finder
                            | ShellKind::Chromeos
                    ) {
                        theme.palette.text()
                    } else {
                        theme.palette.muted()
                    },
                ),
        );
        contents(ui);
    }
}

fn luna_section_title(section: SidebarSection) -> &'static str {
    match section {
        SidebarSection::Tasks => "File and Folder Tasks",
        SidebarSection::Places => "Other Places",
        SidebarSection::Favorites => "Details",
        SidebarSection::Volumes => "Devices and Drives",
    }
}

/// Visual emblem drawn in a rice-native modal dialog header/hero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogIcon {
    None,
    Trash,
    Danger,
    Rename,
    Folder,
    Info,
    Network,
    Archive,
    Tag,
    Transfer,
    Apps,
    Keyboard,
    Customize,
}

/// Semantic accent tone for a rice-native modal dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogTone {
    Neutral,
    Accent,
    Warning,
    Danger,
}

#[derive(Clone, Copy)]
struct DialogStyle {
    skin: &'static str,
    dark: bool,
    body_bg: Color32,
    header_bg: Color32,
    card_bg: Color32,
    footer_bg: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    danger: Color32,
    warning: Color32,
    radius: u8,
    border_w: f32,
    shadow: egui::Shadow,
}

fn dialog_style(theme: &Theme) -> DialogStyle {
    let dark = theme.is_dark();
    let accent = theme.palette.accent();
    match theme.id.as_str() {
        "phantom" => DialogStyle {
            skin: "phantom",
            dark: true,
            body_bg: Color32::from_rgb(0x11, 0x11, 0x15),
            header_bg: Color32::from_rgb(0x0a, 0x0a, 0x0c),
            card_bg: Color32::from_rgb(0x08, 0x08, 0x0a),
            footer_bg: Color32::from_rgb(0x0c, 0x0c, 0x10),
            border: Color32::WHITE,
            text: Color32::WHITE,
            muted: Color32::from_rgb(0xb8, 0xb8, 0xc2),
            accent: Color32::from_rgb(0xd9, 0x04, 0x16),
            danger: Color32::from_rgb(0xd9, 0x04, 0x16),
            warning: Color32::from_rgb(0xff, 0x45, 0x52),
            radius: 0,
            border_w: 2.0,
            shadow: egui::Shadow {
                offset: [5, 5],
                blur: 0,
                spread: 0,
                color: Color32::from_rgb(0xd9, 0x04, 0x16),
            },
        },
        "xp-luna" => DialogStyle {
            skin: "xp-luna",
            dark: false,
            body_bg: Color32::from_rgb(0xec, 0xe9, 0xd8),
            header_bg: Color32::from_rgb(0x18, 0x55, 0xc8),
            card_bg: Color32::WHITE,
            footer_bg: Color32::from_rgb(0xe2, 0xdf, 0xcb),
            border: Color32::from_rgb(0x08, 0x31, 0xd9),
            text: Color32::from_rgb(0x11, 0x11, 0x11),
            muted: Color32::from_rgb(0x5a, 0x58, 0x4e),
            accent: Color32::from_rgb(0x22, 0x62, 0xc9),
            danger: Color32::from_rgb(0xc4, 0x2b, 0x1c),
            warning: Color32::from_rgb(0xc9, 0x6f, 0x0d),
            radius: 5,
            border_w: 1.5,
            shadow: egui::Shadow {
                offset: [3, 4],
                blur: 10,
                spread: 0,
                color: Color32::from_black_alpha(95),
            },
        },
        "macos" => {
            if dark {
                DialogStyle {
                    skin: "macos",
                    dark: true,
                    body_bg: Color32::from_rgb(0x28, 0x28, 0x2b),
                    header_bg: Color32::from_rgb(0x30, 0x30, 0x34),
                    card_bg: Color32::from_rgb(0x1f, 0x1f, 0x22),
                    footer_bg: Color32::from_rgb(0x23, 0x23, 0x26),
                    border: Color32::from_rgb(0x46, 0x46, 0x4b),
                    text: Color32::from_rgb(0xf2, 0xf2, 0xf5),
                    muted: Color32::from_rgb(0x9f, 0x9f, 0xa8),
                    accent,
                    danger: Color32::from_rgb(0xff, 0x45, 0x3a),
                    warning: Color32::from_rgb(0xff, 0x9f, 0x0a),
                    radius: 12,
                    border_w: 1.0,
                    shadow: egui::Shadow {
                        offset: [0, 10],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(120),
                    },
                }
            } else {
                DialogStyle {
                    skin: "macos",
                    dark: false,
                    body_bg: Color32::from_rgb(0xf5, 0xf5, 0xf7),
                    header_bg: Color32::from_rgb(0xec, 0xec, 0xf0),
                    card_bg: Color32::WHITE,
                    footer_bg: Color32::from_rgb(0xee, 0xee, 0xf2),
                    border: Color32::from_rgb(0xd0, 0xd0, 0xd7),
                    text: Color32::from_rgb(0x1d, 0x1d, 0x1f),
                    muted: Color32::from_rgb(0x6e, 0x6e, 0x73),
                    accent,
                    danger: Color32::from_rgb(0xd7, 0x00, 0x15),
                    warning: Color32::from_rgb(0xc9, 0x6d, 0x00),
                    radius: 12,
                    border_w: 1.0,
                    shadow: egui::Shadow {
                        offset: [0, 10],
                        blur: 26,
                        spread: 0,
                        color: Color32::from_black_alpha(75),
                    },
                }
            }
        }
        _ => {
            if dark {
                DialogStyle {
                    skin: "win10",
                    dark: true,
                    body_bg: Color32::from_rgb(0x2b, 0x2b, 0x2e),
                    header_bg: Color32::from_rgb(0x1f, 0x1f, 0x22),
                    card_bg: Color32::from_rgb(0x1b, 0x1b, 0x1e),
                    footer_bg: Color32::from_rgb(0x20, 0x20, 0x23),
                    border: Color32::from_rgb(0x4e, 0x4e, 0x54),
                    text: Color32::from_rgb(0xf5, 0xf5, 0xf7),
                    muted: Color32::from_rgb(0xa8, 0xa8, 0xb0),
                    accent,
                    danger: Color32::from_rgb(0xc4, 0x2b, 0x1c),
                    warning: Color32::from_rgb(0xe3, 0x8b, 0x17),
                    radius: 0,
                    border_w: 1.0,
                    shadow: egui::Shadow {
                        offset: [0, 8],
                        blur: 24,
                        spread: 0,
                        color: Color32::from_black_alpha(135),
                    },
                }
            } else {
                DialogStyle {
                    skin: "win10",
                    dark: false,
                    body_bg: Color32::from_rgb(0xf7, 0xf7, 0xf7),
                    header_bg: Color32::from_rgb(0xf0, 0xf0, 0xf0),
                    card_bg: Color32::WHITE,
                    footer_bg: Color32::from_rgb(0xee, 0xee, 0xee),
                    border: Color32::from_rgb(0xb8, 0xb8, 0xb8),
                    text: Color32::from_rgb(0x14, 0x14, 0x14),
                    muted: Color32::from_rgb(0x5c, 0x5c, 0x5c),
                    accent,
                    danger: Color32::from_rgb(0xc4, 0x2b, 0x1c),
                    warning: Color32::from_rgb(0xc9, 0x6d, 0x00),
                    radius: 0,
                    border_w: 1.0,
                    shadow: egui::Shadow {
                        offset: [0, 8],
                        blur: 22,
                        spread: 0,
                        color: Color32::from_black_alpha(70),
                    },
                }
            }
        }
    }
}

fn tone_color(st: DialogStyle, tone: DialogTone) -> Color32 {
    match tone {
        DialogTone::Neutral | DialogTone::Accent => st.accent,
        DialogTone::Warning => st.warning,
        DialogTone::Danger => st.danger,
    }
}

fn star_pts(cx: f32, cy: f32, r_out: f32, r_in: f32) -> Vec<Pos2> {
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let a = (-16.0_f32 + i as f32 * 36.0).to_radians();
        let r = if i % 2 == 0 { r_out } else { r_in };
        pts.push(Pos2::new(cx + a.cos() * r, cy + a.sin() * r));
    }
    pts
}

/// Draw a crisp 40x40 vector emblem badge inside a dialog hero.
pub fn paint_dialog_emblem(ui: &mut egui::Ui, icon: DialogIcon, tone: DialogTone, theme: &Theme) {
    if icon == DialogIcon::None {
        return;
    }
    let st = dialog_style(theme);
    let color = tone_color(st, tone);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
    let p = ui.painter();
    let badge_r = if st.skin == "phantom" || st.skin == "win10" {
        0
    } else if st.skin == "macos" {
        10
    } else {
        6
    };
    let bg = if st.skin == "phantom" {
        if tone == DialogTone::Danger || tone == DialogTone::Warning {
            color
        } else {
            Color32::from_rgb(0x1f, 0x1f, 0x24)
        }
    } else {
        color.gamma_multiply(if st.dark { 0.22 } else { 0.14 })
    };
    let fg = if st.skin == "phantom" { Color32::WHITE } else { color };
    p.rect_filled(rect, badge_r, bg);
    p.rect_stroke(
        rect,
        badge_r,
        Stroke::new(
            if st.skin == "phantom" { 2.0 } else { 1.0 },
            if st.skin == "phantom" { Color32::WHITE } else { color.gamma_multiply(0.55) },
        ),
        egui::StrokeKind::Inside,
    );
    let c = rect.center();
    let s = Stroke::new(2.0, fg);
    match icon {
        DialogIcon::Trash => {
            p.line_segment([Pos2::new(c.x - 8.0, c.y - 6.0), Pos2::new(c.x + 8.0, c.y - 6.0)], s);
            p.line_segment([Pos2::new(c.x - 3.0, c.y - 9.0), Pos2::new(c.x + 3.0, c.y - 9.0)], s);
            let body = Rect::from_min_max(Pos2::new(c.x - 6.5, c.y - 4.0), Pos2::new(c.x + 6.5, c.y + 8.5));
            p.rect_stroke(body, 1, s, egui::StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 2.2, c.y - 1.0), Pos2::new(c.x - 2.2, c.y + 5.5)], Stroke::new(1.5, fg));
            p.line_segment([Pos2::new(c.x + 2.2, c.y - 1.0), Pos2::new(c.x + 2.2, c.y + 5.5)], Stroke::new(1.5, fg));
        }
        DialogIcon::Danger => {
            let tri = vec![
                Pos2::new(c.x, c.y - 9.0),
                Pos2::new(c.x + 9.5, c.y + 8.0),
                Pos2::new(c.x - 9.5, c.y + 8.0),
            ];
            p.add(egui::Shape::closed_line(tri, s));
            p.line_segment([Pos2::new(c.x, c.y - 2.5), Pos2::new(c.x, c.y + 2.5)], s);
            p.circle_filled(Pos2::new(c.x, c.y + 5.4), 1.4, fg);
        }
        DialogIcon::Folder => {
            let body = Rect::from_min_max(Pos2::new(c.x - 9.0, c.y - 4.5), Pos2::new(c.x + 9.0, c.y + 7.5));
            p.rect_stroke(body, 1, s, egui::StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 9.0, c.y - 4.5), Pos2::new(c.x - 9.0, c.y - 7.5)], s);
            p.line_segment([Pos2::new(c.x - 9.0, c.y - 7.5), Pos2::new(c.x - 2.0, c.y - 7.5)], s);
            p.line_segment([Pos2::new(c.x - 2.0, c.y - 7.5), Pos2::new(c.x + 0.5, c.y - 4.5)], s);
        }
        DialogIcon::Rename => {
            p.line_segment([Pos2::new(c.x - 7.5, c.y + 7.5), Pos2::new(c.x + 6.5, c.y - 6.5)], Stroke::new(2.4, fg));
            p.line_segment([Pos2::new(c.x - 8.5, c.y + 8.5), Pos2::new(c.x - 4.0, c.y + 7.5)], Stroke::new(1.8, fg));
            p.line_segment([Pos2::new(c.x + 3.5, c.y - 8.0), Pos2::new(c.x + 8.5, c.y - 3.0)], Stroke::new(2.0, fg));
        }
        DialogIcon::Network => {
            p.circle_stroke(c, 8.0, s);
            p.line_segment([Pos2::new(c.x - 8.0, c.y), Pos2::new(c.x + 8.0, c.y)], Stroke::new(1.4, fg));
            p.line_segment([Pos2::new(c.x, c.y - 8.0), Pos2::new(c.x, c.y + 8.0)], Stroke::new(1.4, fg));
        }
        DialogIcon::Archive => {
            let box_r = Rect::from_min_max(Pos2::new(c.x - 8.5, c.y - 7.0), Pos2::new(c.x + 8.5, c.y + 7.5));
            p.rect_stroke(box_r, 1, s, egui::StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 8.5, c.y - 2.0), Pos2::new(c.x + 8.5, c.y - 2.0)], Stroke::new(1.6, fg));
            p.line_segment([Pos2::new(c.x - 3.0, c.y + 2.5), Pos2::new(c.x + 3.0, c.y + 2.5)], s);
        }
        DialogIcon::Transfer => {
            p.line_segment([Pos2::new(c.x - 8.0, c.y - 3.5), Pos2::new(c.x + 7.0, c.y - 3.5)], s);
            p.line_segment([Pos2::new(c.x + 3.5, c.y - 7.0), Pos2::new(c.x + 7.5, c.y - 3.5)], s);
            p.line_segment([Pos2::new(c.x + 8.0, c.y + 3.5), Pos2::new(c.x - 7.0, c.y + 3.5)], s);
            p.line_segment([Pos2::new(c.x - 3.5, c.y + 7.0), Pos2::new(c.x - 7.5, c.y + 3.5)], s);
        }
        DialogIcon::Apps => {
            for ry in [-4.5_f32, 4.5] {
                for rx in [-4.5_f32, 4.5] {
                    p.rect_filled(Rect::from_center_size(Pos2::new(c.x + rx, c.y + ry), Vec2::splat(5.5)), 1, fg);
                }
            }
        }
        DialogIcon::Keyboard => {
            let kb = Rect::from_center_size(c, Vec2::new(19.0, 12.0));
            p.rect_stroke(kb, 1, s, egui::StrokeKind::Inside);
            for dx in [-5.0_f32, 0.0, 5.0] {
                p.circle_filled(Pos2::new(c.x + dx, c.y - 1.5), 1.1, fg);
            }
            p.line_segment([Pos2::new(c.x - 4.5, c.y + 2.8), Pos2::new(c.x + 4.5, c.y + 2.8)], Stroke::new(1.5, fg));
        }
        DialogIcon::Tag => {
            let pts = vec![
                Pos2::new(c.x - 8.0, c.y - 6.0),
                Pos2::new(c.x + 1.0, c.y - 6.0),
                Pos2::new(c.x + 8.5, c.y + 1.5),
                Pos2::new(c.x + 1.5, c.y + 8.5),
                Pos2::new(c.x - 8.0, c.y - 1.0),
            ];
            p.add(egui::Shape::closed_line(pts, s));
            p.circle_filled(Pos2::new(c.x - 3.5, c.y - 2.0), 1.5, fg);
        }
        DialogIcon::Customize => {
            p.circle_stroke(c, 8.0, s);
            p.circle_filled(Pos2::new(c.x - 3.0, c.y - 2.5), 1.6, fg);
            p.circle_filled(Pos2::new(c.x + 3.0, c.y - 2.5), 1.6, fg);
            p.circle_filled(Pos2::new(c.x - 1.0, c.y + 3.5), 1.6, fg);
        }
        DialogIcon::Info | DialogIcon::None => {
            p.circle_stroke(c, 8.0, s);
            p.circle_filled(Pos2::new(c.x, c.y - 3.8), 1.3, fg);
            p.line_segment([Pos2::new(c.x, c.y - 0.5), Pos2::new(c.x, c.y + 5.0)], s);
        }
    }
}

/// Hero block inside a modal: vector emblem + strong headline + muted subtitle.
pub fn dialog_hero(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: DialogIcon,
    tone: DialogTone,
    headline: &str,
    subtitle: &str,
) {
    let st = dialog_style(theme);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        paint_dialog_emblem(ui, icon, tone, theme);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let head_color = if tone == DialogTone::Danger {
                if st.dark { Color32::from_rgb(0xff, 0x7a, 0x82) } else { st.danger }
            } else {
                st.text
            };
            ui.label(egui::RichText::new(headline).size(15.0).strong().color(head_color));
            if !subtitle.is_empty() {
                ui.label(egui::RichText::new(subtitle).size(12.0).color(st.muted));
            }
        });
    });
    ui.add_space(10.0);
}

/// Generous content body container inside a rice-native modal dialog.
pub fn dialog_body<R>(
    ui: &mut egui::Ui,
    theme: &Theme,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let _st = dialog_style(theme);
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            contents(ui)
        })
        .inner
}

/// Inset card frame for file lists, forms, and previews inside a dialog.
pub fn dialog_inset_card<R>(
    ui: &mut egui::Ui,
    theme: &Theme,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let st = dialog_style(theme);
    let r = if st.skin == "macos" { 8 } else if st.skin == "xp-luna" { 3 } else { 0 };
    egui::Frame::new()
        .fill(st.card_bg)
        .stroke(Stroke::new(
            if st.skin == "phantom" { 1.5 } else { 1.0 },
            st.border.gamma_multiply(if st.skin == "phantom" { 0.85 } else { 0.65 }),
        ))
        .corner_radius(r)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, contents)
        .inner
}

/// Separated footer strip with right-aligned action buttons.
pub fn dialog_footer(
    ui: &mut egui::Ui,
    theme: &Theme,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let st = dialog_style(theme);
    let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(sep_rect.left()..=sep_rect.right(), sep_rect.center().y, Stroke::new(1.0, st.border.gamma_multiply(0.55)));
    let bottom_r = egui::CornerRadius { nw: 0, ne: 0, sw: st.radius, se: st.radius };
    egui::Frame::new()
        .fill(st.footer_bg)
        .corner_radius(bottom_r)
        .inner_margin(egui::Margin::symmetric(18, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                contents(ui);
            });
        });
}

/// Primary accent button sized cleanly for modal dialog footers.
pub fn primary_button(ui: &mut egui::Ui, theme: &Theme, label: &str, enabled: bool) -> egui::Response {
    let st = dialog_style(theme);
    let fill = if enabled { st.accent } else { st.accent.gamma_multiply(0.38) };
    let fg = if enabled { Color32::WHITE } else { Color32::from_white_alpha(190) };
    let stroke = if st.skin == "phantom" {
        Stroke::new(2.0, Color32::WHITE)
    } else if st.skin == "xp-luna" {
        Stroke::new(1.0, Color32::from_rgb(0x0e, 0x3d, 0x8c))
    } else {
        Stroke::new(1.0, fill)
    };
    let r = if st.skin == "macos" { 7 } else if st.skin == "xp-luna" { 3 } else { 0 };
    let btn = egui::Button::new(egui::RichText::new(label).size(12.5).strong().color(fg))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(r)
        .min_size(Vec2::new(98.0, 30.0));
    ui.add_enabled(enabled, btn)
}

/// High-contrast destructive button (Trash / Delete permanently).
pub fn danger_button(ui: &mut egui::Ui, theme: &Theme, label: &str, enabled: bool) -> egui::Response {
    let st = dialog_style(theme);
    let fill = if enabled { st.danger } else { st.danger.gamma_multiply(0.38) };
    let fg = if enabled { Color32::WHITE } else { Color32::from_white_alpha(190) };
    let stroke = if st.skin == "phantom" {
        Stroke::new(2.0, Color32::WHITE)
    } else {
        Stroke::new(1.0, fill)
    };
    let r = if st.skin == "macos" { 7 } else if st.skin == "xp-luna" { 3 } else { 0 };
    let btn = egui::Button::new(egui::RichText::new(label).size(12.5).strong().color(fg))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(r)
        .min_size(Vec2::new(118.0, 30.0));
    ui.add_enabled(enabled, btn)
}

/// Clean neutral secondary button (Cancel / Close).
pub fn secondary_button(ui: &mut egui::Ui, theme: &Theme, label: &str, enabled: bool) -> egui::Response {
    let st = dialog_style(theme);
    let fill = if st.skin == "phantom" {
        Color32::from_rgb(0x1a, 0x1a, 0x20)
    } else if st.dark {
        Color32::from_rgb(0x33, 0x33, 0x38)
    } else {
        Color32::from_rgb(0xea, 0xea, 0xec)
    };
    let r = if st.skin == "macos" { 7 } else if st.skin == "xp-luna" { 3 } else { 0 };
    let btn = egui::Button::new(egui::RichText::new(label).size(12.5).color(st.text))
        .fill(fill)
        .stroke(Stroke::new(if st.skin == "phantom" { 1.5 } else { 1.0 }, st.border.gamma_multiply(0.75)))
        .corner_radius(r)
        .min_size(Vec2::new(88.0, 30.0));
    ui.add_enabled(enabled, btn)
}

/// Rice-native modal dialog with backdrop dimming, bespoke header chrome, and
/// crisp border/shadow. Returns ``true`` if the user clicked the header close ``×``.
pub fn show_rice_dialog(
    context: &egui::Context,
    theme: &Theme,
    id: &'static str,
    title: impl Into<String>,
    tone: DialogTone,
    resizable: bool,
    default_width: Option<f32>,
    contents: impl FnOnce(&mut egui::Ui),
) -> bool {
    let st = dialog_style(theme);
    let title_str = title.into();
    let win_id = egui::Id::unique(id);
    let mut closed_via_x = false;

    let screen = context.content_rect();
    egui::Area::new(win_id.with("backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(context, |ui| {
            ui.allocate_exact_size(screen.size(), Sense::click());
            let alpha = if st.dark { 118 } else { 68 };
            ui.painter().rect_filled(screen, 0, Color32::from_black_alpha(alpha));
        });

    let available = screen.width();
    let frame = egui::Frame::new()
        .fill(st.body_bg)
        .stroke(Stroke::new(st.border_w, st.border))
        .corner_radius(st.radius)
        .shadow(st.shadow)
        .inner_margin(egui::Margin::ZERO);

    let mut window = egui::Window::new(title_str.clone())
        .id(win_id)
        .order(egui::Order::Foreground)
        .title_bar(false)
        .collapsible(false)
        .resizable(resizable)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(frame)
        .max_width((available - 28.0).max(220.0));
    if let Some(width) = default_width {
        let clamped = width.min((available - 28.0).max(220.0));
        window = window.default_width(clamped).min_width(clamped.min(360.0));
    }

    window.show(context, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let hdr_h = match st.skin {
            "xp-luna" => 34.0,
            "phantom" => 44.0,
            _ => 40.0,
        };
        let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(320.0), hdr_h), Sense::hover());
        let top_r = egui::CornerRadius { nw: st.radius, ne: st.radius, sw: 0, se: 0 };
        {
            let p = ui.painter();
            match st.skin {
                "phantom" => {
                    p.rect_filled(hdr_rect, 0, st.header_bg);
                    let slash_x = (hdr_rect.left() + hdr_rect.width() * 0.62).min(hdr_rect.right() - 72.0);
                    let slash = vec![
                        hdr_rect.left_top(),
                        Pos2::new(slash_x + 14.0, hdr_rect.top()),
                        Pos2::new(slash_x - 8.0, hdr_rect.bottom()),
                        hdr_rect.left_bottom(),
                    ];
                    p.add(egui::Shape::convex_polygon(slash, tone_color(st, tone), Stroke::NONE));
                    let stripe = vec![
                        Pos2::new(slash_x + 14.0, hdr_rect.top()),
                        Pos2::new(slash_x + 19.0, hdr_rect.top()),
                        Pos2::new(slash_x - 3.0, hdr_rect.bottom()),
                        Pos2::new(slash_x - 8.0, hdr_rect.bottom()),
                    ];
                    p.add(egui::Shape::convex_polygon(stripe, Color32::WHITE, Stroke::NONE));
                    let star_c = Pos2::new(hdr_rect.right() - 52.0, hdr_rect.center().y);
                    p.add(egui::Shape::convex_polygon(star_pts(star_c.x, star_c.y, 8.0, 3.3), Color32::WHITE, Stroke::NONE));
                    p.add(egui::Shape::convex_polygon(star_pts(star_c.x, star_c.y, 5.0, 2.0), st.accent, Stroke::NONE));
                    p.text(
                        Pos2::new(hdr_rect.left() + 16.0, hdr_rect.center().y),
                        Align2::LEFT_CENTER,
                        title_str.to_uppercase(),
                        FontId::proportional(14.5),
                        Color32::WHITE,
                    );
                    p.hline(hdr_rect.left()..=hdr_rect.right(), hdr_rect.bottom() - 1.0, Stroke::new(2.0, Color32::WHITE));
                }
                "xp-luna" => {
                    p.rect_filled(hdr_rect, top_r, Color32::from_rgb(0x16, 0x52, 0xc2));
                    let hi = Rect::from_min_max(hdr_rect.min, Pos2::new(hdr_rect.right(), hdr_rect.top() + hdr_h * 0.45));
                    p.rect_filled(hi, top_r, Color32::from_rgba_unmultiplied(110, 175, 255, 72));
                    let lo = Rect::from_min_max(Pos2::new(hdr_rect.left(), hdr_rect.bottom() - 6.0), hdr_rect.max);
                    p.rect_filled(lo, 0, Color32::from_rgba_unmultiplied(0, 20, 90, 68));
                    p.text(
                        Pos2::new(hdr_rect.left() + 14.0, hdr_rect.center().y),
                        Align2::LEFT_CENTER,
                        &title_str,
                        FontId::proportional(13.5),
                        Color32::WHITE,
                    );
                }
                "macos" => {
                    p.rect_filled(hdr_rect, top_r, st.header_bg);
                    p.text(
                        Pos2::new(hdr_rect.left() + 18.0, hdr_rect.center().y),
                        Align2::LEFT_CENTER,
                        &title_str,
                        FontId::proportional(13.5),
                        st.text,
                    );
                    p.hline(hdr_rect.left()..=hdr_rect.right(), hdr_rect.bottom() - 0.5, Stroke::new(1.0, st.border.gamma_multiply(0.55)));
                }
                _ => {
                    p.rect_filled(hdr_rect, 0, st.header_bg);
                    p.hline(hdr_rect.left()..=hdr_rect.right(), hdr_rect.top() + 1.0, Stroke::new(2.0, tone_color(st, tone)));
                    p.text(
                        Pos2::new(hdr_rect.left() + 16.0, hdr_rect.center().y + 1.0),
                        Align2::LEFT_CENTER,
                        &title_str,
                        FontId::proportional(13.5),
                        st.text,
                    );
                    p.hline(hdr_rect.left()..=hdr_rect.right(), hdr_rect.bottom() - 0.5, Stroke::new(1.0, st.border.gamma_multiply(0.55)));
                }
            }
        }

        let close_size = if st.skin == "xp-luna" { Vec2::splat(22.0) } else { Vec2::new(34.0, hdr_h - 4.0) };
        let close_rect = Rect::from_min_size(
            Pos2::new(
                hdr_rect.right() - close_size.x - if st.skin == "xp-luna" { 6.0 } else { 2.0 },
                hdr_rect.center().y - close_size.y / 2.0,
            ),
            close_size,
        );
        let close_resp = ui.interact(close_rect, win_id.with("close_x"), Sense::click());
        let x_hovered = close_resp.hovered();
        let p = ui.painter();
        if st.skin == "xp-luna" {
            p.rect_filled(
                close_rect,
                3,
                if x_hovered { Color32::from_rgb(0xe8, 0x48, 0x35) } else { Color32::from_rgb(0xc8, 0x3a, 0x26) },
            );
            p.rect_stroke(close_rect, 3, Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Inside);
        } else if st.skin == "phantom" {
            p.rect_filled(close_rect, 0, if x_hovered { st.accent } else { Color32::from_rgb(0x18, 0x18, 0x1d) });
            p.rect_stroke(close_rect, 0, Stroke::new(1.5, Color32::WHITE), egui::StrokeKind::Inside);
        } else if x_hovered {
            p.rect_filled(close_rect, if st.skin == "macos" { 6 } else { 0 }, Color32::from_rgb(0xe8, 0x11, 0x23));
        }
        let x_fg = if st.skin == "xp-luna" || st.skin == "phantom" || x_hovered {
            Color32::WHITE
        } else {
            st.muted
        };
        let xc = close_rect.center();
        let xs = 4.6;
        p.line_segment([Pos2::new(xc.x - xs, xc.y - xs), Pos2::new(xc.x + xs, xc.y + xs)], Stroke::new(1.6, x_fg));
        p.line_segment([Pos2::new(xc.x + xs, xc.y - xs), Pos2::new(xc.x - xs, xc.y + xs)], Stroke::new(1.6, x_fg));
        if close_resp.clicked() {
            closed_via_x = true;
        }

        contents(ui);
    });

    closed_via_x
}

/// Consistent desktop dialog container; never executes the confirmed action.
pub fn show_dialog(
    context: &egui::Context,
    title: impl Into<egui::WidgetText>,
    resizable: bool,
    default_width: Option<f32>,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let available = context.content_rect().width();
    let mut window = egui::Window::new(title)
        .collapsible(false)
        .resizable(resizable)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .max_width((available - 20.0).max(180.0));
    if let Some(width) = default_width {
        window = window.default_width(width.min((available - 20.0).max(180.0)));
    }
    window.show(context, contents);
}

pub fn small_error(ui: &mut egui::Ui, message: impl Into<String>) {
    ui.colored_label(Color32::from_rgb(170, 48, 43), message.into());
}

/// Draw a compact horizontal volume usage bar along the bottom edge of `rect`.
pub fn paint_volume_usage_bar(painter: &egui::Painter, rect: Rect, used_ratio: f32, theme: &Theme) {
    let left = rect.left() + 6.0;
    let right = rect.right() - 6.0;
    if right <= left {
        return;
    }
    let bottom = rect.bottom() - 2.0;
    let top = bottom - 3.0;
    let track = Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, bottom));
    painter.rect_filled(track, 1.5, theme.palette.border().gamma_multiply(0.55));

    let ratio = if used_ratio.is_finite() {
        used_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fill_width = track.width() * ratio;
    if fill_width > 0.0 {
        let color = if ratio >= 0.90 {
            Color32::from_rgb(208, 66, 62)
        } else if ratio >= 0.78 {
            Color32::from_rgb(218, 146, 36)
        } else {
            theme.palette.accent()
        };
        let fill = Rect::from_min_size(track.min, Vec2::new(fill_width, track.height()));
        painter.rect_filled(fill, 1.5, color);
    }
}

#[cfg(test)]
mod luna_tests {
    use super::*;

    #[test]
    fn locations_is_initially_collapsed_but_places_remains_expanded() {
        assert!(!sidebar_default_open(SidebarSection::Volumes));
        assert!(sidebar_default_open(SidebarSection::Places));
        assert!(sidebar_default_open(SidebarSection::Favorites));
        assert!(sidebar_default_open(SidebarSection::Tasks));
    }

    #[test]
    fn luna_task_panes_have_distinct_labels() {
        assert_eq!(
            luna_section_title(SidebarSection::Tasks),
            "File and Folder Tasks"
        );
        assert_eq!(luna_section_title(SidebarSection::Places), "Other Places");
        assert_eq!(luna_section_title(SidebarSection::Favorites), "Details");
        assert_eq!(
            luna_section_title(SidebarSection::Volumes),
            "Devices and Drives"
        );
    }

    #[test]
    fn luna_search_folders_and_advanced_tools_have_independent_state() {
        let context = egui::Context::default();
        for panel in [
            LunaPanel::Search,
            LunaPanel::FolderTree,
            LunaPanel::Advanced,
        ] {
            assert!(!luna_panel_open(&context, panel));
        }
        luna_toggle_panel(&context, LunaPanel::FolderTree);
        assert!(luna_panel_open(&context, LunaPanel::FolderTree));
        assert!(!luna_panel_open(&context, LunaPanel::Search));
        assert!(!luna_panel_open(&context, LunaPanel::Advanced));
        luna_toggle_panel(&context, LunaPanel::FolderTree);
        assert!(!luna_panel_open(&context, LunaPanel::FolderTree));
    }

    #[test]
    fn rice_dialog_renders_across_all_four_rices() {
        for id in ["win10", "macos", "xp-luna", "phantom"] {
            let theme = Theme::builtin(id).expect("builtin theme");
            let ctx = egui::Context::default();
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 720.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ctx| {
                let _ = show_rice_dialog(
                    ctx,
                    &theme,
                    "test_rice_dialog",
                    "Move to Trash?",
                    DialogTone::Warning,
                    false,
                    Some(460.0),
                    |ui| {
                        dialog_body(ui, &theme, |ui| {
                            dialog_hero(
                                ui,
                                &theme,
                                DialogIcon::Trash,
                                DialogTone::Warning,
                                "Move 1 selected item(s) to Trash?",
                                "The items can usually be restored from your desktop Trash.",
                            );
                            dialog_inset_card(ui, &theme, |ui| {
                                ui.label("döner.png");
                            });
                        });
                        dialog_footer(ui, &theme, |ui| {
                            let _ = danger_button(ui, &theme, "Move to Trash", true);
                            let _ = secondary_button(ui, &theme, "Cancel", true);
                        });
                    },
                );
            });
            out.textures_delta.clear();
        }
    }
}
