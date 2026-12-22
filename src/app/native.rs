//! Native shells: RiceField drawn like the file manager of the active rice.
//!
//! The three shells (Windows 10, Windows XP, macOS Big Sur) only arrange and
//! paint. Every click ends in the same commands the generic shell uses, so file
//! safety, undo and recovery do not depend on the look.

use super::*;
use crate::shell_art;
use egui::{
    Align, FontFamily, FontId, Layout as UiLayout, Painter, Popup, Response, Sense, Stroke,
    StrokeKind, Ui, ViewportCommand,
    containers::menu::SubMenu,
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

mod computer;
mod luna;
mod mac;
pub(super) mod menus;
pub(crate) mod phantom;
mod ten;

/// Location of the drive overview. It is no directory: nothing scans, watches
/// or writes to it.
pub(super) const COMPUTER: &str = "computer:///";

pub(super) fn is_computer(path: &Path) -> bool {
    path == Path::new(COMPUTER)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Skin {
    Ten,
    Luna,
    Mac,
    Phantom,
}

impl Skin {
    /// Only the bundled themes and RiceBowl profiles have a native shell. A
    /// theme edited by the user keeps the fully adjustable generic shell.
    pub(crate) fn of(theme: &Theme) -> Option<Self> {
        if !theme.native {
            return None;
        }
        match theme.id.as_str() {
            "win10" => Some(Self::Ten),
            "xp-luna" => Some(Self::Luna),
            "macos" => Some(Self::Mac),
            "phantom" => Some(Self::Phantom),
            _ => None,
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Ten => "win10",
            Self::Luna => "xp-luna",
            Self::Mac => "macos",
            Self::Phantom => "phantom",
        }
    }

    /// The view each original opens with.
    pub(super) fn first_view(self) -> &'static str {
        match self {
            Self::Ten => "list",
            Self::Luna => "tiles",
            Self::Mac | Self::Phantom => "grid",
        }
    }

    fn art(self) -> &'static str {
        match self {
            Self::Ten => "ten",
            Self::Luna => "luna",
            Self::Mac => "mac",
            // Phantom paints its own pictures; the Windows 10 set is only the
            // fallback for the few menus that still ask for a picture.
            Self::Phantom => "ten",
        }
    }

    fn font_size(self) -> f32 {
        match self {
            Self::Ten => 12.0,
            Self::Luna => 11.5,
            Self::Mac => 13.0,
            Self::Phantom => 12.5,
        }
    }

    fn computer_name(self) -> &'static str {
        match self {
            Self::Ten => i18n::tr("This PC"),
            Self::Luna => i18n::tr("My Computer"),
            Self::Mac | Self::Phantom => i18n::tr("Computer"),
        }
    }
}

/// Parts of a native shell that live as long as the window.
pub(super) struct State {
    pub(super) skin: Option<Skin>,
    ribbon_overlay: bool,
    closed_nodes: BTreeSet<&'static str>,
    folders_pane: bool,
    search_open: bool,
    status_bar: bool,
    toolbox: bool,
    page_selected: Option<PathBuf>,
    crumb_list: Option<(PathBuf, Vec<(String, PathBuf)>)>,
    rename_when_listed: Option<PathBuf>,
    phantom_active: Option<phantom::ActiveRow>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            skin: None,
            ribbon_overlay: false,
            closed_nodes: BTreeSet::new(),
            folders_pane: false,
            search_open: false,
            status_bar: true,
            toolbox: false,
            page_selected: None,
            crumb_list: None,
            rename_when_listed: None,
            phantom_active: None,
        }
    }
}

/// Colours of one native shell for the current light/dark state.
#[derive(Clone)]
pub(crate) struct Look {
    skin: Skin,
    dark: bool,
    accent: Color32,
    text: Color32,
    muted: Color32,
    /// File area.
    content: Color32,
    /// Toolbars.
    chrome: Color32,
    line: Color32,
    hover: Color32,
    select: Color32,
    select_line: Color32,
    select_text: Color32,
    menu: Color32,
    menu_line: Color32,
    menu_hover: Color32,
    menu_hover_text: Color32,
    size: f32,
}

pub(crate) const PH_BLACK: Color32 = rgb(0x0a0a0c);
pub(crate) const PH_CARD: Color32 = rgb(0x141418);
pub(crate) const PH_RED: Color32 = rgb(0xd90416);
pub(crate) const PH_RED_HOVER: Color32 = rgb(0xff1f33);
pub(crate) const PH_MUTED_ON_BLACK: Color32 = rgb(0xb8b8c0);
pub(crate) const PH_MUTED_ON_WHITE: Color32 = rgb(0x4a4a52);

