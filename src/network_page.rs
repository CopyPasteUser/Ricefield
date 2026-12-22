//! The Network folder shown in the main pane for the released rices
//! (Win10 ribbon, XP Luna and Meridian/Finder) instead of a floating
//! "Discover network computers" window. Only presentation lives here; the
//! hosts come from `discovery::discover`, and opening one uses the existing
//! GVfs remote navigation.

use crate::discovery::NetworkHost;
use crate::theme::ShellKind;
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, StrokeKind, Vec2};

/// How the Network page is laid out for one shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageStyle {
    /// Large page title (Finder) or `None` when the address bar already says it.
    pub title: Option<&'static str>,
    /// Group heading above the computers; `{n}` is replaced by the count.
    pub group: &'static str,
    /// Win10 and XP draw a rule after or under the group heading.
    pub rule: Rule,
    /// Tile size in logical pixels.
    pub tile: Vec2,
    /// Opening needs a double click (Win10, XP); Finder opens on double
    /// click as well but selects on single click like the others.
    pub label_below: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// Win10: thin line continuing to the right of "Computer (n)".
    Trailing,
    /// XP: coloured underline below the heading.
    Under,
    None,
}

pub fn style(kind: ShellKind) -> Option<PageStyle> {
    match kind {
        ShellKind::Ribbon => Some(PageStyle {
            title: None,
            group: "Computer ({n})",
            rule: Rule::Trailing,
            tile: Vec2::new(96.0, 92.0),
            label_below: true,
        }),
        ShellKind::Luna => Some(PageStyle {
            title: None,
            group: "Local Network",
            rule: Rule::Under,
            tile: Vec2::new(200.0, 52.0),
            label_below: false,
        }),
        ShellKind::Finder | ShellKind::Aqua => Some(PageStyle {
            title: Some("Network"),
            group: "",
            rule: Rule::None,
            tile: Vec2::new(104.0, 96.0),
            label_below: true,
        }),
        _ => None,
    }
}

pub fn group_heading(template: &str, count: usize) -> String {
    template.replace("{n}", &count.to_string())
}

/// What the user asked for on the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageAction {
    Open(String),
    OpenInNewTab(String),
    SignIn(String),
    Rescan,
}

pub struct PageState<'a> {
    pub hosts: &'a [NetworkHost],
    pub busy: bool,
    pub error: Option<&'a str>,
}

/// Draw the page; returns the action the user took this frame, if any.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    style: &PageStyle,
    state: &PageState<'_>,
    text: Color32,
    accent: Color32,
    selection: Color32,
    border: Color32,
    tr: impl Fn(&'static str) -> String,
) -> Option<PageAction> {
    let mut action = None;
    if let Some(title) = style.title {
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(tr(title))
                .size(20.0)
                .strong()
                .color(text),
        );
        ui.add_space(8.0);
    }
    ui.horizontal(|ui| {
        if !style.group.is_empty() {
            let heading = group_heading(&tr(style.group), state.hosts.len());
            let color = if style.rule == Rule::Under {
                accent
            } else {
                text
            };
            let response = ui.label(egui::RichText::new(heading).strong().color(color));
            if style.rule == Rule::Trailing {
                let y = response.rect.center().y;
                let x0 = response.rect.right() + 8.0;
                let x1 = ui.max_rect().right() - 90.0;
                if x1 > x0 {
                    ui.painter().line_segment(
                        [Pos2::new(x0, y), Pos2::new(x1, y)],
                        Stroke::new(1.0, border),
                    );
                }
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(!state.busy, egui::Button::new(tr("Refresh")))
                .clicked()
            {
                action = Some(PageAction::Rescan);
            }
            if state.busy {
                ui.spinner();
            }
        });
    });
    if style.rule == Rule::Under {
        let rect = ui.available_rect_before_wrap();
        let y = rect.top();
        ui.painter().line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.left() + 260.0, y)],
            Stroke::new(1.0, accent),
        );
    }
    ui.add_space(8.0);
    if let Some(error) = state.error {
        ui.colored_label(Color32::from_rgb(200, 40, 40), error);
    } else if state.busy && state.hosts.is_empty() {
        ui.label(egui::RichText::new(tr("Looking for network shares…")).color(text));
    } else if state.hosts.is_empty() {
        ui.label(
            egui::RichText::new(tr(
                "No NAS was advertised. You can still connect using its address.",
            ))
            .color(text),
        );
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for host in state.hosts {
                let (rect, response) = ui.allocate_exact_size(style.tile, egui::Sense::click());
                let response = response.on_hover_text(&host.uri);
                if response.clicked() {
                    response.request_focus();
                }
                let lit = response.has_focus() || response.hovered();
                if lit {
                    let fill = if response.has_focus() {
                        selection
                    } else {
                        selection.gamma_multiply(0.45)
                    };
                    ui.painter().rect_filled(rect, 3.0, fill);
                }
                paint_tile(ui, style, rect, &host.label, text, border);
                let keyboard_open =
                    response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if response.double_clicked() || keyboard_open {
                    action = Some(PageAction::Open(host.uri.clone()));
                }
                response.context_menu(|ui| {
                    if ui.button(tr("Open")).clicked() {
                        action = Some(PageAction::Open(host.uri.clone()));
                        ui.close();
                    }
                    if ui.button(tr("Open in new tab")).clicked() {
                        action = Some(PageAction::OpenInNewTab(host.uri.clone()));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(tr("Sign in")).clicked() {
                        action = Some(PageAction::SignIn(host.uri.clone()));
                        ui.close();
                    }
                });
            }
        });
    });
    action
}