const fn rgb(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

impl Look {
    pub(crate) fn new(skin: Skin, theme: &Theme) -> Self {
        let dark = theme.is_dark() && skin != Skin::Luna;
        let accent = theme.palette.accent();
        let size = skin.font_size();
        match (skin, dark) {
            (Skin::Ten, false) => Self {
                skin,
                dark,
                accent,
                text: rgb(0x000000),
                muted: rgb(0x6d6d6d),
                content: Color32::WHITE,
                chrome: rgb(0xf5f6f7),
                line: rgb(0xdadbdc),
                hover: rgb(0xe5f3ff),
                select: rgb(0xcce8ff),
                select_line: rgb(0x99d1ff),
                select_text: rgb(0x000000),
                menu: rgb(0xf2f2f2),
                menu_line: rgb(0xcccccc),
                menu_hover: rgb(0x91c9f7),
                menu_hover_text: rgb(0x000000),
                size,
            },
            (Skin::Ten, true) => Self {
                skin,
                dark,
                accent,
                text: Color32::WHITE,
                muted: rgb(0xa5a5a5),
                content: rgb(0x191919),
                chrome: rgb(0x202020),
                line: rgb(0x3d3d3d),
                hover: rgb(0x4d4d4d),
                select: rgb(0x777777),
                select_line: rgb(0x777777),
                select_text: Color32::WHITE,
                menu: rgb(0x2b2b2b),
                menu_line: rgb(0x606060),
                menu_hover: rgb(0x414141),
                menu_hover_text: Color32::WHITE,
                size,
            },
            (Skin::Luna, _) => Self {
                skin,
                dark: false,
                accent: rgb(0x316ac5),
                text: rgb(0x000000),
                muted: rgb(0x7d7b6e),
                content: Color32::WHITE,
                chrome: rgb(0xece9d8),
                line: rgb(0xaca899),
                hover: Color32::TRANSPARENT,
                select: rgb(0x316ac5),
                select_line: rgb(0x316ac5),
                select_text: Color32::WHITE,
                menu: Color32::WHITE,
                menu_line: rgb(0xaca899),
                menu_hover: rgb(0x316ac5),
                menu_hover_text: Color32::WHITE,
                size,
            },
            (Skin::Mac, false) => Self {
                skin,
                dark,
                accent,
                text: rgb(0x262626),
                muted: rgb(0x7f7f7f),
                content: Color32::WHITE,
                chrome: rgb(0xfafafa),
                line: rgb(0xdcdcdc),
                hover: Color32::TRANSPARENT,
                select: accent,
                select_line: accent,
                select_text: Color32::WHITE,
                menu: rgb(0xf3f3f3),
                menu_line: rgb(0xd2d2d2),
                menu_hover: accent,
                menu_hover_text: Color32::WHITE,
                size,
            },
            // Noir comic: the file area stays bright white for both schemes and
            // the chrome stays black, so light and dark share one look.
            (Skin::Phantom, _) => Self {
                skin,
                dark: false,
                accent: PH_RED,
                text: PH_BLACK,
                muted: PH_MUTED_ON_WHITE,
                content: Color32::WHITE,
                chrome: PH_BLACK,
                line: Color32::WHITE,
                hover: PH_RED_HOVER,
                select: PH_RED,
                select_line: Color32::WHITE,
                select_text: Color32::WHITE,
                menu: PH_BLACK,
                menu_line: Color32::WHITE,
                menu_hover: PH_RED,
                menu_hover_text: Color32::WHITE,
                size,
            },
            (Skin::Mac, true) => Self {
                skin,
                dark,
                accent,
                text: rgb(0xe6e6e6),
                muted: rgb(0x9a9a9d),
                content: rgb(0x1e1e1e),
                chrome: rgb(0x2d2d2f),
                line: rgb(0x101012),
                hover: Color32::TRANSPARENT,
                select: accent,
                select_line: accent,
                select_text: Color32::WHITE,
                menu: rgb(0x2c2c2e),
                menu_line: rgb(0x48484a),
                menu_hover: accent,
                menu_hover_text: Color32::WHITE,
                size,
            },
        }
    }

    fn font(&self) -> FontId {
        FontId::proportional(self.size)
    }

    fn bold(&self) -> FontId {
        FontId::new(self.size, bold_family())
    }

    fn sized(&self, size: f32) -> FontId {
        FontId::proportional(size)
    }

    fn bold_sized(&self, size: f32) -> FontId {
        FontId::new(size, bold_family())
    }

    fn picture(&self, name: &str) -> String {
        format!("{}/{name}", self.skin.art())
    }
}

pub(crate) fn bold_family() -> FontFamily {
    FontFamily::Name("shell-bold".into())
}

/// Free fonts with the proportions of each original, best match first.
fn font_files(skin: Option<Skin>) -> (&'static [&'static str], &'static [&'static str]) {
    match skin {
        Some(Skin::Ten) => (
            &[
                "/usr/share/fonts/truetype/selawik/selawk.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/truetype/open-sans/OpenSans-Regular.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/selawik/selawkb.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
                "/usr/share/fonts/truetype/open-sans/OpenSans-Bold.ttf",
            ],
        ),
        Some(Skin::Luna) => (
            &[
                "/usr/share/wine/fonts/tahoma.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansCondensed.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            ],
            &[
                "/usr/share/wine/fonts/tahomabd.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansCondensed-Bold.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            ],
        ),
        Some(Skin::Mac) => (
            &[
                "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
                "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            ],
            &[
                "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
                "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            ],
        ),
        Some(Skin::Phantom) => (
            &[
                "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
                "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/ricebowl-phantom/Anton-Regular.ttf",
                "/usr/lib/ricebowl-wayland/assets/fonts/phantom/Anton-Regular.ttf",
                "/usr/share/fonts/opentype/inter/Inter-ExtraBold.otf",
                "/usr/share/fonts/truetype/inter/Inter-ExtraBold.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            ],
        ),
        None => (&[], &[]),
    }
}

/// Give egui the fonts, text sizes and control colours of the theme. Called by
/// `Theme::apply`, so switching themes always leaves one consistent style.
pub(crate) fn dress(theme: &Theme, context: &egui::Context) {
    let skin = Skin::of(theme);
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts.families.insert(bold_family(), fallback);
    let (regular, bold) = font_files(skin);
    for (key, family, files) in [
        ("shell", FontFamily::Proportional, regular),
        ("shell-bold", bold_family(), bold),
    ] {
        if let Some(bytes) = files.iter().find_map(|file| fs::read(file).ok()) {
            fonts
                .font_data
                .insert(key.to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, key.to_owned());
        }
    }
    context.set_fonts(fonts);

    let plain = egui::Style::default();
    context.all_styles_mut(|style| {
        style.text_styles = plain.text_styles.clone();
        style.spacing = plain.spacing.clone();
    });
    let Some(skin) = skin else { return };
    let look = Look::new(skin, theme);
    context.all_styles_mut(|style| {
        for (kind, font) in &mut style.text_styles {
            font.size = match kind {
                egui::TextStyle::Heading => look.size + 5.0,
                egui::TextStyle::Small => look.size - 1.5,
                _ => look.size,
            };
        }
        style.spacing.item_spacing = vec2(6.0, 5.0);
        style.spacing.button_padding = match skin {
            Skin::Mac => vec2(10.0, 3.0),
            Skin::Phantom => vec2(12.0, 3.0),
            _ => vec2(10.0, 2.0),
        };
        style.spacing.interact_size.y = match skin {
            Skin::Luna => 21.0,
            _ => 22.0,
        };
        style.spacing.menu_margin = match skin {
            Skin::Mac => egui::Margin::same(5),
            _ => egui::Margin::same(2),
        };
        if skin == Skin::Mac {
            style.spacing.scroll = egui::style::ScrollStyle::floating();
            style.spacing.scroll.bar_width = 7.0;
        } else {
            style.spacing.scroll = egui::style::ScrollStyle::solid();
            style.spacing.scroll.bar_width = 12.0;
            style.spacing.scroll.bar_inner_margin = 0.0;
        }
    });

    let mut visuals = if look.dark || skin == Skin::Phantom {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let radius: egui::CornerRadius = match skin {
        Skin::Ten | Skin::Phantom => 0,
        Skin::Luna => 3,
        Skin::Mac => 6,
    }
    .into();
    let (face, face_line, face_hover, hover_line) = match (skin, look.dark) {
        (Skin::Ten, false) => (rgb(0xe1e1e1), rgb(0xadadad), rgb(0xe5f1fb), rgb(0x0078d7)),
        (Skin::Ten, true) => (rgb(0x333333), rgb(0x9b9b9b), rgb(0x454545), Color32::WHITE),
        (Skin::Luna, _) => (rgb(0xf6f5ef), rgb(0x003c74), rgb(0xfdf4dc), rgb(0xe5a01a)),
        (Skin::Mac, false) => (Color32::WHITE, rgb(0xcfcfcf), rgb(0xf4f4f4), rgb(0xbdbdbd)),
        (Skin::Mac, true) => (rgb(0x5e5e60), rgb(0x6b6b6d), rgb(0x6a6a6c), rgb(0x7a7a7c)),
        (Skin::Phantom, _) => (PH_BLACK, Color32::WHITE, PH_RED_HOVER, Color32::WHITE),
    };
    let dialog = match (skin, look.dark) {
        (Skin::Ten, false) => Color32::WHITE,
        (Skin::Ten, true) => rgb(0x2b2b2b),
        (Skin::Luna, _) => look.chrome,
        (Skin::Mac, false) => rgb(0xececec),
        (Skin::Mac, true) => rgb(0x2a2a2c),
        (Skin::Phantom, _) => PH_CARD,
    };
    // Phantom: black panels and obsidian dialogs under white text; only the
    // file area is white and sets its own text colour.
    visuals.override_text_color = (skin != Skin::Phantom).then_some(look.text);
    visuals.panel_fill = if skin == Skin::Phantom {
        PH_BLACK
    } else {
        look.content
    };
    visuals.window_fill = dialog;
    visuals.window_stroke = Stroke::new(
        1.0,
        if skin == Skin::Luna {
            rgb(0x0831d9)
        } else {
            look.menu_line
        },
    );
    if skin == Skin::Phantom {
        visuals.window_stroke = Stroke::new(2.0, Color32::WHITE);
    }
    visuals.window_corner_radius = match skin {
        Skin::Ten | Skin::Phantom => 0,
        Skin::Luna => 5,
        Skin::Mac => 10,
    }
    .into();
    visuals.menu_corner_radius = match skin {
        Skin::Mac => 6,
        _ => 0,
    }
    .into();
    visuals.popup_shadow = egui::Shadow {
        offset: match skin {
            Skin::Mac => [0, 4],
            Skin::Phantom => [4, 4],
            _ => [3, 3],
        },
        blur: match skin {
            Skin::Mac => 14,
            Skin::Phantom => 0,
            _ => 4,
        },
        spread: 0,
        color: Color32::from_black_alpha(if skin == Skin::Mac { 70 } else { 60 }),
    };
    visuals.extreme_bg_color = match (skin, look.dark) {
        (Skin::Ten, true) => rgb(0x191919),
        (Skin::Mac, true) => rgb(0x1e1e1e),
        (Skin::Phantom, _) => PH_BLACK,
        _ => Color32::WHITE,
    };
    visuals.selection.bg_fill = if skin == Skin::Phantom {
        PH_RED
    } else if skin == Skin::Ten && !look.dark {
        rgb(0x99c9ef)
    } else if skin == Skin::Mac {
        look.accent.gamma_multiply(0.45)
    } else if skin == Skin::Luna {
        rgb(0xa9c3ee)
    } else {
        rgb(0x2a5f94)
    };
    visuals.selection.stroke = Stroke::new(
        1.0,
        if skin == Skin::Phantom {
            Color32::WHITE
        } else {
            look.accent
        },
    );
    visuals.hyperlink_color = if skin == Skin::Phantom {
        PH_RED_HOVER
    } else {
        look.accent
    };
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = dialog;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, look.line);
    widgets.noninteractive.fg_stroke = Stroke::new(
        1.0,
        if skin == Skin::Phantom {
            Color32::WHITE
        } else {
            look.text
        },
    );
    for (state, fill, line) in [
        (&mut widgets.inactive, face, face_line),
        (&mut widgets.hovered, face_hover, hover_line),
        (&mut widgets.active, face_hover, hover_line),
        (&mut widgets.open, face_hover, hover_line),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(if skin == Skin::Phantom { 2.0 } else { 1.0 }, line);
        state.fg_stroke = Stroke::new(
            1.0,
            if skin == Skin::Phantom {
                Color32::WHITE
            } else {
                look.text
            },
        );
        state.expansion = 0.0;
        state.corner_radius = radius;
    }
    widgets.noninteractive.corner_radius = radius;
    // The scroll bar uses the plain fills, buttons the weak ones.
    let bar = match (skin, look.dark) {
        (Skin::Ten, false) => (rgb(0xcdcdcd), rgb(0xa6a6a6)),
        (Skin::Ten, true) => (rgb(0x4d4d4d), rgb(0x7a7a7a)),
        (Skin::Luna, _) => (rgb(0xbdd0fb), rgb(0xa0bbf8)),
        (Skin::Mac, false) => (rgb(0xb9b9b9), rgb(0x8d8d8d)),
        (Skin::Mac, true) => (rgb(0x6c6c6e), rgb(0x8d8d90)),
        // Also the ground of check boxes: their mark is white, and the bar has
        // to show on the black panels and on the white file area.
        (Skin::Phantom, _) => (rgb(0x5a5a62), PH_RED_HOVER),
    };
    widgets.inactive.bg_fill = bar.0;
    widgets.hovered.bg_fill = bar.1;
    widgets.active.bg_fill = bar.1;
    if skin == Skin::Phantom {
        // Pressed and open controls turn red; hovering is the brighter red.
        for state in [&mut widgets.active, &mut widgets.open] {
            state.bg_fill = PH_RED;
            state.weak_bg_fill = PH_RED;
        }
    }
    context.all_styles_mut(|style| style.visuals = visuals.clone());
}

// --- Painting helpers -----------------------------------------------------

/// One line of text inside `width`, shortened with an ellipsis.
pub(crate) fn text(
    painter: &Painter,
    pos: Pos2,
    align: Align2,
    value: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Rect {
    let mut job = LayoutJob::simple_singleline(value.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(4.0));
    let galley = painter.layout_job(job);
    let rect = align.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

/// Centred text in at most `rows` lines below `top`.
fn caption(
    painter: &Painter,
    top: Pos2,
    value: &str,
    font: FontId,
    color: Color32,
    width: f32,
    rows: usize,
) -> Arc<egui::Galley> {
    let mut job = LayoutJob::simple(value.to_owned(), font, color, width);
    job.halign = Align::Center;
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = !value.contains([' ', '-', '_', '.']);
    let galley = painter.layout_job(job);
    painter.galley(top, Arc::clone(&galley), color);
    galley
}

pub(crate) fn text_width(painter: &Painter, value: &str, font: FontId) -> f32 {
    painter
        .layout_no_wrap(value.to_owned(), font, Color32::BLACK)
        .size()
        .x
}

/// Vertical colour gradient; `stops` are (position 0..1, colour).
fn gradient(painter: &Painter, rect: Rect, stops: &[(f32, Color32)]) {
    let mut mesh = egui::Mesh::default();
    for (at, color) in stops {
        let y = egui::lerp(rect.top()..=rect.bottom(), *at);
        mesh.colored_vertex(pos2(rect.left(), y), *color);
        mesh.colored_vertex(pos2(rect.right(), y), *color);
    }
    for row in 0..stops.len().saturating_sub(1) as u32 {
        let base = row * 2;
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base + 1, base + 2, base + 3);
    }
    painter.add(mesh);
}

/// Colour of a gradient at one position, for shapes drawn row by row.
fn gradient_at(stops: &[(f32, Color32)], at: f32) -> Color32 {
    for pair in stops.windows(2) {
        let ((from, a), (to, b)) = (pair[0], pair[1]);
        if at <= to {
            let t = if to > from {
                (at - from) / (to - from)
            } else {
                1.0
            };
            return a.lerp_to_gamma(b, t.clamp(0.0, 1.0));
        }
    }
    stops.last().map_or(Color32::TRANSPARENT, |stop| stop.1)
}

/// A clickable region with an accessible name. Painting is left to the caller.
pub(crate) fn hot(
    ui: &Ui,
    rect: Rect,
    id: impl egui::AsIdSalt,
    name: &str,
    enabled: bool,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.scope_id().with(id), sense);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name.to_owned()));
    response
}

pub(crate) fn pressed(ui: &Ui, response: &Response) -> bool {
    response.clicked()
        || (response.has_focus()
            && ui.input(|input| input.key_pressed(Key::Enter) || input.key_pressed(Key::Space)))
}

/// One row of a menu. Returns the response; use `menu_item` for plain entries.
struct MenuRow<'a> {
    icon: Option<&'a str>,
    text: &'a str,
    keys: &'a str,
    enabled: bool,
    sub: bool,
    strong: bool,
}

fn menu_row(ui: &mut Ui, look: &Look, row: MenuRow<'_>) -> Response {
    let (height, left, right) = match look.skin {
        Skin::Ten => (22.0, 32.0, 26.0),
        Skin::Luna => (19.0, 22.0, 20.0),
        Skin::Mac => (22.0, 18.0, 16.0),
        Skin::Phantom => (26.0, 24.0, 22.0),
    };
    let font = if row.strong { look.bold() } else { look.font() };
    let keys = i18n::keys(row.keys);
    let row = MenuRow { keys: &keys, ..row };
    let keys_width = if row.keys.is_empty() {
        0.0
    } else {
        text_width(ui.painter(), row.keys, look.font()) + 24.0
    };
    let want = left + text_width(ui.painter(), row.text, font.clone()) + keys_width + right;
    let width = if ui.is_sizing_pass() {
        want
    } else {
        ui.available_width().max(want)
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    let sense = if row.enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, row.enabled, row.text.to_owned())
    });
    let open = row.sub
        && egui::containers::menu::MenuState::from_ui(ui, |state, _| {
            state.open_item == Some(SubMenu::id_from_widget_id(response.id))
        });
    let lit = row.enabled && (response.hovered() || response.has_focus() || open);
    if lit {
        let radius = if look.skin == Skin::Mac { 4.0 } else { 0.0 };
        ui.painter().rect_filled(rect, radius, look.menu_hover);
    }
    // Phantom menus are black: the grey of the light shells would vanish there.
    let muted = if look.skin == Skin::Phantom {
        PH_MUTED_ON_BLACK
    } else {
        look.muted
    };
    let color = if look.skin == Skin::Phantom && !row.enabled {
        rgb(0x8a8a92)
    } else if !row.enabled {
        look.muted.gamma_multiply(0.75)
    } else if lit {
        look.menu_hover_text
    } else if look.skin == Skin::Phantom {
        Color32::WHITE
    } else {
        look.text
    };
    let middle = rect.center().y;
    if let Some(icon) = row
        .icon
        .filter(|icon| look.skin != Skin::Phantom || icon.starts_with("glyph/"))
    {
        let side = if icon.starts_with("glyph/") {
            12.0
        } else {
            16.0
        };
        let tint = if icon.starts_with("glyph/") {
            color
        } else if row.enabled {
            Color32::WHITE
        } else {
            Color32::from_white_alpha(110)
        };
        shell_art::paint(
            ui.painter(),
            icon,
            Rect::from_center_size(pos2(rect.left() + left * 0.5, middle), vec2(side, side)),
            tint,
        );
    }
    text(
        ui.painter(),
        pos2(rect.left() + left, middle),
        Align2::LEFT_CENTER,
        row.text,
        font,
        color,
        width - left,
    );
    if !row.keys.is_empty() {
        text(
            ui.painter(),
            pos2(rect.right() - right, middle),
            Align2::RIGHT_CENTER,
            row.keys,
            look.font(),
            if lit { color } else { muted },
            keys_width,
        );
    }
    if row.sub {
        shell_art::paint(
            ui.painter(),
            "glyph/chevron-right",
            Rect::from_center_size(pos2(rect.right() - 9.0, middle), vec2(9.0, 9.0)),
            color,
        );
    }
    response
}

fn menu_item(
    ui: &mut Ui,
    look: &Look,
    icon: Option<&str>,
    label: &str,
    keys: &str,
    enabled: bool,
) -> bool {
    let response = menu_row(
        ui,
        look,
        MenuRow {
            icon,
            text: label,
            keys,
            enabled,
            sub: false,
            strong: false,
        },
    );
    if response.clicked() {
        ui.close();
        return true;
    }
    false
}

/// A menu entry with a tick when it is on.
pub(crate) fn menu_check(ui: &mut Ui, look: &Look, on: bool, label: &str) -> bool {
    menu_item(ui, look, on.then_some("glyph/check"), label, "", true)
}

fn menu_sub(
    ui: &mut Ui,
    look: &Look,
    icon: Option<&str>,
    label: &str,
    content: impl FnOnce(&mut Ui),
) {
    let response = menu_row(
        ui,
        look,
        MenuRow {
            icon,
            text: label,
            keys: "",
            enabled: true,
            sub: true,
            strong: false,
        },
    );
    SubMenu::new().show(ui, &response, content);
}

fn menu_line(ui: &mut Ui, look: &Look) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let height = if look.skin == Skin::Mac { 11.0 } else { 7.0 };
    let width = if ui.is_sizing_pass() {
        40.0
    } else {
        ui.available_width()
    };
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let inset = match look.skin {
        Skin::Ten => 30.0,
        Skin::Luna => 1.0,
        Skin::Mac => 8.0,
        Skin::Phantom => 6.0,
    };
    ui.painter().hline(
        rect.left() + inset..=rect.right() - if look.skin == Skin::Ten { 4.0 } else { inset },
        rect.center().y.floor() + 0.5,
        Stroke::new(
            if look.skin == Skin::Phantom { 2.0 } else { 1.0 },
            look.menu_line,
        ),
    );
}

/// A menu below a toolbar button, in the colours of the shell.
pub(crate) fn drop_menu(look: &Look, response: &Response, content: impl FnOnce(&mut Ui)) {
    Popup::menu(response)
        .gap(1.0)
        .frame(menu_frame(look))
        .show(content);
}

fn menu_frame(look: &Look) -> egui::Frame {
    egui::Frame::new()
        .fill(look.menu)
        .stroke(Stroke::new(
            if look.skin == Skin::Phantom { 2.0 } else { 1.0 },
            match (look.skin, look.dark) {
                (Skin::Ten, _) => rgb(0xa0a0a0),
                _ => look.menu_line,
            },
        ))
        .corner_radius(if look.skin == Skin::Mac { 6 } else { 0 })
        .inner_margin(match look.skin {
            Skin::Mac => 5,
            _ => 2,
        })
        .shadow(egui::Shadow {
            offset: match look.skin {
                Skin::Mac => [0, 5],
                Skin::Phantom => [4, 4],
                _ => [3, 3],
            },
            blur: match look.skin {
                Skin::Mac => 16,
                Skin::Phantom => 0,
                _ => 4,
            },
            spread: 0,
            color: Color32::from_black_alpha(if look.skin == Skin::Phantom { 160 } else { 70 }),
        })
}

impl Explorer {
    /// Context menu for the file area, whose code does not know `Look`.
    pub(super) fn native_popup(
        &mut self,
        response: &Response,
        skin: Skin,
        content: impl FnOnce(&mut Self, &mut Ui),
    ) {
        let look = self.look(skin);
        context_menu(&look, response, |ui| content(self, ui));
    }

    pub(super) fn native_new_folder(&mut self) {
        if let Some(skin) = self.native_skin() {
            self.create_folder(menus::new_folder_name(skin));
        }
    }
}

fn context_menu(look: &Look, response: &Response, content: impl FnOnce(&mut Ui)) {
    Popup::context_menu(response)
        .frame(menu_frame(look))
        .show(content);
}

// --- Wording of sizes, dates and kinds -------------------------------------

fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mark = if i18n::german() { '.' } else { ',' };
    let mut output = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            output.push(mark);
        }
        output.push(digit);
    }
    output
}

fn decimal(value: f64, places: usize) -> String {
    let number = format!("{value:.places$}");
    if i18n::german() {
        number.replace('.', ",")
    } else {
        number
    }
}

/// "24.5 MB" with three significant digits, as both systems write it.
pub(crate) fn short_size(bytes: u64, skin: Skin) -> String {
    let base = if skin == Skin::Mac { 1000.0 } else { 1024.0 };
    if (bytes as f64) < base {
        return format!("{bytes} {}", if skin == Skin::Mac { "bytes" } else { "B" });
    }
    let mut value = bytes as f64;
    let mut unit = "";
    for next in ["KB", "MB", "GB", "TB", "PB"] {
        value /= base;
        unit = next;
        if value < base {
            break;
        }
    }
    let places = match skin {
        Skin::Mac => usize::from(unit != "KB" && value < 100.0),
        _ if value >= 100.0 => 0,
        _ if value >= 10.0 => 1,
        _ => 2,
    };
    format!("{} {unit}", decimal(value, places))
}

/// The size column: Windows counts whole kilobytes, the Finder does not.
fn column_size(entry: &Entry, skin: Skin) -> String {
    if entry.is_dir {
        return if skin == Skin::Mac {
            "--".into()
        } else {
            String::new()
        };
    }
    match skin {
        Skin::Mac => short_size(entry.size, skin),
        _ => format!("{} KB", grouped(entry.size.div_ceil(1024))),
    }
}

fn local_time(time: SystemTime) -> Option<libc::tm> {
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_secs()
        .try_into()
        .ok()?;
    let mut parts = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: both pointers are valid for the call; localtime_r fills `parts`
    // and returns null on failure.
    unsafe {
        if libc::localtime_r(&seconds, parts.as_mut_ptr()).is_null() {
            return None;
        }
        Some(parts.assume_init())
    }
}

fn clock(parts: &libc::tm) -> String {
    if i18n::german() {
        return format!("{:02}:{:02}", parts.tm_hour, parts.tm_min);
    }
    let hour = match parts.tm_hour % 12 {
        0 => 12,
        hour => hour,
    };
    let half = if parts.tm_hour < 12 { "AM" } else { "PM" };
    format!("{hour}:{:02} {half}", parts.tm_min)
}

pub(crate) fn date(time: Option<SystemTime>, skin: Skin) -> String {
    let Some(parts) = time.and_then(local_time) else {
        return if skin == Skin::Mac {
            "--".into()
        } else {
            String::new()
        };
    };
    let (year, month, day) = (parts.tm_year + 1900, parts.tm_mon + 1, parts.tm_mday);
    let clock = clock(&parts);
    if skin != Skin::Mac {
        return if i18n::german() {
            format!("{day:02}.{month:02}.{year} {clock}")
        } else {
            format!("{month}/{day}/{year} {clock}")
        };
    }
    let day_of = |time: SystemTime| local_time(time).map(|now| (now.tm_year, now.tm_yday));
    let this = Some((parts.tm_year, parts.tm_yday));
    let now = SystemTime::now();
    let joined = |name: &str| format!("{name} {} {clock}", i18n::tr("at"));
    if this == day_of(now) {
        return joined(i18n::tr("Today"));
    }
    if this == day_of(now - Duration::from_secs(86_400)) {
        return joined(i18n::tr("Yesterday"));
    }
    const ENGLISH: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const GERMAN: [&str; 12] = [
        "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.",
        "Dez.",
    ];
    let index = (month - 1).clamp(0, 11) as usize;
    if i18n::german() {
        joined(&format!("{day}. {} {year}", GERMAN[index]))
    } else {
        joined(&format!("{} {day}, {year}", ENGLISH[index]))
    }
}

/// The wording of the "Type"/"Kind" column.
fn type_name(entry: &Entry, skin: Skin) -> String {
    if entry.is_dir {
        return match skin {
            Skin::Mac => i18n::tr("Folder"),
            _ => i18n::tr("File folder"),
        }
        .to_owned();
    }
    let extension = entry
        .path
        .extension()
        .map(|extension| extension.to_string_lossy().to_uppercase())
        .filter(|extension| extension.chars().count() <= 8);
    match (extension, entry.kind()) {
        (Some(extension), "Image") if skin == Skin::Mac => {
            format!("{extension} {}", i18n::tr("image"))
        }
        (Some(extension), "Audio") if skin == Skin::Mac => {
            format!("{extension} {}", i18n::tr("audio"))
        }
        (Some(extension), "Video") if skin == Skin::Mac => {
            format!("{extension} {}", i18n::tr("movie"))
        }
        (Some(extension), "Archive") if skin == Skin::Mac => {
            format!("{extension} {}", i18n::tr("archive"))
        }
        (Some(extension), "PDF") if skin == Skin::Mac => {
            format!("{extension} {}", i18n::tr("document"))
        }
        (Some(extension), _) if extension == "TXT" => i18n::tr("Text Document").to_owned(),
        (Some(extension), _) if i18n::german() => format!("{extension}-Datei"),
        (Some(extension), _) if skin == Skin::Mac => {
            format!("{extension} {}", i18n::tr("document"))
        }
        (Some(extension), _) => format!("{extension} File"),
        (None, _) => match skin {
            Skin::Mac => i18n::tr("Document"),
            _ => i18n::tr("File"),
        }
        .to_owned(),
    }
}

/// Picture of an ordinary file or folder, without the set name.
fn entry_picture(entry: &Entry) -> &'static str {
    if entry.is_dir {
        return "folder";
    }
    file_picture(&entry.name())
}

/// Picture name of a file, from its name alone.
pub(crate) fn file_picture(name: &str) -> &'static str {
    match filesystem::file_kind_from_name(name) {
        "Image" => "image",
        "Audio" => "audio",
        "Video" => "video",
        "Archive" => "archive",
        "Code" => "code",
        "PDF" => "pdf",
        "Spreadsheet" => "sheet",
        "Presentation" => "slides",
        "Document" => {
            let lower = name.to_lowercase();
            if lower.ends_with(".txt") || lower.ends_with(".md") {
                "text"
            } else {
                "writing"
            }
        }
        _ => {
            let lower = name.to_lowercase();
            if [
                ".appimage",
                ".desktop",
                ".exe",
                ".msi",
                ".deb",
                ".rpm",
                ".run",
            ]
            .iter()
            .any(|end| lower.ends_with(end))
            {
                "app"
            } else {
                "file"
            }
        }
    }
}

/// Picture name of a standard place.
fn place_picture(label: &str) -> &'static str {
    match label {
        "Home" => "home",
        "Desktop" => "desktop",
        "Documents" => "documents",
        "Downloads" => "downloads",
        "Pictures" => "pictures",
        "Music" => "music",
        "Videos" => "videos",
        "Filesystem" => "drive",
        _ => "folder",
    }
}

/// "Copy" as a command. The shared German entry is the lower case verb that
/// other dialogs put into sentences.
fn copy_label() -> &'static str {
    if i18n::german() { "Kopieren" } else { "Copy" }
}

// --- Geometry of the file views --------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cells {
    pub(super) columns: usize,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) gap: Vec2,
    pub(super) pad: f32,
    pub(super) header: bool,
}