fn paint_tile(
    ui: &egui::Ui,
    style: &PageStyle,
    rect: Rect,
    label: &str,
    text: Color32,
    border: Color32,
) {
    let painter = ui.painter();
    let icon = if style.label_below { 44.0 } else { 34.0 };
    let icon_rect = if style.label_below {
        Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + 6.0 + icon / 2.0),
            Vec2::splat(icon),
        )
    } else {
        Rect::from_center_size(
            Pos2::new(rect.left() + 8.0 + icon / 2.0, rect.center().y),
            Vec2::splat(icon),
        )
    };
    paint_computer(painter, icon_rect, border);
    let font = egui::FontId::proportional(12.0);
    if style.label_below {
        let galley = painter.layout(label.to_owned(), font, text, rect.width() - 6.0);
        let pos = Pos2::new(
            rect.center().x - galley.size().x / 2.0,
            icon_rect.bottom() + 4.0,
        );
        painter.galley(pos, galley, text);
    } else {
        let galley = painter.layout(label.to_owned(), font, text, rect.width() - icon - 20.0);
        let pos = Pos2::new(
            icon_rect.right() + 8.0,
            rect.center().y - galley.size().y / 2.0,
        );
        painter.galley(pos, galley, text);
    }
}

/// A simple original computer glyph: monitor, screen and stand.
fn paint_computer(painter: &egui::Painter, rect: Rect, border: Color32) {
    let w = rect.width();
    let screen = Rect::from_min_size(
        Pos2::new(rect.left() + w * 0.08, rect.top() + w * 0.1),
        Vec2::new(w * 0.84, w * 0.58),
    );
    painter.rect_filled(screen, 2.0, Color32::from_rgb(60, 66, 78));
    painter.rect_filled(
        screen.shrink(w * 0.05),
        1.0,
        Color32::from_rgb(70, 140, 220),
    );
    painter.rect_stroke(screen, 2.0, Stroke::new(1.0, border), StrokeKind::Inside);
    let neck = Rect::from_min_size(
        Pos2::new(rect.center().x - w * 0.06, screen.bottom()),
        Vec2::new(w * 0.12, w * 0.12),
    );
    painter.rect_filled(neck, 0.0, Color32::from_rgb(120, 124, 132));
    let foot = Rect::from_min_size(
        Pos2::new(rect.center().x - w * 0.25, neck.bottom()),
        Vec2::new(w * 0.5, w * 0.06),
    );
    painter.rect_filled(foot, 1.5, Color32::from_rgb(120, 124, 132));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_rices_get_an_in_pane_network_page_others_keep_the_window() {
        assert!(style(ShellKind::Ribbon).is_some());
        assert!(style(ShellKind::Luna).is_some());
        assert!(style(ShellKind::Finder).is_some());
        assert!(style(ShellKind::Classic).is_none());
        assert!(style(ShellKind::Modern).is_none());
    }

    #[test]
    fn each_rice_has_its_own_layout() {
        let ten = style(ShellKind::Ribbon).unwrap();
        assert_eq!(group_heading(ten.group, 3), "Computer (3)");
        assert_eq!(ten.rule, Rule::Trailing);
        assert!(ten.title.is_none());
        let xp = style(ShellKind::Luna).unwrap();
        assert_eq!(group_heading(xp.group, 3), "Local Network");
        assert_eq!(xp.rule, Rule::Under);
        assert!(!xp.label_below, "XP tiles put the name beside the icon");
        let mac = style(ShellKind::Finder).unwrap();
        assert_eq!(mac.title, Some("Network"));
        assert_eq!(mac.rule, Rule::None);
    }

    #[test]
    fn the_page_offers_open_new_tab_and_rescan_without_panicking() {
        let hosts = vec![
            NetworkHost {
                label: "nas".into(),
                uri: "smb://nas/".into(),
                source: "avahi",
            },
            NetworkHost {
                label: "printer-pc with a long name".into(),
                uri: "smb://pc/".into(),
                source: "gio",
            },
        ];
        for kind in [ShellKind::Ribbon, ShellKind::Luna, ShellKind::Finder] {
            let page = style(kind).unwrap();
            let context = egui::Context::default();
            let mut output = context.run_ui(egui::RawInput::default(), |ui| {
                let state = PageState {
                    hosts: &hosts,
                    busy: false,
                    error: None,
                };
                let action = show(
                    ui,
                    &page,
                    &state,
                    Color32::BLACK,
                    Color32::BLUE,
                    Color32::LIGHT_BLUE,
                    Color32::GRAY,
                    |s| s.to_owned(),
                );
                assert_eq!(action, None);
            });
            output.textures_delta.clear();
        }
    }
}