/// Cell sizes of each original view; the zoom setting scales them.
pub(super) fn cells(skin: Skin, view: &str, zoom: f32, width: f32) -> Cells {
    let (cell, gap, pad) = match (skin, view) {
        (Skin::Ten, "grid") => (vec2(112.0, 138.0) * zoom, vec2(4.0, 4.0), 10.0),
        (Skin::Ten, "tiles") => (vec2(246.0, 56.0), vec2(4.0, 4.0), 10.0),
        (Skin::Ten, "compact") => (vec2(250.0, 22.0), vec2(6.0, 0.0), 10.0),
        (Skin::Luna, "grid") => (vec2(78.0, 70.0) * zoom, vec2(8.0, 6.0), 8.0),
        (Skin::Luna, "tiles") => (vec2(214.0, 58.0), vec2(6.0, 4.0), 12.0),
        (Skin::Luna, "compact") => (vec2(200.0, 18.0), vec2(8.0, 0.0), 4.0),
        (Skin::Mac, "grid" | "tiles") => (vec2(112.0, 114.0) * zoom, vec2(6.0, 10.0), 16.0),
        (Skin::Phantom, "grid") => (vec2(168.0, 154.0) * zoom, vec2(8.0, 8.0), 20.0),
        (Skin::Phantom, "tiles") => (vec2(246.0, 60.0), vec2(6.0, 6.0), 12.0),
        (Skin::Phantom, "compact") => (vec2(230.0, 24.0), vec2(6.0, 2.0), 12.0),
        (Skin::Mac, "compact") => (vec2(230.0, 22.0), vec2(4.0, 1.0), 10.0),
        _ => {
            let height = match skin {
                Skin::Ten => 22.0,
                Skin::Luna => 18.0,
                Skin::Mac => 24.0,
                Skin::Phantom => 26.0,
            };
            let pad = match skin {
                Skin::Ten | Skin::Phantom => 12.0,
                Skin::Luna => 0.0,
                Skin::Mac => 10.0,
            };
            return Cells {
                columns: 1,
                width: (width - pad * 2.0).max(80.0),
                height: (height * zoom).clamp(16.0, 64.0),
                gap: Vec2::ZERO,
                pad,
                header: true,
            };
        }
    };
    let room = (width - pad * 2.0 + gap.x).max(cell.x);
    let columns = ((room / (cell.x + gap.x)).floor() as usize).max(1);
    // The Finder spreads its grid over the window; the other two pack to the left.
    let gap_x = if skin == Skin::Mac && view != "compact" && columns > 1 {
        ((width - pad * 2.0 - cell.x * columns as f32) / (columns - 1) as f32)
            .clamp(gap.x, gap.x + 26.0)
    } else {
        gap.x
    };
    Cells {
        columns,
        width: cell.x,
        height: cell.y,
        gap: vec2(gap_x, gap.y),
        pad,
        header: false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Name,
    Modified,
    Type,
    Size,
}

impl Column {
    fn sort(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Modified => "modified",
            Self::Type => "type",
            Self::Size => "size",
        }
    }

    fn title(self, skin: Skin) -> &'static str {
        match (self, skin) {
            (Self::Name, _) => i18n::tr("Name"),
            (Self::Modified, Skin::Ten | Skin::Phantom) => i18n::tr("Date modified"),
            (Self::Modified, _) => i18n::tr("Date Modified"),
            (Self::Type, Skin::Mac) => i18n::tr("Kind"),
            (Self::Type, _) => i18n::tr("Type"),
            (Self::Size, _) => i18n::tr("Size"),
        }
    }
}

/// Columns with their width, in the order of the original. A narrow window
/// drops the last ones instead of squeezing the name.
fn columns(skin: Skin, width: f32) -> Vec<(Column, f32)> {
    let (rest, smallest, largest): (&[(Column, f32)], f32, f32) = match skin {
        Skin::Ten | Skin::Phantom => (
            &[
                (Column::Modified, 140.0),
                (Column::Type, 128.0),
                (Column::Size, 88.0),
            ],
            180.0,
            320.0,
        ),
        Skin::Luna => (
            &[
                (Column::Size, 74.0),
                (Column::Type, 120.0),
                (Column::Modified, 136.0),
            ],
            150.0,
            260.0,
        ),
        Skin::Mac => (
            &[
                (Column::Modified, 182.0),
                (Column::Size, 80.0),
                (Column::Type, 130.0),
            ],
            180.0,
            f32::INFINITY,
        ),
    };
    let mut kept = rest.len();
    while kept > 0 && rest[..kept].iter().map(|(_, w)| w).sum::<f32>() + smallest > width {
        kept -= 1;
    }
    let used: f32 = rest[..kept].iter().map(|(_, w)| w).sum();
    let mut output = vec![(
        Column::Name,
        (width - used).clamp(smallest.min(width), largest),
    )];
    output.extend_from_slice(&rest[..kept]);
    output
}

// --- Explorer ----------------------------------------------------------------

#[derive(Clone)]
enum Target {
    Local(PathBuf),
    Remote(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowCommand {
    Minimize,
    Maximize,
    Close,
}

/// Invisible resize handles along the window edges.
pub(crate) fn resize_edges(ui: &Ui) -> bool {
    use egui::{CursorIcon, viewport::ResizeDirection as Direction};
    if ui.input(maximized) {
        return false;
    }
    let mut started = false;
    let full = ui.ctx().content_rect();
    let (edge, corner) = (4.0, 10.0);
    let strip = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
    let (l, t, r, b) = (full.left(), full.top(), full.right(), full.bottom());
    for (index, (rect, cursor, direction)) in [
        (
            strip(l, t, r, t + edge),
            CursorIcon::ResizeNorth,
            Direction::North,
        ),
        (
            strip(l, b - edge, r, b),
            CursorIcon::ResizeSouth,
            Direction::South,
        ),
        (
            strip(l, t, l + edge, b),
            CursorIcon::ResizeWest,
            Direction::West,
        ),
        (
            strip(r - edge, t, r, b),
            CursorIcon::ResizeEast,
            Direction::East,
        ),
        (
            strip(l, t, l + corner, t + edge),
            CursorIcon::ResizeNorthWest,
            Direction::NorthWest,
        ),
        (
            strip(r - corner, t, r, t + edge),
            CursorIcon::ResizeNorthEast,
            Direction::NorthEast,
        ),
        (
            strip(l, b - corner, l + corner, b),
            CursorIcon::ResizeSouthWest,
            Direction::SouthWest,
        ),
        (
            strip(r - corner, b - corner, r, b),
            CursorIcon::ResizeSouthEast,
            Direction::SouthEast,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let response = ui.interact(rect, ui.scope_id().with(("edge", index)), Sense::drag());
        if response.hovered() {
            ui.ctx().set_cursor_icon(cursor);
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::BeginResize(direction));
            started = true;
        }
    }
    started
}

impl Explorer {
    pub(super) fn native_skin(&self) -> Option<Skin> {
        Skin::of(&self.theme)
    }

    fn look(&self, skin: Skin) -> Look {
        Look::new(skin, &self.theme)
    }

    /// Follow a theme change: window frame and the view each shell remembers.
    pub(super) fn native_sync(&mut self, context: &egui::Context) {
        let skin = self.native_skin();
        if self.native.skin != skin {
            if self.native.skin.is_some() != skin.is_some() {
                context.send_viewport_cmd(ViewportCommand::Decorations(skin.is_none()));
            }
            self.native.skin = skin;
            self.native.ribbon_overlay = false;
            if let Some(skin) = skin {
                let view = self
                    .config
                    .shell_views
                    .get(skin.id())
                    .cloned()
                    .unwrap_or_else(|| skin.first_view().to_owned());
                self.config.view = view;
            } else {
                if self.config.view == "tiles" {
                    self.config.view = "grid".into();
                }
                for index in 0..self.tabs.len() {
                    if is_computer(&self.tabs[index].path) && self.tabs[index].remote_uri.is_none()
                    {
                        self.tabs[index].visit(Location::Local(config::home()));
                        self.scan(index);
                    }
                }
            }
        }
        if let Some(skin) = skin
            && self.config.shell_views.get(skin.id()) != Some(&self.config.view)
        {
            self.config
                .shell_views
                .insert(skin.id().to_owned(), self.config.view.clone());
            self.dirty_config = true;
        }
        self.name_new_entry();
    }

    pub(super) fn native_shell(&mut self, ui: &mut Ui, skin: Skin) {
        let look = self.look(skin);
        match skin {
            Skin::Ten => self.ten_shell(ui, &look),
            Skin::Luna => self.luna_shell(ui, &look),
            Skin::Mac => self.mac_shell(ui, &look),
            Skin::Phantom => self.phantom_shell(ui, &look),
        }
        self.window_edges(ui);
    }

    // --- Window frame ---

    fn window_command(&mut self, context: &egui::Context, command: WindowCommand) {
        context.send_viewport_cmd(match command {
            WindowCommand::Minimize => ViewportCommand::Minimized(true),
            WindowCommand::Maximize => ViewportCommand::Maximized(!context.input(maximized)),
            WindowCommand::Close => ViewportCommand::Close,
        });
    }

    /// Drag, double-click and window menu of a title area. Call it before the
    /// controls inside the area, so they stay on top.
    fn title_area(&mut self, ui: &mut Ui, look: &Look, rect: Rect, id: &str) {
        let response = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
        if response.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            // The compositor now owns the pointer and swallows the release.
            self.release_primary = true;
        }
        if response.double_clicked() {
            self.window_command(ui.ctx(), WindowCommand::Maximize);
        }
        context_menu(look, &response, |ui| {
            let large = ui.input(maximized);
            for (label, command, enabled) in [
                (i18n::tr("Restore"), WindowCommand::Maximize, large),
                (i18n::tr("Minimize"), WindowCommand::Minimize, true),
                (i18n::tr("Maximize"), WindowCommand::Maximize, !large),
            ] {
                if menu_item(ui, look, None, label, "", enabled) {
                    self.window_command(ui.ctx(), command);
                }
            }
            menu_line(ui, look);
            if menu_item(ui, look, None, i18n::tr("Close"), "Alt+F4", true) {
                self.window_command(ui.ctx(), WindowCommand::Close);
            }
        });
    }

    /// Resize handles of the window; the compositor swallows the release.
    fn window_edges(&mut self, ui: &mut Ui) {
        if resize_edges(ui) {
            self.release_primary = true;
        }
    }

    // --- Small shared controls ---

    /// A flat square button with a one-colour glyph.
    #[allow(clippy::too_many_arguments)]
    fn glyph_button(
        &self,
        ui: &Ui,
        look: &Look,
        rect: Rect,
        glyph: &str,
        side: f32,
        name: &str,
        enabled: bool,
        selected: bool,
    ) -> Response {
        let response = hot(ui, rect, name, name, enabled);
        let hover = match (look.skin, look.dark) {
            (Skin::Mac, false) => Color32::from_black_alpha(14),
            (Skin::Mac, true) => Color32::from_white_alpha(22),
            _ => look.hover,
        };
        let radius = if look.skin == Skin::Mac { 6.0 } else { 0.0 };
        if selected || response.hovered() && enabled {
            ui.painter().rect_filled(rect, radius, hover);
        }
        let ink = if enabled {
            if look.skin == Skin::Mac {
                look.muted.lerp_to_gamma(look.text, 0.35)
            } else {
                look.text.gamma_multiply(0.85)
            }
        } else {
            look.muted.gamma_multiply(0.5)
        };
        shell_art::paint(
            ui.painter(),
            &format!("glyph/{glyph}"),
            Rect::from_center_size(rect.center(), vec2(side, side)),
            ink,
        );
        response.on_hover_text(name)
    }

    /// Text field of the file search, without any frame of its own.
    fn search_edit(&mut self, ui: &mut Ui, look: &Look, rect: Rect, hint: String) -> Response {
        let font = look.font();
        let search = ui.put(
            rect,
            egui::TextEdit::singleline(&mut self.current_mut().query)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::symmetric(4, 0))
                .font(font)
                .text_color(look.text)
                .align(Align2::LEFT_CENTER)
                .hint_text(egui::RichText::new(hint).color(look.muted)),
        );
        if self.focus_search {
            ui.memory_mut(|memory| memory.request_focus(search.id));
            self.focus_search = false;
        }
        if search.changed() {
            self.query_changed();
        }
        search
    }

    /// Editable path; Enter navigates, Escape or leaving it restores the text.
    fn address_edit(&mut self, ui: &mut Ui, look: &Look, rect: Rect) {
        let font = look.font();
        let edit = ui.put(
            rect,
            egui::TextEdit::singleline(&mut self.current_mut().address)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::symmetric(4, 0))
                .font(font)
                .text_color(look.text)
                .align(Align2::LEFT_CENTER),
        );
        if self.focus_address {
            ui.memory_mut(|memory| memory.request_focus(edit.id));
            // Typing replaces the old path, as in all three originals.
            let end = self.current().address.chars().count();
            let mut state =
                egui::text_edit::TextEditState::load(ui.ctx(), edit.id).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(end),
                )));
            state.store(ui.ctx(), edit.id);
            self.focus_address = false;
        }
        if edit.lost_focus() {
            if ui.input(|input| input.key_pressed(Key::Enter)) {
                let address = self.current().address.clone();
                self.navigate_address(address);
            } else {
                let address = self.shown_address();
                self.current_mut().address = address;
            }
            self.breadcrumb_edit_address = false;
        }
    }

    fn shown_address(&self) -> String {
        self.current()
            .remote_uri
            .clone()
            .unwrap_or_else(|| self.current().path.display().to_string())
    }

    /// Navigation, drop target and menu of one place or drive row.
    fn native_place(&mut self, ui: &Ui, look: &Look, response: &Response, path: &Path) {
        if self.drop_targets_active && !is_computer(path) {
            self.drop_areas.push(DropArea {
                tab_id: self.current().id,
                destination: path.to_path_buf(),
                rect: response.rect,
                folder: true,
            });
        }
        if response.middle_clicked() {
            self.new_tab(path.to_path_buf());
        } else if pressed(ui, response) {
            self.navigate(path.to_path_buf());
        }
        context_menu(look, response, |ui| self.place_menu(ui, look, path));
    }

    fn place_menu(&mut self, ui: &mut Ui, look: &Look, path: &Path) {
        if menu_item(ui, look, None, i18n::tr("Open"), "", true) {
            self.navigate(path.to_path_buf());
        }
        if menu_item(ui, look, None, i18n::tr("Open in new window"), "", true) {
            self.spawn_window_for(path.to_path_buf());
        }
        if menu_item(ui, look, None, i18n::tr("Open in new tab"), "", true) {
            self.new_tab(path.to_path_buf());
        }
        if let Some(index) = self.config.bookmarks.iter().position(|kept| kept == path) {
            menu_line(ui, look);
            let label = match look.skin {
                Skin::Ten => i18n::tr("Unpin from Quick access"),
                Skin::Luna => i18n::tr("Remove from Favorites"),
                Skin::Mac => i18n::tr("Remove from Sidebar"),
                Skin::Phantom => i18n::tr("Remove from Bookmarks"),
            };
            if menu_item(ui, look, None, label, "", true) {
                self.config.bookmarks.remove(index);
                self.dirty_config = true;
            }
        }
        if let Some(drive) = self.drives().into_iter().find(|drive| drive.path == path) {
            self.drive_menu(ui, look, &drive);
        } else if !is_computer(path) {
            menu_line(ui, look);
            if menu_item(ui, look, None, i18n::tr("Properties"), "", true) {
                self.open_properties(path.to_path_buf());
            }
        }
    }

    /// Standard places by their English label, in the order of the sidebar.
    fn place(&self, label: &str) -> Option<PathBuf> {
        self.places
            .iter()
            .find(|(name, _)| *name == label)
            .map(|(_, path)| path.clone())
    }

    /// Name shown for a folder in titles, tabs and crumbs.
    fn folder_title(&self, look: &Look, path: &Path) -> String {
        if is_computer(path) {
            return look.skin.computer_name().to_owned();
        }
        if path == Path::new("/") {
            return self.root_label(look.skin);
        }
        if look.skin != Skin::Mac
            && let Some((label, _)) = self
                .places
                .iter()
                .find(|(label, place)| place == path && *label != "Home")
        {
            return i18n::tr(label).to_owned();
        }
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    }

    fn current_title(&self, look: &Look) -> String {
        match &self.current().remote_uri {
            Some(uri) => network_favorite_label(uri),
            None => self.folder_title(look, &self.current().path),
        }
    }

    /// Picture of a location: places, drives and the computer have their own.
    fn path_picture(&self, look: &Look, path: &Path) -> String {
        let name = if is_computer(path) {
            "computer"
        } else if let Some((label, _)) = self.places.iter().find(|(_, place)| place == path) {
            place_picture(label)
        } else if let Some(volume) = self.volumes.iter().find(|volume| volume.path == path) {
            if volume.network { "network" } else { "drive" }
        } else {
            "folder"
        };
        // XP shows the user's own folder as a plain folder.
        let name = match (look.skin, name) {
            (Skin::Luna, "home") => "folder",
            _ => name,
        };
        look.picture(name)
    }

    /// The way from the computer to the folder, as the address bars show it.
    fn crumbs(&self, look: &Look) -> Vec<(String, Target)> {
        if let Some(uri) = &self.current().remote_uri {
            return remote_breadcrumbs(uri)
                .into_iter()
                .map(|(label, uri)| (label, Target::Remote(uri)))
                .collect();
        }
        let path = self.current().path.clone();
        let mut output = vec![(
            look.skin.computer_name().to_owned(),
            Target::Local(PathBuf::from(COMPUTER)),
        )];
        if is_computer(&path) {
            return output;
        }
        // The longest known start wins: place, home, mounted drive, root.
        let start = self
            .places
            .iter()
            .map(|(_, place)| place.clone())
            .chain(self.volumes.iter().map(|volume| volume.path.clone()))
            .chain([PathBuf::from("/")])
            .filter(|start| path.starts_with(start))
            .max_by_key(|start| start.components().count())
            .unwrap_or_else(|| PathBuf::from("/"));
        output.push((
            self.folder_title(look, &start),
            Target::Local(start.clone()),
        ));
        let mut walked = start.clone();
        if let Ok(rest) = path.strip_prefix(&start) {
            for part in rest.components() {
                walked.push(part);
                output.push((
                    part.as_os_str().to_string_lossy().into_owned(),
                    Target::Local(walked.clone()),
                ));
            }
        }
        output
    }

    fn go(&mut self, target: &Target) {
        match target {
            Target::Local(path) => self.navigate(path.clone()),
            Target::Remote(uri) => self.navigate_remote(uri.clone()),
        }
    }

    /// Folders below one step of the address, read once per opened menu.
    fn crumb_menu(&mut self, ui: &mut Ui, look: &Look, target: &Target) {
        let Target::Local(path) = target else { return };
        let folders = if is_computer(path) {
            self.places
                .iter()
                .filter(|(label, _)| *label != "Filesystem")
                .map(|(label, path)| (i18n::tr(label).to_owned(), path.clone()))
                .chain(
                    self.drives()
                        .into_iter()
                        .filter(|drive| drive.path.is_absolute())
                        .map(|drive| (drive.title, drive.path)),
                )
                .collect()
        } else {
            if self
                .native
                .crumb_list
                .as_ref()
                .is_none_or(|(kept, _)| kept != path)
            {
                let list = if network_mounts::covers(&self.unreachable_mounts, path) {
                    Vec::new()
                } else {
                    immediate_subfolders(path, self.config.show_hidden)
                };
                self.native.crumb_list = Some((path.clone(), list));
            }
            self.native
                .crumb_list
                .as_ref()
                .map(|(_, list)| list.clone())
                .unwrap_or_default()
        };
        if folders.is_empty() {
            menu_item(ui, look, None, i18n::tr("No subfolders"), "", false);
        }
        for (name, path) in folders {
            let picture = self.path_picture(look, &path);
            if menu_item(ui, look, Some(&picture), &name, "", true) {
                self.navigate(path);
            }
        }
    }

    /// Visited folders, newest first, behind the small arrow next to Back.
    fn history_menu(&mut self, ui: &mut Ui, look: &Look) {
        let names: Vec<(String, bool, usize)> = {
            let tab = self.current();
            let name = |location: &Location| match location {
                Location::Local(path) => self.folder_title(look, path),
                Location::Remote(remote) => network_favorite_label(&remote.uri),
            };
            let forward = tab.forward.iter().rev().take(5).enumerate();
            let back = tab.back.iter().rev().take(10).enumerate();
            let mut names: Vec<_> = forward
                .map(|(step, location)| (name(location), false, step + 1))
                .collect();
            names.reverse();
            names.push((self.current_title(look), true, 0));
            names.extend(back.map(|(step, location)| (name(location), true, step + 1)));
            names
        };
        for (name, backwards, steps) in names {
            if menu_item(
                ui,
                look,
                (steps == 0).then_some("glyph/check"),
                &name,
                "",
                true,
            ) {
                for _ in 0..steps {
                    self.history(backwards);
                }
            }
        }
    }

    /// "12 items", and what is selected.
    fn counts(&self, look: &Look) -> (String, Option<String>) {
        let tab = self.current();
        let total = if tab.remote_uri.is_some() {
            tab.remote_entries.len()
        } else if is_computer(&tab.path) {
            self.computer_groups(look.skin)
                .iter()
                .map(|group| group.places.len() + group.drives.len())
                .sum()
        } else {
            tab.visible.len()
        };
        let counted = |count: usize, one: &'static str, many: &'static str| {
            if count == 1 {
                i18n::tr(one).to_owned()
            } else {
                i18n::template(many, &[("count", grouped(count as u64))])
            }
        };
        let all = counted(total, "1 item", "{count} items");
        if tab.selected.is_empty() || tab.remote_uri.is_some() {
            return (all, None);
        }
        let chosen: Vec<&Entry> = tab
            .entries
            .iter()
            .filter(|entry| tab.selected.contains(&entry.path))
            .collect();
        let mut line = counted(chosen.len(), "1 item selected", "{count} items selected");
        if !chosen.is_empty() && chosen.iter().all(|entry| !entry.is_dir) {
            let bytes = chosen.iter().map(|entry| entry.size).sum();
            line.push_str("  ");
            line.push_str(&short_size(bytes, look.skin));
        }
        (all, Some(line))
    }

    /// Tabs appear only when there is more than one, as none of the three
    /// originals shows a tab strip for a single folder.
    fn native_tabs(&mut self, ui: &mut Ui, look: &Look) {
        if self.tabs.len() < 2 {
            return;
        }
        // The tab strip of Phantom sits on black: its text must be white there.
        let tab_look;
        let look = if look.skin == Skin::Phantom {
            tab_look = Look {
                text: Color32::WHITE,
                muted: PH_MUTED_ON_BLACK,
                ..look.clone()
            };
            &tab_look
        } else {
            look
        };
        egui::Panel::top("native_tabs")
            .exact_size(if look.skin == Skin::Mac { 29.0 } else { 27.0 })
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(match (look.skin, look.dark) {
                (Skin::Mac, false) => rgb(0xe6e6e6),
                (Skin::Mac, true) => rgb(0x232325),
                _ => look.chrome,
            }))
            .show(ui, |ui| {
                let bar = ui.max_rect();
                let add = Rect::from_min_max(pos2(bar.right() - 28.0, bar.top()), bar.max);
                let width = ((bar.width() - 30.0) / self.tabs.len() as f32).min(
                    if look.skin == Skin::Mac {
                        f32::INFINITY
                    } else {
                        220.0
                    },
                );
                let mut command = None;
                for index in 0..self.tabs.len() {
                    let rect = Rect::from_min_size(
                        pos2(bar.left() + width * index as f32, bar.top()),
                        vec2(width, bar.height()),
                    );
                    let title = match &self.tabs[index].remote_uri {
                        Some(uri) => network_favorite_label(uri),
                        None => self.folder_title(look, &self.tabs[index].path),
                    };
                    let response = hot(ui, rect, ("tab", self.tabs[index].id), &title, true);
                    let active = index == self.active;
                    // A tab is a drop target for files dragged from another tab,
                    // like a folder: the drop goes into that tab's folder.
                    let droppable = self.tabs[index].remote_uri.is_none()
                        && !is_computer(&self.tabs[index].path);
                    if droppable {
                        self.drop_areas.push(DropArea {
                            tab_id: self.tabs[index].id,
                            destination: self.tabs[index].path.clone(),
                            rect,
                            folder: false,
                        });
                    }
                    let drop_hover = droppable
                        && self
                            .drag_files
                            .as_ref()
                            .is_some_and(|drag| drag.source_tab != self.tabs[index].id)
                        && ui.rect_contains_pointer(rect);
                    if drop_hover {
                        ui.painter()
                            .rect_filled(rect, 0.0, look.accent.gamma_multiply(0.25));
                        ui.painter().rect_stroke(
                            rect.shrink(1.0),
                            0.0,
                            Stroke::new(1.0, look.accent),
                            egui::StrokeKind::Inside,
                        );
                    } else if active {
                        ui.painter().rect_filled(
                            rect,
                            0.0,
                            if look.skin == Skin::Phantom {
                                PH_RED
                            } else {
                                look.content
                            },
                        );
                    } else if response.hovered() {
                        ui.painter()
                            .rect_filled(rect, 0.0, look.text.gamma_multiply(0.06));
                    }
                    ui.painter()
                        .vline(rect.right(), rect.y_range(), Stroke::new(1.0, look.line));
                    text(
                        ui.painter(),
                        rect.center(),
                        Align2::CENTER_CENTER,
                        &title,
                        look.font(),
                        if active { look.text } else { look.muted },
                        width - 44.0,
                    );
                    let close = Rect::from_center_size(
                        if look.skin == Skin::Mac {
                            pos2(rect.left() + 14.0, rect.center().y)
                        } else {
                            pos2(rect.right() - 14.0, rect.center().y)
                        },
                        vec2(16.0, 16.0),
                    );
                    if response.hovered() || active || ui.rect_contains_pointer(close) {
                        let close = self.glyph_button(
                            ui,
                            look,
                            close,
                            "close",
                            8.0,
                            &format!("{} {title}", i18n::tr("Close tab")),
                            true,
                            false,
                        );
                        if close.clicked() {
                            command = Some(TabCommand::Close(index));
                            continue;
                        }
                    }
                    if response.middle_clicked() {
                        command = Some(TabCommand::Close(index));
                    } else if response.clicked() {
                        command = Some(TabCommand::Activate(index));
                    }
                }
                let plus = hot(ui, add, "new tab", i18n::tr("New tab"), true);
                if plus.hovered() {
                    ui.painter()
                        .rect_filled(add, 0.0, look.text.gamma_multiply(0.06));
                }
                let (center, ink) = (add.center(), Stroke::new(1.0, look.muted));
                ui.painter()
                    .hline(center.x - 5.0..=center.x + 5.0, center.y, ink);
                ui.painter()
                    .vline(center.x, center.y - 5.0..=center.y + 5.0, ink);
                if pressed(ui, &plus) {
                    command = Some(TabCommand::New);
                }
                ui.painter().hline(
                    bar.x_range(),
                    bar.bottom() - 0.5,
                    Stroke::new(1.0, look.line),
                );
                if let Some(command) = command {
                    self.tab_command(command);
                }
            });
    }

    /// The area right of the sidebar: drive overview, network folder or files.
    fn native_main(&mut self, ui: &mut Ui, look: &Look) {
        let network = self
            .discovery_open
            .then(|| network_page::style(self.theme.shell_kind()))
            .flatten();
        if let Some(page) = network {
            self.network_page(ui, &page);
        } else if self.current().remote_uri.is_some() {
            self.remote_panel(ui);
        } else if is_computer(&self.current().path) {
            self.computer_page(ui, look);
        } else if self.native.toolbox || self.split_indices().is_some() {
            self.main_panel(ui);
        } else {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(look.content))
                .show(ui, |ui| {
                    if look.skin == Skin::Mac && self.config.view != "list" {
                        ui.add_space(12.0);
                    }
                    if look.skin == Skin::Phantom {
                        // The canvas is white: its own text is black.
                        let visuals = ui.visuals_mut();
                        visuals.override_text_color = Some(look.text);
                        visuals.weak_text_color = Some(PH_MUTED_ON_WHITE);
                        visuals.extreme_bg_color = Color32::WHITE;
                        visuals.selection.bg_fill = PH_RED;
                        visuals.selection.stroke = Stroke::new(2.0, PH_RED);
                    }
                    self.file_area(ui, self.active)
                });
        }
    }

    /// The generic tool rows stay reachable from "More options".
    pub(super) fn native_toolbox(&self) -> Option<bool> {
        self.native_skin().map(|_| self.native.toolbox)
    }

    /// Progress and the last message, for shells that hide the status bar.
    fn activity(&self) -> Option<(String, bool)> {
        if let Some(progress) = self.progress.as_ref().filter(|_| self.busy) {
            let share = (progress.transferred * 100)
                .checked_div(progress.total)
                .map(|percent| format!(" {percent} %"))
                .unwrap_or_default();
            return Some((format!("{}{share}", progress.phase), false));
        }
        self.status
            .clone()
            .filter(|(message, _)| !message.is_empty())
    }

    // --- New folder with the name open for editing ---

    /// Create "New folder" at once and open its name, as all three originals do.
    fn create_folder(&mut self, name: &'static str) {
        self.create_named(name.to_owned(), true);
    }

    fn create_named(&mut self, wanted: String, folder: bool) {
        let parent = self.current().path.clone();
        if is_computer(&parent) || self.current().remote_uri.is_some() {
            return;
        }
        let taken: HashSet<String> = self
            .current()
            .entries
            .iter()
            .map(|entry| entry.name().into_owned())
            .collect();
        let name = free_name(&wanted, |name| taken.contains(name));
        self.native.rename_when_listed = Some(parent.join(&name));
        self.run_action(if folder {
            Action::NewFolder { parent, name }
        } else {
            Action::NewFile { parent, name }
        });
    }

    fn name_new_entry(&mut self) {
        let Some(path) = self.native.rename_when_listed.clone() else {
            return;
        };
        if self.native.skin.is_none() || path.parent() != Some(self.current().path.as_path()) {
            self.native.rename_when_listed = None;
            return;
        }
        let tab = self.current_mut();
        let Some(row) = tab.visible.iter().position(|index| {
            tab.entries
                .get(*index)
                .is_some_and(|entry| entry.path == path)
        }) else {
            return;
        };
        tab.selected = BTreeSet::from([path.clone()]);
        tab.last_selected = Some(row);
        tab.scroll_to_selected = Some(row);
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.inline_rename = Some((path, name, true));
        self.native.rename_when_listed = None;
    }

    // --- File cells ---

    /// Columns header; returns the column whose sorting was asked for.
    pub(super) fn native_header(&self, ui: &mut Ui, skin: Skin, pad: f32) -> Option<&'static str> {
        let look = self.look(skin);
        let height = match skin {
            Skin::Ten => 25.0,
            Skin::Luna => 20.0,
            Skin::Mac => 26.0,
            Skin::Phantom => 28.0,
        };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let painter = ui.painter().clone();
        if skin == Skin::Phantom {
            painter.rect_filled(rect, 0.0, PH_BLACK);
            painter.hline(
                rect.x_range(),
                rect.bottom() - 1.5,
                Stroke::new(3.0, PH_RED),
            );
        }
        if skin == Skin::Luna {
            painter.rect_filled(rect, 0.0, rgb(0xebeadb));
            for (index, color) in [0xe2decd, 0xd6d2c2, 0xcbc7b8].into_iter().enumerate() {
                painter.hline(
                    rect.x_range(),
                    rect.bottom() - 2.5 + index as f32,
                    Stroke::new(1.0, rgb(color)),
                );
            }
        }
        let mut sort = None;
        let mut x = rect.left() + pad;
        let width = rect.width() - pad * 2.0;
        for (column, size) in columns(skin, width) {
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(size, height));
            x += size;
            let title = column.title(skin);
            let response = hot(ui, cell, title, title, true);
            let active = self.config.sort_by == column.sort();
            let (ink, font) = match skin {
                Skin::Ten if look.dark => (rgb(0xdedede), look.font()),
                Skin::Ten => (rgb(0x4c607a), look.font()),
                Skin::Luna => (look.text, look.font()),
                Skin::Mac if active => (look.text, look.bold_sized(11.0)),
                Skin::Mac => (look.muted, look.sized(11.0)),
                Skin::Phantom => (Color32::WHITE, look.bold_sized(11.0)),
            };
            let title = if skin == Skin::Phantom {
                &title.to_uppercase()
            } else {
                title
            };
            if response.hovered() {
                match skin {
                    Skin::Ten => {
                        painter.rect_filled(
                            cell.shrink2(vec2(0.0, 0.5)),
                            0.0,
                            if look.dark {
                                rgb(0x434343)
                            } else {
                                rgb(0xd9ebf9)
                            },
                        );
                    }
                    Skin::Luna => {
                        painter.rect_filled(cell, 0.0, rgb(0xfaf9f4));
                        painter.hline(
                            cell.x_range(),
                            cell.bottom() - 1.5,
                            Stroke::new(3.0, rgb(0xf9b119)),
                        );
                    }
                    Skin::Phantom => {
                        painter.rect_filled(cell.shrink2(vec2(0.0, 1.0)), 0.0, PH_RED);
                    }
                    Skin::Mac => {}
                }
            }
            let inset = match (skin, column) {
                (Skin::Phantom, Column::Name) => 33.0,
                (Skin::Ten, Column::Name) => 22.0,
                (Skin::Mac, Column::Name) => 26.0,
                (Skin::Ten | Skin::Phantom, _) => 7.0,
                _ => 8.0,
            };
            let label = text(
                &painter,
                pos2(cell.left() + inset, cell.center().y),
                Align2::LEFT_CENTER,
                title,
                font,
                ink,
                size - inset - 4.0,
            );
            match skin {
                Skin::Luna => {
                    painter.vline(
                        cell.right() - 1.5,
                        cell.shrink(4.0).y_range(),
                        Stroke::new(1.0, rgb(0xc7c5b2)),
                    );
                    painter.vline(
                        cell.right() - 0.5,
                        cell.shrink(4.0).y_range(),
                        Stroke::new(1.0, Color32::WHITE),
                    );
                }
                Skin::Ten => {
                    painter.vline(
                        cell.right() - 0.5,
                        cell.y_range(),
                        Stroke::new(
                            1.0,
                            if look.dark {
                                rgb(0x636363)
                            } else {
                                rgb(0xe5e5e5)
                            },
                        ),
                    );
                }
                Skin::Mac => {
                    painter.vline(
                        cell.right() - 0.5,
                        cell.shrink(6.0).y_range(),
                        Stroke::new(1.0, look.line),
                    );
                }
                Skin::Phantom => {
                    painter.vline(
                        cell.right() - 1.0,
                        cell.shrink2(vec2(0.0, 5.0)).y_range(),
                        Stroke::new(2.0, Color32::WHITE),
                    );
                }
            }
            if active {
                let glyph = if self.config.descending {
                    "glyph/chevron-down"
                } else {
                    "glyph/chevron-up"
                };
                let (center, side) = match skin {
                    Skin::Ten => (pos2(cell.center().x, cell.top() + 4.0), 8.0),
                    Skin::Luna => (pos2(label.right() + 10.0, cell.center().y), 9.0),
                    Skin::Mac => (pos2(cell.right() - 12.0, cell.center().y), 9.0),
                    Skin::Phantom => (pos2(cell.right() - 14.0, cell.center().y), 9.0),
                };
                shell_art::paint(
                    &painter,
                    glyph,
                    Rect::from_center_size(center, vec2(side, side)),
                    if skin == Skin::Phantom {
                        Color32::WHITE
                    } else {
                        look.muted
                    },
                );
            }
            if response.clicked() {
                sort = Some(column.sort());
            }
        }
        if skin == Skin::Mac {
            painter.hline(
                rect.x_range(),
                rect.bottom() - 0.5,
                Stroke::new(1.0, look.line),
            );
        }
        sort
    }

    fn is_cut(&self, path: &Path) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|clipboard| clipboard.cut && clipboard.paths.iter().any(|cut| cut == path))
            && self.consumed_cut_paths.is_none()
    }

    /// Rectangle of the file name inside a cell, for painting and renaming.
    fn name_rect(&self, skin: Skin, rect: Rect) -> Rect {
        let view = self.config.view.as_str();
        let zoom = self.config.clamped_zoom();
        match (skin, view) {
            (_, "compact") => Rect::from_min_max(pos2(rect.left() + 22.0, rect.top()), rect.max),
            (Skin::Ten | Skin::Luna | Skin::Phantom, "tiles") => {
                let left = rect.left() + 58.0;
                Rect::from_min_size(
                    pos2(left, rect.top() + 6.0),
                    vec2(rect.right() - left, 18.0),
                )
            }
            (Skin::Ten, "grid") => {
                Rect::from_min_max(pos2(rect.left(), rect.top() + 100.0 * zoom), rect.max)
            }
            (Skin::Luna, "grid") => {
                Rect::from_min_max(pos2(rect.left(), rect.top() + 37.0 * zoom), rect.max)
            }
            (Skin::Phantom, "grid") => {
                Rect::from_min_max(pos2(rect.left(), rect.top() + 114.0 * zoom), rect.max)
            }
            (Skin::Mac, "grid" | "tiles") => {
                Rect::from_min_max(pos2(rect.left(), rect.top() + 76.0 * zoom), rect.max)
            }
            _ => {
                let width = columns(skin, rect.width())[0].1;
                let left = match skin {
                    Skin::Phantom => 34.0,
                    Skin::Ten => 23.0,
                    Skin::Luna => 22.0,
                    Skin::Mac => 26.0,
                };
                Rect::from_min_max(
                    pos2(rect.left() + left, rect.top()),
                    pos2(rect.left() + width, rect.bottom()),
                )
            }
        }
    }

    pub(super) fn native_rename_rect(&self, skin: Skin, rect: Rect) -> Rect {
        let name = self.name_rect(skin, rect);
        if matches!(self.config.view.as_str(), "grid" | "tiles") {
            Rect::from_min_size(name.min + vec2(2.0, 0.0), vec2(name.width() - 4.0, 20.0))
        } else {
            let height = 20.0_f32.min(name.height());
            Rect::from_min_size(
                pos2(name.left() + 1.0, name.center().y - height * 0.5),
                vec2((name.width() - 6.0).min(320.0), height),
            )
        }
    }

    pub(super) fn native_cell(
        &self,
        ui: &mut Ui,
        entry: &Entry,
        skin: Skin,
        selected: bool,
        item: FileCellLayout,
        thumbnail: Option<(egui::TextureId, Vec2)>,
    ) -> (Rect, Response) {
        let look = self.look(skin);
        let view = self.config.view.as_str();
        let (rect, response) =
            ui.allocate_exact_size(vec2(item.width, item.height), Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::ListBoxOption,
                true,
                selected,
                entry.name().into_owned(),
            )
        });
        if !ui.is_rect_visible(rect) {
            return (rect, response);
        }
        let painter = ui.painter().clone();
        let hovered = response.hovered();
        let name = entry.name();
        let picture = if entry.is_dir {
            self.path_picture(&look, &entry.path)
        } else {
            look.picture(entry_picture(entry))
        };
        let faded = self.is_cut(&entry.path) || entry.is_hidden();
        let tint = if faded {
            Color32::from_white_alpha(128)
        } else {
            Color32::WHITE
        };
        let icon = |area: Rect| {
            if skin == Skin::Phantom {
                if let Some((texture, size)) = thumbnail {
                    let scale = (area.width() / size.x).min(area.height() / size.y).min(1.0);
                    let image = Rect::from_center_size(area.center(), size * scale);
                    phantom::framed_thumbnail(&painter, texture, image, faded);
                } else {
                    let kind =
                        phantom::picture_for(entry.is_dir.then_some(&*name), entry_picture(entry));
                    phantom::entry_icon(&painter, area, kind, entry.is_symlink, faded);
                }
                return;
            }
            if let Some((texture, size)) = thumbnail {
                let scale = (area.width() / size.x).min(area.height() / size.y).min(1.0);
                let image = Rect::from_center_size(area.center(), size * scale);
                painter.image(
                    texture,
                    image,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    tint,
                );
                if skin == Skin::Luna {
                    painter.rect_stroke(
                        image.expand(1.0),
                        0.0,
                        Stroke::new(1.0, rgb(0xd7d5ca)),
                        StrokeKind::Outside,
                    );
                }
            } else {
                shell_art::paint(&painter, &picture, area, tint);
            }
            if entry.is_symlink {
                shell_art::paint(&painter, &look.picture("link"), area, tint);
            }
            // XP tints the picture of a selected file blue.
            if selected && skin == Skin::Luna {
                shell_art::paint(
                    &painter,
                    &picture,
                    area,
                    Color32::from_rgba_unmultiplied(49, 106, 197, 110),
                );
            }
        };
        let marked = if let Some(diff) = item.diff {
            let color = match diff {
                DiffStatus::OnlyHere => rgb(0x3fa65a),
                DiffStatus::Different => rgb(0xd89a2a),
            };
            painter.rect_filled(
                Rect::from_min_size(rect.min, vec2(3.0, rect.height())),
                0.0,
                color,
            );
            true
        } else {
            false
        };
        let _ = marked;
        let box_behind = |area: Rect| {
            if selected {
                painter.rect_filled(area, 0.0, look.select);
                if hovered {
                    painter.rect_stroke(
                        area,
                        0.0,
                        Stroke::new(1.0, look.select_line),
                        StrokeKind::Inside,
                    );
                }
            } else if hovered {
                painter.rect_filled(area, 0.0, look.hover);
            }
        };
        let middle = rect.center().y;
        match (skin, view) {
            (Skin::Phantom, "grid") => {
                let zoom = self.config.clamped_zoom();
                let side = 104.0 * zoom;
                let name_area = self.name_rect(skin, rect);
                if !selected && hovered {
                    phantom::hover_outline(&painter, rect.shrink(2.0));
                }
                icon(Rect::from_center_size(
                    pos2(rect.center().x, rect.top() + 8.0 + side * 0.5),
                    vec2(side, side),
                ));
                self.phantom_caption(
                    &painter,
                    &look,
                    name_area.left_top(),
                    &name,
                    rect.width(),
                    selected,
                );
            }
            (Skin::Phantom, "tiles") => {
                self.phantom_row_back(&painter, rect, selected, hovered);
                icon(Rect::from_min_size(
                    rect.min + vec2(8.0, 6.0),
                    vec2(48.0, 48.0),
                ));
                let area = self.name_rect(skin, rect);
                let ink = if selected { Color32::WHITE } else { look.text };
                self.one_line(&painter, &look, area, &name, ink);
                let sub = if selected { Color32::WHITE } else { look.muted };
                let mut lines = vec![type_name(entry, skin)];
                if !entry.is_dir {
                    lines.push(short_size(entry.size, skin));
                }
                for (index, line) in lines.iter().enumerate() {
                    text(
                        &painter,
                        pos2(area.left(), area.center().y + 15.0 * (index + 1) as f32),
                        Align2::LEFT_CENTER,
                        line,
                        look.font(),
                        sub,
                        area.width() - 6.0,
                    );
                }
            }
            (Skin::Phantom, "compact") => {
                self.phantom_row_back(&painter, rect, selected, hovered);
                icon(Rect::from_center_size(
                    pos2(rect.left() + 14.0, middle),
                    vec2(18.0, 18.0),
                ));
                let ink = if selected { Color32::WHITE } else { look.text };
                self.one_line(&painter, &look, self.name_rect(skin, rect), &name, ink);
            }
            (Skin::Phantom, _) => {
                self.phantom_row_back(&painter, rect, selected, hovered);
                icon(Rect::from_center_size(
                    pos2(rect.left() + 14.0, middle),
                    vec2(18.0, 18.0),
                ));
                let ink = if selected { Color32::WHITE } else { look.text };
                self.one_line(&painter, &look, self.name_rect(skin, rect), &name, ink);
                self.detail_columns(
                    &painter,
                    &look,
                    rect,
                    entry,
                    if selected { ink } else { look.muted },
                );
            }
            (Skin::Ten, "grid") => {
                box_behind(rect);
                let side = 96.0 * self.config.clamped_zoom();
                icon(Rect::from_center_size(
                    pos2(rect.center().x, rect.top() + 3.0 + side * 0.5),
                    vec2(side, side),
                ));
                caption(
                    &painter,
                    pos2(rect.center().x, self.name_rect(skin, rect).top()),
                    &name,
                    look.font(),
                    if selected {
                        look.select_text
                    } else {
                        look.text
                    },
                    rect.width() - 4.0,
                    2,
                );
            }
            (Skin::Ten, "tiles") => {
                box_behind(rect);
                self.tile_text(&painter, &look, rect, entry, selected);
                icon(Rect::from_min_size(
                    rect.min + vec2(5.0, 4.0),
                    vec2(48.0, 48.0),
                ));
            }
            (Skin::Ten, "compact") => {
                box_behind(rect);
                icon(Rect::from_center_size(
                    pos2(rect.left() + 11.0, middle),
                    vec2(16.0, 16.0),
                ));
                self.one_line(
                    &painter,
                    &look,
                    self.name_rect(skin, rect),
                    &name,
                    look.text,
                );
            }
            (Skin::Luna, "tiles") => {
                icon(Rect::from_min_size(
                    rect.min + vec2(4.0, 4.0),
                    vec2(48.0, 48.0),
                ));
                self.tile_text(&painter, &look, rect, entry, selected);
            }
            (Skin::Luna, "grid") => {
                let zoom = self.config.clamped_zoom();
                icon(Rect::from_center_size(
                    pos2(rect.center().x, rect.top() + 18.0 * zoom),
                    vec2(32.0, 32.0) * zoom,
                ));
                let top = pos2(rect.center().x, self.name_rect(skin, rect).top());
                self.pill(
                    &painter,
                    &look,
                    top,
                    &name,
                    rect.width(),
                    selected,
                    1.0,
                    0.0,
                );
            }
            (Skin::Luna, "compact") => {
                icon(Rect::from_center_size(
                    pos2(rect.left() + 10.0, middle),
                    vec2(16.0, 16.0),
                ));
                self.line_pill(&painter, &look, self.name_rect(skin, rect), &name, selected);
            }
            (Skin::Luna, _) => {
                icon(Rect::from_center_size(
                    pos2(rect.left() + 12.0, middle),
                    vec2(16.0, 16.0),
                ));
                if self.config.sort_by == "name" {
                    // XP shades the sorted column very lightly.
                    let sorted = columns(skin, rect.width())[0].1;
                    painter.rect_filled(
                        Rect::from_min_size(rect.min, vec2(sorted, rect.height())),
                        0.0,
                        Color32::from_black_alpha(8),
                    );
                }
                self.line_pill(&painter, &look, self.name_rect(skin, rect), &name, selected);
                self.detail_columns(&painter, &look, rect, entry, look.text);
            }
            (Skin::Mac, "grid" | "tiles") => {
                let zoom = self.config.clamped_zoom();
                let side = 64.0 * zoom;
                let area = Rect::from_center_size(
                    pos2(rect.center().x, rect.top() + 4.0 + side * 0.5),
                    vec2(side, side),
                );
                if selected {
                    painter.rect_filled(
                        area.expand(4.0),
                        6.0,
                        if look.dark {
                            Color32::from_white_alpha(38)
                        } else {
                            Color32::from_black_alpha(28)
                        },
                    );
                }
                icon(area);
                let top = pos2(rect.center().x, self.name_rect(skin, rect).top());
                self.pill(
                    &painter,
                    &look,
                    top,
                    &name,
                    rect.width(),
                    selected,
                    2.0,
                    4.0,
                );
            }
            (Skin::Mac, "compact") => {
                if selected {
                    painter.rect_filled(rect, 5.0, look.select);
                }
                icon(Rect::from_center_size(
                    pos2(rect.left() + 12.0, middle),
                    vec2(16.0, 16.0),
                ));
                self.one_line(
                    &painter,
                    &look,
                    self.name_rect(skin, rect),
                    &name,
                    if selected {
                        look.select_text
                    } else {
                        look.text
                    },
                );
            }
            (Skin::Mac, _) => {
                if selected {
                    painter.rect_filled(rect, 5.0, look.select);
                } else if item.row_index % 2 == 1 {
                    painter.rect_filled(
                        rect,
                        5.0,
                        if look.dark {
                            Color32::from_white_alpha(12)
                        } else {
                            rgb(0xf4f5f5)
                        },
                    );
                }
                icon(Rect::from_center_size(
                    pos2(rect.left() + 14.0, middle),
                    vec2(17.0, 17.0),
                ));
                let ink = if selected {
                    look.select_text
                } else {
                    look.text
                };
                self.one_line(&painter, &look, self.name_rect(skin, rect), &name, ink);
                self.detail_columns(
                    &painter,
                    &look,
                    rect,
                    entry,
                    if selected { ink } else { look.muted },
                );
            }
            (Skin::Ten, _) => {
                box_behind(rect);
                icon(Rect::from_center_size(
                    pos2(rect.left() + 12.0, middle),
                    vec2(16.0, 16.0),
                ));
                self.one_line(
                    &painter,
                    &look,
                    self.name_rect(skin, rect),
                    &name,
                    if selected {
                        look.select_text
                    } else {
                        look.text
                    },
                );
                let ink = if selected {
                    look.select_text
                } else if look.dark {
                    rgb(0xb4b4b4)
                } else {
                    look.muted
                };
                self.detail_columns(&painter, &look, rect, entry, ink);
            }
        }
        (rect, response)
    }

    /// Row of the list, tile and compact views: a red slanted banner when
    /// selected, a thin red outline under the pointer.
    fn phantom_row_back(&self, painter: &Painter, rect: Rect, selected: bool, hovered: bool) {
        if selected {
            phantom::selection_banner(painter, rect.shrink2(vec2(0.0, 1.0)));
        } else if hovered {
            phantom::hover_outline(painter, rect.shrink2(vec2(1.0, 2.0)));
        }
    }

    /// Centred name below a picture; the selection is a red slanted banner
    /// hugging the text.
    fn phantom_caption(
        &self,
        painter: &Painter,
        look: &Look,
        top: Pos2,
        name: &str,
        width: f32,
        selected: bool,
    ) {
        let ink = if selected { Color32::WHITE } else { look.text };
        let font = look.sized(13.0);
        let behind = painter.add(egui::Shape::Noop);
        let center = pos2(top.x + width * 0.5, top.y + 2.0);
        let galley = caption(painter, center, name, font, ink, width - 22.0, 2);
        if selected {
            let area = galley
                .rect
                .translate(center.to_vec2())
                .expand2(vec2(10.0, 2.0));
            painter.set(
                behind,
                egui::Shape::convex_polygon(
                    phantom::slant(area, 6.0).to_vec(),
                    PH_RED,
                    Stroke::NONE,
                ),
            );
        }
    }

    fn one_line(&self, painter: &Painter, look: &Look, area: Rect, name: &str, ink: Color32) {
        text(
            painter,
            pos2(area.left(), area.center().y),
            Align2::LEFT_CENTER,
            name,
            look.font(),
            ink,
            area.width() - 6.0,
        );
    }

    /// XP marks only the text itself, not the whole row.
    fn line_pill(&self, painter: &Painter, look: &Look, area: Rect, name: &str, selected: bool) {
        let width = text_width(painter, name, look.font()).min(area.width() - 8.0);
        if selected {
            painter.rect_filled(
                Rect::from_min_size(
                    pos2(area.left(), area.center().y - 8.0),
                    vec2(width + 4.0, 16.0),
                ),
                0.0,
                look.select,
            );
        }
        text(
            painter,
            pos2(area.left() + 2.0, area.center().y),
            Align2::LEFT_CENTER,
            name,
            look.font(),
            if selected {
                look.select_text
            } else {
                look.text
            },
            area.width() - 6.0,
        );
    }

    /// Centred name below a picture, with the selection hugging the text.
    #[allow(clippy::too_many_arguments)]
    fn pill(
        &self,
        painter: &Painter,
        look: &Look,
        top: Pos2,
        name: &str,
        width: f32,
        selected: bool,
        pad: f32,
        radius: f32,
    ) {
        let ink = if selected {
            look.select_text
        } else {
            look.text
        };
        let font = if look.skin == Skin::Mac {
            look.sized(12.0)
        } else {
            look.font()
        };
        let behind = painter.add(egui::Shape::Noop);
        let galley = caption(painter, top, name, font, ink, width - 4.0 - pad * 2.0, 2);
        if selected {
            let area = galley
                .rect
                .translate(top.to_vec2())
                .expand2(vec2(pad + 2.0, pad.min(1.0)));
            painter.set(behind, egui::Shape::rect_filled(area, radius, look.select));
        }
    }

    fn tile_text(&self, painter: &Painter, look: &Look, rect: Rect, entry: &Entry, selected: bool) {
        let area = self.name_rect(look.skin, rect);
        let name = entry.name();
        if look.skin == Skin::Luna {
            self.line_pill(painter, look, area, &name, selected);
        } else {
            self.one_line(painter, look, area, &name, look.text);
        }
        let ink = if look.skin == Skin::Ten && look.dark {
            rgb(0xb4b4b4)
        } else {
            look.muted
        };
        let mut lines = vec![type_name(entry, look.skin)];
        if !entry.is_dir {
            lines.push(short_size(entry.size, look.skin));
        }
        for (index, line) in lines.iter().enumerate() {
            text(
                painter,
                pos2(
                    area.left() + if look.skin == Skin::Luna { 2.0 } else { 0.0 },
                    area.center().y + 15.0 * (index + 1) as f32,
                ),
                Align2::LEFT_CENTER,
                line,
                look.font(),
                ink,
                area.width() - 6.0,
            );
        }
    }

    fn detail_columns(
        &self,
        painter: &Painter,
        look: &Look,
        rect: Rect,
        entry: &Entry,
        ink: Color32,
    ) {
        let mut x = rect.left();
        for (column, size) in columns(look.skin, rect.width()) {
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(size, rect.height()));
            x += size;
            let value = match column {
                Column::Name => continue,
                Column::Modified => date(entry.modified, look.skin),
                Column::Type => type_name(entry, look.skin),
                Column::Size => column_size(entry, look.skin),
            };
            let right = column == Column::Size;
            text(
                painter,
                if right {
                    pos2(cell.right() - 10.0, cell.center().y)
                } else {
                    pos2(cell.left() + 8.0, cell.center().y)
                },
                if right {
                    Align2::RIGHT_CENTER
                } else {
                    Align2::LEFT_CENTER
                },
                &value,
                look.font(),
                ink,
                size - 14.0,
            );
        }
    }

    /// What an empty folder shows.
    pub(super) fn native_empty(&self, ui: &mut Ui, skin: Skin, filtered: bool) {
        let look = self.look(skin);
        let area = ui.max_rect();
        let label = match (skin, filtered) {
            (Skin::Ten | Skin::Phantom, true) => i18n::tr("No items match your search."),
            (Skin::Luna, true) => i18n::tr("Search is complete. There are no results to display."),
            (Skin::Mac, true) => i18n::tr("No Results"),
            (Skin::Ten | Skin::Phantom, false) => i18n::tr("This folder is empty."),
            // XP and the Finder simply show nothing.
            (_, false) => return,
        };
        text(
            ui.painter(),
            pos2(area.center().x, area.top() + 48.0),
            Align2::CENTER_CENTER,
            label,
            look.font(),
            look.muted,
            area.width() - 20.0,
        );
    }
}

pub(crate) fn maximized(input: &egui::InputState) -> bool {
    let window = input.viewport();
    window.maximized.unwrap_or(false) || window.fullscreen.unwrap_or(false)
}

fn focused(ui: &Ui) -> bool {
    ui.input(|input| input.viewport().focused.unwrap_or(input.focused))
}

/// "New folder", "New folder (2)" … — the first name that is not taken yet.
fn free_name(wanted: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(wanted) {
        return wanted.to_owned();
    }
    let (stem, extension) = match wanted.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (wanted, String::new()),
    };
    (2..10_000)
        .map(|number| format!("{stem} ({number}){extension}"))
        .find(|name| !taken(name))
        .unwrap_or_else(|| wanted.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_untouched_themes_get_a_native_shell() {
        for (id, skin) in [
            ("win10", Some(Skin::Ten)),
            ("xp-luna", Some(Skin::Luna)),
            ("macos", Some(Skin::Mac)),
            ("phantom", Some(Skin::Phantom)),
            ("win7", None),
        ] {
            assert_eq!(Skin::of(&Theme::builtin(id).unwrap()), skin, "{id}");
            let edited = Theme::from_text(Theme::builtin_source(id).unwrap()).unwrap();
            assert_eq!(Skin::of(&edited), None, "edited {id}");
        }
    }

    #[test]
    fn the_mark_in_a_check_box_can_be_seen() {
        for id in ["win10", "xp-luna", "macos", "phantom"] {
            let context = egui::Context::default();
            Theme::builtin(id).unwrap().apply(&context);
            let widgets = &context.global_style().visuals.widgets;
            for state in [&widgets.inactive, &widgets.hovered, &widgets.active] {
                let ratio = crate::theme::contrast_ratio(
                    state.fg_stroke.color,
                    state.bg_fill,
                    Color32::WHITE,
                );
                assert!(ratio >= 2.5, "{id}: {ratio}");
            }
        }
    }

    #[test]
    fn free_names_count_up_and_keep_the_extension() {
        let taken = ["New folder", "New folder (2)", "Text.txt"];
        let name = |wanted| free_name(wanted, |name| taken.contains(&name));
        assert_eq!(name("New folder"), "New folder (3)");
        assert_eq!(name("Text.txt"), "Text (2).txt");
        assert_eq!(name("Other"), "Other");
    }

    #[test]
    fn sizes_read_like_the_originals() {
        assert_eq!(short_size(512, Skin::Ten), "512 B");
        assert_eq!(short_size(25_088, Skin::Ten), "24.5 KB");
        assert_eq!(short_size(3 * 1024 * 1024 * 1024, Skin::Ten), "3.00 GB");
        assert_eq!(short_size(1_250_000, Skin::Mac), "1.2 MB");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn narrow_lists_drop_columns_before_the_name_gets_too_small() {
        for skin in [Skin::Ten, Skin::Luna, Skin::Mac, Skin::Phantom] {
            assert_eq!(columns(skin, 1000.0).len(), 4);
            for width in [90.0, 200.0, 330.0, 420.0, 700.0] {
                let shown = columns(skin, width);
                assert_eq!(shown[0].0, Column::Name);
                assert!(
                    shown.iter().map(|(_, w)| w).sum::<f32>() <= width + 0.1,
                    "{skin:?} {width}"
                );
            }
        }
    }

    #[test]
    fn every_view_fits_its_width() {
        for skin in [Skin::Ten, Skin::Luna, Skin::Mac, Skin::Phantom] {
            for view in ["list", "compact", "tiles", "grid"] {
                for width in [60.0, 320.0, 900.0, 2400.0] {
                    let cells = cells(skin, view, 1.0, width);
                    assert!(cells.columns >= 1);
                    if cells.columns > 1 {
                        let used = cells.width * cells.columns as f32
                            + cells.gap.x * (cells.columns - 1) as f32
                            + cells.pad * 2.0;
                        assert!(used <= width + 0.5, "{skin:?} {view} {width}: {used}");
                    }
                }
            }
        }
    }

    #[test]
    fn text_stays_readable_on_selection_in_light_and_dark() {
        for (id, surface, ink) in [
            ("win10", "#ffffff", "#000000"),
            ("win10", "#202020", "#ffffff"),
            ("xp-luna", "#ece9d8", "#000000"),
            ("macos", "#f5f5f7", "#1d1d1f"),
            ("macos", "#1e1e1e", "#f5f5f7"),
        ] {
            let theme = Theme::from_riceprofile_text(&format!(
                "format_version = 1\nname = \"T\"\nbase_theme = \"{id}\"\n\n[appearance]\naccent = \"#0a64d8\"\nsurface = \"{surface}\"\ntext = \"{ink}\"\n"
            ))
            .unwrap();
            let look = Look::new(Skin::of(&theme).unwrap(), &theme);
            let ratio = crate::theme::contrast_ratio(look.select_text, look.select, look.content);
            assert!(ratio >= 4.4, "{id} {surface}: {ratio}");
            let ratio = crate::theme::contrast_ratio(look.text, look.content, look.content);
            assert!(ratio >= 7.0, "{id} {surface}: {ratio}");
        }
    }
}
