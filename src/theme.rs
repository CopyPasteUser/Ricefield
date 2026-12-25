use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};
use std::{fs, io::Read, path::Path};

const MAX_THEME_BYTES: u64 = 256 * 1024;

/// The looks offered in pickers (released rices: Cobalt/Win10, Luna,
/// Meridian/macOS). The others stay bundled for existing configs and the
/// XFCE path but are hidden.
pub const RELEASED_IDS: &[&str] = &["win10", "xp-luna", "macos", "phantom"];

/// Dark variants of the two looks that have one (Windows 10 and macOS); Luna and the
/// older looks stay light like the systems they imitate. Colours match the native shell's
/// dark tokens in `app/native.rs`.
fn dark_palette(id: &str) -> Option<Palette> {
    let (background, chrome, panel, sidebar, text, muted, accent, selection, border, folder, file) =
        match id {
            "win10" => (
                "#202020", "#202020", "#191919", "#202020", "#ffffff", "#a5a5a5", "#0078d7",
                "#454545", "#3d3d3d", "#e8bd5a", "#5aa7e0",
            ),
            "macos" => (
                "#2d2d2f", "#2d2d2f", "#1e1e1e", "#2a2a2c", "#e6e6e6", "#9a9a9d", "#0a84ff",
                "#1f4f8f", "#3a3a3c", "#459deb", "#7f8da3",
            ),
            "phantom" => (
                "#0a0a0c", "#141418", "#141418", "#0a0a0c", "#ffffff", "#b8b8c0", "#d90416",
                "#d90416", "#ffffff", "#d90416", "#b8b8c0",
            ),
            _ => return None,
        };
    let own = |value: &str| value.to_owned();
    Some(Palette {
        background: own(background),
        chrome: own(chrome),
        panel: own(panel),
        sidebar: own(sidebar),
        text: own(text),
        muted: own(muted),
        accent: own(accent),
        selection: own(selection),
        border: own(border),
        folder: own(folder),
        file: own(file),
    })
}

pub const BUILTIN_IDS: &[&str] = &[
    "win7",
    "xp-luna",
    "win98",
    "win10",
    "frutiger-aero",
    "chromeos",
    "macos",
    "phantom",
];

/// Translate RiceBowl's shared rice names to RiceField's bundled profiles.
/// Unknown/generated rices must not silently select an unrelated style.
pub fn ricebowl_id(value: &str) -> Option<&'static str> {
    match value
        .trim()
        .to_ascii_lowercase()
        .replace(['_', ' '], "-")
        .as_str()
    {
        "windows98" | "windows-98" | "win98" | "98" | "classic98" => Some("win98"),
        "xp" | "xp-luna" | "windows-xp" | "windowsxp" | "luna" => Some("xp-luna"),
        "windows7" | "windows-7" | "win7" | "7" => Some("win7"),
        "windows10" | "windows-10" | "win10" | "10" => Some("win10"),
        "frutiger-aero" | "frutigeraero" | "aero" => Some("frutiger-aero"),
        "chromeos" | "chrome-os" | "chrome" => Some("chromeos"),
        "macos" | "mac-os" | "mac" | "macrice" => Some("macos"),
        "phantom" | "noir" | "noir-comic" => Some("phantom"),
        _ => None,
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub layout: Layout,
    #[serde(default = "theme_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub shell: ShellConfig,
    pub palette: Palette,
    pub metrics: Metrics,
    /// Unedited theme that gets the complete shell of its original. Theme
    /// files written by the user keep the adjustable generic shell.
    #[serde(skip)]
    pub native: bool,
}

/// RiceProfile v1 is a small, data-only appearance handoff. Full RiceField
/// themes continue to use their independent schema and work without RiceBowl.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RiceProfile {
    format_version: u32,
    name: String,
    base_theme: String,
    appearance: RiceProfileAppearance,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RiceProfileAppearance {
    accent: String,
    /// Absent surface/text mean "follow the desktop": the bundled look keeps
    /// its own light or dark palette and only the accent is applied.
    #[serde(default)]
    surface: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

fn theme_schema_version() -> u32 {
    1
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    Classic,
    Aero,
    Modern,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShellKind {
    Classic,
    Luna,
    Aero,
    Ribbon,
    Aqua,
    Chromeos,
    Finder,
    Modern,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChromeComponent {
    MenuBar,
    Tabs,
    Navigation,
    CommandBar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarPosition {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarSection {
    Tasks,
    Places,
    Favorites,
    Volumes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarSectionMode {
    Flat,
    Collapsible,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SidebarConfig {
    pub position: Option<SidebarPosition>,
    pub width: Option<f32>,
    pub sections: Option<Vec<SidebarSection>>,
    pub mode: Option<SidebarSectionMode>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewConfig {
    pub position: Option<SidebarPosition>,
    pub width: Option<f32>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShellConfig {
    pub kind: Option<ShellKind>,
    pub top: Option<Vec<ChromeComponent>>,
    pub bottom: Option<Vec<ChromeComponent>>,
    #[serde(default)]
    pub sidebar: SidebarConfig,
    #[serde(default)]
    pub preview: PreviewConfig,
    pub status_bar: Option<bool>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Palette {
    pub background: String,
    pub chrome: String,
    pub panel: String,
    pub sidebar: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub selection: String,
    pub border: String,
    pub folder: String,
    pub file: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Metrics {
    pub rounding: u8,
    pub row_height: f32,
    pub tile_width: f32,
    pub sidebar_width: f32,
    pub icon_size: f32,
}

impl Palette {
    pub fn color(&self, value: &str) -> Color32 {
        parse_color(value).unwrap_or(Color32::BLACK)
    }

    pub fn background(&self) -> Color32 {
        self.color(&self.background)
    }
    pub fn chrome(&self) -> Color32 {
        self.color(&self.chrome)
    }
    pub fn panel(&self) -> Color32 {
        self.color(&self.panel)
    }
    pub fn sidebar(&self) -> Color32 {
        self.color(&self.sidebar)
    }
    pub fn text(&self) -> Color32 {
        self.color(&self.text)
    }
    pub fn muted(&self) -> Color32 {
        self.color(&self.muted)
    }
    pub fn accent(&self) -> Color32 {
        self.color(&self.accent)
    }
    pub fn selection(&self) -> Color32 {
        self.color(&self.selection)
    }
    pub fn border(&self) -> Color32 {
        self.color(&self.border)
    }
    pub fn folder(&self) -> Color32 {
        self.color(&self.folder)
    }
    pub fn file(&self) -> Color32 {
        self.color(&self.file)
    }
}

pub fn parse_color(color: &str) -> Option<Color32> {
    let digits = color.strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    let rgb = u32::from_str_radix(digits, 16).ok()?;
    Some(Color32::from_rgb(
        (rgb >> 16) as u8,
        (rgb >> 8) as u8,
        rgb as u8,
    ))
}

impl Theme {
    pub fn shell_kind(&self) -> ShellKind {
        self.shell.kind.unwrap_or(match self.layout {
            Layout::Classic => ShellKind::Classic,
            Layout::Aero => ShellKind::Aero,
            Layout::Modern => ShellKind::Modern,
        })
    }

    pub fn top_components(&self) -> Vec<ChromeComponent> {
        let mut top = self
            .shell
            .top
            .clone()
            .unwrap_or_else(|| match self.shell_kind() {
                ShellKind::Classic | ShellKind::Luna => vec![
                    ChromeComponent::MenuBar,
                    ChromeComponent::Tabs,
                    ChromeComponent::Navigation,
                ],
                ShellKind::Aero | ShellKind::Aqua => vec![
                    ChromeComponent::Tabs,
                    ChromeComponent::Navigation,
                    ChromeComponent::CommandBar,
                ],
                ShellKind::Ribbon | ShellKind::Finder => vec![
                    ChromeComponent::Tabs,
                    ChromeComponent::CommandBar,
                    ChromeComponent::Navigation,
                ],
                ShellKind::Chromeos | ShellKind::Modern => {
                    vec![ChromeComponent::Tabs, ChromeComponent::Navigation]
                }
            });
        // Moving a default component to the lower region does not require
        // copying the entire default top list into a custom theme.
        if self.shell.top.is_none()
            && let Some(bottom) = &self.shell.bottom
        {
            top.retain(|component| !bottom.contains(component));
        }
        top
    }

    pub fn bottom_components(&self) -> Vec<ChromeComponent> {
        self.shell.bottom.clone().unwrap_or_default()
    }

    pub fn sidebar_sections(&self) -> Vec<SidebarSection> {
        self.shell.sidebar.sections.clone().unwrap_or_else(|| {
            if matches!(self.shell_kind(), ShellKind::Aero | ShellKind::Ribbon) {
                vec![
                    SidebarSection::Favorites,
                    SidebarSection::Places,
                    SidebarSection::Volumes,
                ]
            } else {
                vec![
                    SidebarSection::Places,
                    SidebarSection::Favorites,
                    SidebarSection::Volumes,
                ]
            }
        })
    }

    pub fn sidebar_section_mode(&self) -> SidebarSectionMode {
        self.shell.sidebar.mode.unwrap_or(SidebarSectionMode::Flat)
    }

    pub fn sidebar_position(&self) -> SidebarPosition {
        self.shell.sidebar.position.unwrap_or(SidebarPosition::Left)
    }

    pub fn sidebar_width(&self) -> f32 {
        self.shell
            .sidebar
            .width
            .unwrap_or(self.metrics.sidebar_width)
    }

    pub fn preview_position(&self) -> SidebarPosition {
        self.shell
            .preview
            .position
            .unwrap_or(SidebarPosition::Right)
    }

    pub fn preview_width(&self) -> f32 {
        self.shell.preview.width.unwrap_or(300.0)
    }

    pub fn builtin_source(id: &str) -> Option<&'static str> {
        let source = match id {
            "win7" => include_str!("../themes/win7.toml"),
            "xp-luna" => include_str!("../themes/xp-luna.toml"),
            "win98" => include_str!("../themes/win98.toml"),
            "win10" => include_str!("../themes/win10.toml"),
            "frutiger-aero" => include_str!("../themes/frutiger-aero.toml"),
            "chromeos" => include_str!("../themes/chromeos.toml"),
            "macos" => include_str!("../themes/macos.toml"),
            "phantom" => include_str!("../themes/phantom.toml"),
            _ => return None,
        };
        Some(source)
    }

    pub fn builtin(id: &str) -> Option<Self> {
        let mut theme = Self::from_text(Self::builtin_source(id)?).ok()?;
        theme.native = true;
        if crate::system_scheme::cached() == Some(true)
            && let Some(dark) = dark_palette(id)
        {
            theme.palette = dark;
        }
        Some(theme)
    }

    pub fn from_text(source: &str) -> Result<Self, String> {
        if source.len() > MAX_THEME_BYTES as usize {
            return Err("Theme source exceeds 256 KiB limit".into());
        }
        let theme: Self = toml::from_str(source).map_err(|error| error.to_string())?;
        theme.validate()?;
        Ok(theme)
    }

    pub fn from_riceprofile_text(source: &str) -> Result<Self, String> {
        if source.len() > MAX_THEME_BYTES as usize {
            return Err("RiceProfile source exceeds 256 KiB limit".into());
        }
        let profile: RiceProfile = toml::from_str(source).map_err(|error| error.to_string())?;
        if profile.format_version != 1 {
            return Err(format!(
                "Unsupported RiceProfile version: {}",
                profile.format_version
            ));
        }
        if profile.name.trim().is_empty()
            || profile.name.chars().count() > 64
            || profile.name.chars().any(char::is_control)
        {
            return Err("RiceProfile name must be 1–64 printable characters".into());
        }
        let mut theme = Self::builtin(&profile.base_theme).ok_or_else(|| {
            "RiceProfile base_theme is not a supported RiceField theme".to_owned()
        })?;
        for color in [
            Some(&profile.appearance.accent),
            profile.appearance.surface.as_ref(),
            profile.appearance.text.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if parse_color(color).is_none() {
                return Err(format!("Invalid RiceProfile color: {color}"));
            }
        }
        let profile_has_colors = profile.appearance.surface.is_some();
        let appearance = profile.appearance;
        if let Some(surface) = appearance.surface {
            theme.palette.background = surface.clone();
            theme.palette.chrome = surface.clone();
            theme.palette.panel = surface.clone();
            theme.palette.sidebar = surface;
        }
        if let Some(text) = appearance.text {
            theme.palette.text = text.clone();
            theme.palette.muted = text;
        }
        theme.palette.accent = appearance.accent.clone();
        theme.palette.selection = readable_selection(
            &appearance.accent,
            &theme.palette.text,
            &theme.palette.background,
        );
        if profile_has_colors {
            theme.palette.border = appearance.accent;
        }
        theme.name = profile.name;
        theme.validate()?;
        Ok(theme)
    }

    pub fn read_source(path: &Path) -> Result<String, String> {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = options.open(path).map_err(|error| error.to_string())?;
        let metadata = file.metadata().map_err(|error| error.to_string())?;
        if !metadata.is_file() {
            return Err("Theme must be a regular file".into());
        }
        if metadata.len() > MAX_THEME_BYTES {
            return Err("Theme file exceeds 256 KiB limit".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_THEME_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_THEME_BYTES {
            return Err("Theme file exceeds 256 KiB limit".into());
        }
        String::from_utf8(bytes).map_err(|error| error.to_string())
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let source = Self::read_source(path)?;
        // The marker selects a separate, strictly validated schema; an
        // arbitrary full theme is never interpreted as executable input.
        let root: toml::Table = toml::from_str(&source).map_err(|error| error.to_string())?;
        if root.contains_key("format_version") {
            Self::from_riceprofile_text(&source)
        } else {
            Self::from_text(&source)
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err(format!(
                "Unsupported theme schema version: {}",
                self.schema_version
            ));
        }
        let top = self.top_components();
        let bottom = self.bottom_components();
        if top.is_empty() && bottom.is_empty() {
            return Err("Shell must include at least one chrome component".into());
        }
        let mut seen = Vec::new();
        for component in top.iter().chain(bottom.iter()) {
            if seen.contains(component) {
                return Err("A shell component cannot appear in two regions".into());
            }
            seen.push(*component);
        }
        if !seen.contains(&ChromeComponent::Navigation) {
            return Err("Shell must expose the navigation component".into());
        }
        if let Some(sections) = &self.shell.sidebar.sections {
            if sections.is_empty() {
                return Err("Sidebar must contain at least one section".into());
            }
            if sections
                .iter()
                .enumerate()
                .any(|(index, item)| sections[..index].contains(item))
            {
                return Err("Duplicate sidebar sections".into());
            }
        }
        if self
            .shell
            .sidebar
            .width
            .is_some_and(|width| !(120.0..=420.0).contains(&width))
        {
            return Err("Sidebar width outside supported range".into());
        }
        if self
            .shell
            .preview
            .width
            .is_some_and(|width| !(210.0..=520.0).contains(&width))
        {
            return Err("Preview width outside supported range".into());
        }
        if self.id.trim().is_empty() || self.name.trim().is_empty() {
            return Err("Theme id and name must not be empty".into());
        }
        for color in [
            &self.palette.background,
            &self.palette.chrome,
            &self.palette.panel,
            &self.palette.sidebar,
            &self.palette.text,
            &self.palette.muted,
            &self.palette.accent,
            &self.palette.selection,
            &self.palette.border,
            &self.palette.folder,
            &self.palette.file,
        ] {
            if parse_color(color).is_none() {
                return Err(format!("Invalid theme color: {color}"));
            }
        }
        if !(24.0..=80.0).contains(&self.metrics.row_height)
            || !(80.0..=240.0).contains(&self.metrics.tile_width)
            || !(120.0..=420.0).contains(&self.metrics.sidebar_width)
            || !(12.0..=64.0).contains(&self.metrics.icon_size)
        {
            return Err("Theme metrics outside supported range".into());
        }
        Ok(())
    }

    /// A dark surface (light text on it). Decided from the real background colour.
    pub fn is_dark(&self) -> bool {
        relative_luminance(self.palette.background()) < 0.4
    }

    /// Fill for a raised control or hovered cell. Light themes keep their own tint; dark
    /// themes lift the surface with a translucent white so light text stays readable.
    pub fn control_fill(&self, light: Color32, dark_alpha: u8) -> Color32 {
        if self.is_dark() {
            Color32::from_rgba_unmultiplied(255, 255, 255, dark_alpha)
        } else {
            light
        }
    }

    /// Overlay a validated `active-theme.toml` custom palette onto this theme.
    /// Built-in presets (`use_custom_palette == false`) stay completely untouched.
    pub fn apply_active_theme(&mut self, active: &crate::active_theme::ActiveTheme) {
        if !active.use_custom_palette {
            return;
        }
        self.palette.chrome = active.palette.surface.clone();
        self.palette.sidebar = active.palette.surface.clone();
        self.palette.panel = active.palette.surface_alt.clone();
        self.palette.background = active.palette.canvas.clone();
        self.palette.text = active.palette.text.clone();
        self.palette.muted = active.palette.subtle.clone();
        self.palette.accent = active.palette.accent.clone();
        self.palette.selection = active.palette.accent.clone();
        self.palette.border = active.palette.border.clone();
        self.metrics.rounding = active.palette.corner_radius;
        self.native = false;
    }

    pub fn apply(&self, context: &egui::Context) {
        let dark = self.is_dark();
        let mut visuals = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        if dark {
            // Text fields, rename boxes and sliders sit slightly below the panel.
            let base = self.palette.panel();
            visuals.extreme_bg_color = Color32::from_rgb(
                base.r().saturating_sub(10),
                base.g().saturating_sub(10),
                base.b().saturating_sub(10),
            );
            visuals.faint_bg_color = Color32::from_rgba_unmultiplied(255, 255, 255, 8);
        }
        visuals.panel_fill = self.palette.panel();
        visuals.window_fill = self.palette.panel();
        visuals.window_stroke = egui::Stroke::new(1.0, self.palette.border());
        visuals.override_text_color = Some(self.palette.text());
        visuals.selection.bg_fill = self.palette.selection();
        visuals.selection.stroke.color = self.palette.accent();
        visuals.widgets.noninteractive.bg_fill = self.palette.background();
        visuals.widgets.noninteractive.fg_stroke.color = self.palette.text();
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, self.palette.border());
        visuals.widgets.inactive.bg_fill = self.palette.background();
        visuals.widgets.inactive.weak_bg_fill = self.palette.background();
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, self.palette.border());
        visuals.widgets.inactive.fg_stroke.color = self.palette.text();
        visuals.widgets.hovered.bg_fill = self.palette.selection();
        visuals.widgets.hovered.weak_bg_fill = self.palette.selection();
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, self.palette.accent());
        visuals.widgets.hovered.fg_stroke.color = self.palette.text();
        visuals.widgets.active.bg_fill = self.palette.selection();
        visuals.widgets.active.weak_bg_fill = self.palette.selection();
        visuals.widgets.active.bg_stroke = egui::Stroke::new(1.2, self.palette.accent());
        visuals.widgets.active.fg_stroke.color = self.palette.accent();
        visuals.widgets.open.bg_fill = self.palette.selection();
        visuals.widgets.open.weak_bg_fill = self.palette.selection();
        visuals.widgets.noninteractive.corner_radius = self.metrics.rounding.into();
        visuals.widgets.inactive.corner_radius = self.metrics.rounding.into();
        visuals.widgets.hovered.corner_radius = self.metrics.rounding.into();
        visuals.widgets.active.corner_radius = self.metrics.rounding.into();
        visuals.widgets.open.corner_radius = self.metrics.rounding.into();
        if self.id == "phantom" {
            self.apply_phantom(&mut visuals);
        }
        context.set_visuals(visuals);
        crate::app::dress(self, context);
    }
}

impl Theme {
    /// Noir-comic geometry: square corners, hard 1-2 px contours, selections and
    /// active controls filled with the accent under white text.
    fn apply_phantom(&self, visuals: &mut egui::Visuals) {
        let border = self.palette.border();
        let accent = self.palette.accent();
        let hover = Color32::from_rgb(0xff, 0x1f, 0x33);
        let white = Color32::WHITE;
        let zero = egui::CornerRadius::ZERO;
        // Text on accent fills must stay white, so no global text override.
        visuals.override_text_color = None;
        visuals.selection.bg_fill = accent;
        visuals.selection.stroke = egui::Stroke::new(1.0, white);
        visuals.window_corner_radius = zero;
        visuals.menu_corner_radius = zero;
        visuals.window_stroke = egui::Stroke::new(2.0, border);
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, border);
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, self.palette.text());
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, border);
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, self.palette.text());
        let hot = [
            (&mut visuals.widgets.hovered, hover, 2.0),
            (&mut visuals.widgets.active, accent, 2.0),
            (&mut visuals.widgets.open, accent, 2.0),
        ];
        for (widget, fill, width) in hot {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke =
                egui::Stroke::new(width, if self.is_dark() { white } else { border });
            widget.fg_stroke = egui::Stroke::new(1.5, white);
        }
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = zero;
        }
    }
}

/// The accent as a selection fill that keeps `text` readable (WCAG AA, 4.5:1): the accent is
/// moved away from the text colour in small steps until the ratio is met.
fn readable_selection(accent: &str, text: &str, surface: &str) -> String {
    let (Some(accent_color), Some(text_color)) = (parse_color(accent), parse_color(text)) else {
        return accent.to_owned();
    };
    let under = parse_color(surface).unwrap_or(Color32::BLACK);
    let away = if relative_luminance(text_color) > 0.5 {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let mut current = accent_color;
    for step in 0..12 {
        if contrast_ratio(text_color, current, under) >= 4.5 {
            break;
        }
        let t = 0.08 * (step as f32 + 1.0);
        let mix = |a: u8, b: u8| (f32::from(a) * (1.0 - t) + f32::from(b) * t).round() as u8;
        current = Color32::from_rgb(
            mix(accent_color.r(), away.r()),
            mix(accent_color.g(), away.g()),
            mix(accent_color.b(), away.b()),
        );
    }
    format!("#{:02x}{:02x}{:02x}", current.r(), current.g(), current.b())
}

/// WCAG relative luminance of an opaque colour.
pub fn relative_luminance(color: Color32) -> f32 {
    let channel = |value: u8| {
        let c = f32::from(value) / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

/// WCAG contrast ratio of `foreground` over `background` (alpha composited on `under`).
pub fn contrast_ratio(foreground: Color32, background: Color32, under: Color32) -> f32 {
    let over = |top: Color32, bottom: Color32| {
        let a = f32::from(top.a()) / 255.0;
        let mix = |t: u8, b: u8| (f32::from(t) * a + f32::from(b) * (1.0 - a)).round() as u8;
        Color32::from_rgb(
            mix(top.r(), bottom.r()),
            mix(top.g(), bottom.g()),
            mix(top.b(), bottom.b()),
        )
    };
    let back = over(background, under);
    let front = over(foreground, back);
    let (l1, l2) = (relative_luminance(front), relative_luminance(back));
    (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: &str = include_str!("../tests/fixtures/ricebowl-classic-riceprofile-v1.toml");

    #[test]
    fn riceprofile_v1_applies_only_palette_tokens_to_a_real_theme() {
        let theme = Theme::from_riceprofile_text(PROFILE).unwrap();
        let original = Theme::builtin("win7").unwrap();
        assert_eq!(theme.id, original.id);
        assert!(theme.layout == original.layout);
        assert_eq!(theme.metrics.row_height, original.metrics.row_height);
        assert_eq!(theme.name, "RiceBowl: Classic bottom taskbar");
        assert_eq!(theme.palette.background, "#203c59");
        assert_eq!(theme.palette.text, "#f3f7fa");
        assert_eq!(theme.palette.accent, "#4179aa");
        theme.validate().unwrap();
    }

    fn profile(surface: &str, text: &str, accent: &str) -> Theme {
        Theme::from_riceprofile_text(&format!(
            "format_version = 1\nname = \"T\"\nbase_theme = \"macos\"\n\n[appearance]\naccent = \"{accent}\"\nsurface = \"{surface}\"\ntext = \"{text}\"\n"
        ))
        .unwrap()
    }

    #[test]
    fn dark_and_light_profiles_keep_text_readable_on_selection_and_controls() {
        for (surface, text, expect_dark) in
            [("#1e1e1e", "#f5f5f7", true), ("#f5f5f7", "#1d1d1f", false)]
        {
            let theme = profile(surface, text, "#0a84ff");
            assert_eq!(theme.is_dark(), expect_dark);
            let under = theme.palette.background();
            let ink = theme.palette.text();
            // Selected rows: text on the (adjusted) selection fill meets WCAG AA.
            assert!(
                contrast_ratio(ink, theme.palette.selection(), under) >= 4.5,
                "selected text on {surface}"
            );
            // Toolbar capsule, selected segment, hovered control and hovered cell.
            let capsule = theme.control_fill(Color32::from_rgb(232, 234, 238), 26);
            let selected = theme.control_fill(Color32::WHITE, 70);
            let hovered =
                theme.control_fill(Color32::from_rgba_unmultiplied(255, 255, 255, 165), 36);
            let cell = theme.control_fill(Color32::from_rgb(244, 247, 252), 16);
            for (name, fill) in [
                ("capsule", capsule),
                ("selected", selected),
                ("hovered", hovered),
                ("cell", cell),
            ] {
                // The capsule sits under the selected segment, so stack them as painted.
                let under_fill = if name == "selected" {
                    Color32::from_rgb(
                        ((u16::from(under.r()) * 229 + 255 * 26) / 255) as u8,
                        ((u16::from(under.g()) * 229 + 255 * 26) / 255) as u8,
                        ((u16::from(under.b()) * 229 + 255 * 26) / 255) as u8,
                    )
                } else {
                    under
                };
                let ratio = contrast_ratio(ink, fill, if expect_dark { under_fill } else { under });
                assert!(ratio >= 4.5, "{name} on {surface}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn dark_profile_uses_dark_visuals_so_text_fields_are_not_white() {
        let theme = profile("#1e1e1e", "#f5f5f7", "#0a84ff");
        let context = egui::Context::default();
        theme.apply(&context);
        let visuals = context.global_style().visuals.clone();
        assert!(visuals.dark_mode);
        assert!(relative_luminance(visuals.extreme_bg_color) < 0.1);
    }

    #[test]
    fn riceprofile_v1_fails_closed_on_unknown_keys_versions_themes_and_colors() {
        for invalid in [
            PROFILE.replace("format_version = 1", "format_version = 2"),
            PROFILE.replace("base_theme = \"win7\"", "base_theme = \"unknown\""),
            PROFILE.replace("\"#4179aa\"", "\"red;run-command\""),
            PROFILE.replace(
                "text = \"#f3f7fa\"",
                "text = \"#f3f7fa\"\ncommand = \"nope\"",
            ),
            PROFILE.replace("name = \"RiceBowl: Classic bottom taskbar\"", "name = \"\""),
        ] {
            assert!(Theme::from_riceprofile_text(&invalid).is_err());
        }
    }

    #[test]
    fn external_theme_loader_rejects_over_limit_and_non_regular_files() {
        let name = format!(
            "rice-theme-size-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(name);
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_THEME_BYTES + 1).unwrap();
        assert!(Theme::from_file(&path).err().unwrap().contains("256 KiB"));
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(Theme::from_file(&path).is_err());
        fs::remove_dir(&path).unwrap();
    }

    #[test]
    fn colorless_profile_follows_the_desktop_scheme() {
        let source = "format_version = 1\nname = \"T\"\nbase_theme = \"macos\"\n\n[appearance]\naccent = \"#2b6ef2\"\n";
        crate::system_scheme::publish(Some(true));
        let dark = Theme::from_riceprofile_text(source).unwrap();
        crate::system_scheme::publish(Some(false));
        let light = Theme::from_riceprofile_text(source).unwrap();
        crate::system_scheme::publish(None);
        assert!(dark.is_dark() && !light.is_dark());
        assert_eq!(dark.palette.accent, "#2b6ef2");
    }

    #[test]
    fn dark_scheme_gives_win10_and_macos_a_dark_palette_and_leaves_luna_light() {
        // Process-wide cache: set, assert, restore in one test to avoid races.
        crate::system_scheme::publish(Some(true));
        let ten = Theme::builtin("win10").unwrap();
        let mac = Theme::builtin("macos").unwrap();
        let luna = Theme::builtin("xp-luna").unwrap();
        crate::system_scheme::publish(Some(false));
        let ten_light = Theme::builtin("win10").unwrap();
        crate::system_scheme::publish(None);
        assert!(ten.is_dark() && mac.is_dark());
        assert!(!luna.is_dark());
        assert!(!ten_light.is_dark());
        for theme in [&ten, &mac] {
            theme.validate().unwrap();
        }
    }

    #[test]
    fn every_builtin_profile_is_valid() {
        for id in BUILTIN_IDS {
            let theme = Theme::builtin(id).unwrap();
            assert_eq!(theme.id, *id);
            assert_eq!(theme.schema_version, 1);
            assert!(theme.shell.kind.is_some());
            assert!(!theme.top_components().is_empty());
            theme.validate().unwrap();
        }
    }

    #[test]
    fn ricebowl_names_select_only_real_ricefield_profiles() {
        for (name, expected) in [
            ("Windows 98", "win98"),
            ("windows-xp", "xp-luna"),
            ("windows7", "win7"),
            ("Windows_10", "win10"),
            ("Frutiger Aero", "frutiger-aero"),
            ("chrome-os", "chromeos"),
            ("macrice", "macos"),
        ] {
            let selected = ricebowl_id(name);
            assert_eq!(selected, Some(expected));
            assert!(Theme::builtin(selected.unwrap()).is_some());
        }
        assert_eq!(ricebowl_id("custom-generated-rice"), None);
        assert_eq!(ricebowl_id(""), None);
    }

    #[test]
    fn only_released_looks_are_offered_and_all_are_bundled() {
        assert_eq!(RELEASED_IDS, &["win10", "xp-luna", "macos", "phantom"]);
        for id in RELEASED_IDS {
            assert!(BUILTIN_IDS.contains(id));
            assert!(Theme::builtin(id).is_some());
        }
    }

    #[test]
    fn phantom_names_and_palettes_follow_the_spec() {
        for name in ["phantom", "Noir", "noir_comic", "Noir Comic"] {
            assert_eq!(ricebowl_id(name), Some("phantom"));
        }
        let light = Theme::builtin("phantom").unwrap();
        assert_eq!(light.name, "Phantom");
        assert_eq!(light.metrics.rounding, 0);
        assert_eq!(light.palette.background(), parse_color("#f5f5f5").unwrap());
        assert_eq!(light.palette.panel(), parse_color("#ffffff").unwrap());
        assert_eq!(light.palette.border(), parse_color("#0a0a0c").unwrap());
        assert_eq!(light.palette.accent(), parse_color("#d90416").unwrap());
        assert_eq!(light.palette.text(), parse_color("#0a0a0c").unwrap());
        assert_eq!(light.palette.muted(), parse_color("#4a4a52").unwrap());
        assert!(!light.is_dark());
        let dark = dark_palette("phantom").unwrap();
        assert_eq!(dark.background, "#0a0a0c");
        assert_eq!(dark.panel, "#141418");
        assert_eq!(dark.border, "#ffffff");
        assert_eq!(dark.accent, "#d90416");
        assert_eq!(dark.muted, "#b8b8c0");
        assert_eq!(dark.selection, dark.accent);
    }

    #[test]
    fn phantom_visuals_are_square_and_accented() {
        for theme in [Theme::builtin("phantom").unwrap(), {
            let mut theme = Theme::builtin("phantom").unwrap();
            theme.palette = dark_palette("phantom").unwrap();
            theme
        }] {
            let context = egui::Context::default();
            theme.apply(&context);
            let visuals = context.global_style().visuals.clone();
            let zero = egui::CornerRadius::ZERO;
            assert_eq!(visuals.window_corner_radius, zero);
            assert_eq!(visuals.menu_corner_radius, zero);
            assert_eq!(visuals.widgets.inactive.corner_radius, zero);
            assert_eq!(visuals.widgets.active.corner_radius, zero);
            assert_eq!(visuals.selection.bg_fill, theme.palette.accent());
            assert_eq!(visuals.widgets.active.bg_fill, theme.palette.accent());
            assert_eq!(visuals.widgets.active.fg_stroke.color, Color32::WHITE);
            assert_eq!(
                visuals.widgets.hovered.bg_fill,
                Color32::from_rgb(0xff, 0x1f, 0x33)
            );
        }
    }

    #[test]
    fn bad_hex_and_metrics_are_rejected() {
        assert!(parse_color("#GGGGGG").is_none());
        assert!(parse_color("#12345").is_none());
        let mut theme = Theme::builtin("win7").unwrap();
        theme.metrics.row_height = 0.0;
        assert!(theme.validate().is_err());
    }

    #[test]
    fn old_theme_files_keep_their_legacy_layouts() {
        for (id, kind, top) in [
            (
                "win98",
                ShellKind::Classic,
                vec![
                    ChromeComponent::MenuBar,
                    ChromeComponent::Tabs,
                    ChromeComponent::Navigation,
                ],
            ),
            (
                "win7",
                ShellKind::Aero,
                vec![
                    ChromeComponent::Tabs,
                    ChromeComponent::Navigation,
                    ChromeComponent::CommandBar,
                ],
            ),
            (
                "macos",
                ShellKind::Modern,
                vec![ChromeComponent::Tabs, ChromeComponent::Navigation],
            ),
        ] {
            let mut theme = Theme::builtin(id).unwrap();
            theme.shell = ShellConfig::default();
            assert_eq!(theme.shell_kind(), kind);
            assert_eq!(theme.top_components(), top);
        }

        let mut value: toml::Value = toml::from_str(include_str!("../themes/win7.toml")).unwrap();
        let table = value.as_table_mut().unwrap();
        table.remove("schema_version");
        table.remove("shell");
        let old_file: Theme = toml::from_str(&toml::to_string(&value).unwrap()).unwrap();
        assert_eq!(old_file.schema_version, 1);
        assert_eq!(old_file.shell_kind(), ShellKind::Aero);
        old_file.validate().unwrap();
    }

    #[test]
    fn invalid_shell_settings_are_rejected() {
        let mut theme = Theme::builtin("win7").unwrap();
        theme.schema_version = 2;
        assert!(theme.validate().is_err());

        theme.schema_version = 1;
        theme.shell.top = Some(vec![]);
        assert!(theme.validate().is_err());

        theme.shell.top = Some(vec![ChromeComponent::Tabs, ChromeComponent::Tabs]);
        assert!(theme.validate().is_err());

        let bad_component =
            include_str!("../themes/win7.toml").replace("\"command-bar\"", "\"unknown-component\"");
        assert!(toml::from_str::<Theme>(&bad_component).is_err());
    }

    #[test]
    fn explicit_shell_kind_works_without_a_top_list() {
        let mut theme = Theme::builtin("win98").unwrap();
        theme.shell.kind = Some(ShellKind::Finder);
        theme.shell.top = None;
        assert_eq!(
            theme.top_components(),
            vec![
                ChromeComponent::Tabs,
                ChromeComponent::CommandBar,
                ChromeComponent::Navigation,
            ]
        );
    }

    #[test]
    fn custom_sidebar_and_status_bar_are_validated() {
        let source = include_str!("../themes/win7.toml");
        assert_eq!(
            Theme::builtin("win7").unwrap().sidebar_sections(),
            vec![
                SidebarSection::Favorites,
                SidebarSection::Places,
                SidebarSection::Volumes
            ]
        );
        let with_sidebar = format!(
            "{source}\n[shell.sidebar]\nposition = 'right'\nwidth = 280\nsections = ['volumes', 'places']\n"
        );
        let theme: Theme = toml::from_str(&with_sidebar).unwrap();
        assert_eq!(theme.sidebar_position(), SidebarPosition::Right);
        assert_eq!(theme.sidebar_width(), 280.0);
        assert_eq!(
            theme.sidebar_sections(),
            vec![SidebarSection::Volumes, SidebarSection::Places]
        );
        theme.validate().unwrap();

        let mut invalid = theme.clone();
        invalid.shell.sidebar.width = Some(999.0);
        assert!(invalid.validate().is_err());
        invalid.shell.sidebar.width = Some(200.0);
        invalid.shell.sidebar.sections = Some(vec![SidebarSection::Places, SidebarSection::Places]);
        assert!(invalid.validate().is_err());
        invalid.shell.sidebar.sections = Some(Vec::new());
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn finder_sidebar_keeps_standard_places_and_collapsed_locations() {
        let sections = Theme::builtin("macos").unwrap().sidebar_sections();
        assert_eq!(
            sections,
            vec![
                SidebarSection::Places,
                SidebarSection::Favorites,
                SidebarSection::Volumes,
            ]
        );
        for id in BUILTIN_IDS {
            assert!(
                Theme::builtin(id)
                    .unwrap()
                    .sidebar_sections()
                    .contains(&SidebarSection::Places),
                "{id} must expose standard Places",
            );
        }
    }

    #[test]
    fn shell_regions_support_real_layout_recomposition() {
        let mut theme = Theme::builtin("win7").unwrap();
        theme.shell.top = None;
        theme.shell.bottom = Some(vec![ChromeComponent::Tabs, ChromeComponent::CommandBar]);
        assert_eq!(theme.top_components(), vec![ChromeComponent::Navigation]);
        assert_eq!(
            theme.bottom_components(),
            vec![ChromeComponent::Tabs, ChromeComponent::CommandBar]
        );
        theme.validate().unwrap();

        // A bottom-only shell can place navigation below its file listing.
        theme.shell.top = Some(Vec::new());
        theme.shell.bottom = Some(vec![ChromeComponent::Navigation]);
        theme.validate().unwrap();
    }

    #[test]
    fn shell_regions_reject_duplicate_or_missing_navigation() {
        let mut theme = Theme::builtin("win10").unwrap();
        theme.shell.bottom = Some(vec![ChromeComponent::Navigation]);
        assert!(theme.validate().is_err());

        theme.shell.top = Some(vec![ChromeComponent::Tabs]);
        theme.shell.bottom = Some(vec![ChromeComponent::CommandBar]);
        assert!(theme.validate().is_err());

        theme.shell.bottom = Some(vec![ChromeComponent::Navigation]);
        theme.validate().unwrap();
    }

    #[test]
    fn invalid_or_unknown_shell_regions_fail_instead_of_being_ignored() {
        let source = include_str!("../themes/win7.toml");
        let unsupported = source.replace(
            "top = [\"tabs\", \"navigation\", \"command-bar\"]",
            "left-dock = ['navigation']",
        );
        assert!(toml::from_str::<Theme>(&unsupported).is_err());
        let impossible_preview =
            format!("{source}\n[shell.preview]\nwidth = 330\nposition = 'center'\n");
        assert!(toml::from_str::<Theme>(&impossible_preview).is_err());
    }

    #[test]
    fn preview_and_task_shelf_are_composable() {
        let mut theme = Theme::builtin("xp-luna").unwrap();
        theme.shell.preview.position = Some(SidebarPosition::Left);
        theme.shell.preview.width = Some(320.0);
        assert_eq!(theme.preview_position(), SidebarPosition::Left);
        assert_eq!(theme.preview_width(), 320.0);
        assert!(theme.sidebar_sections().contains(&SidebarSection::Tasks));
        assert_eq!(
            theme.sidebar_section_mode(),
            SidebarSectionMode::Collapsible
        );
        theme.validate().unwrap();

        theme.shell.preview.width = Some(190.0);
        assert!(theme.validate().is_err());
    }

    #[test]
    fn sidebar_section_mode_is_skin_specific_and_backwards_compatible() {
        let win7 = Theme::builtin("win7").unwrap();
        assert_eq!(win7.sidebar_section_mode(), SidebarSectionMode::Flat);
        let luna = Theme::builtin("xp-luna").unwrap();
        assert_eq!(luna.sidebar_section_mode(), SidebarSectionMode::Collapsible);

        let source = include_str!("../themes/win7.toml");
        let unknown = format!("{source}\n[shell.sidebar]\nmode = 'floating'\n");
        assert!(toml::from_str::<Theme>(&unknown).is_err());
    }

    #[test]
    fn bundled_rices_have_distinct_component_regions() {
        let xp = Theme::builtin("xp-luna").unwrap();
        let win10 = Theme::builtin("win10").unwrap();
        let frutiger = Theme::builtin("frutiger-aero").unwrap();
        assert!(xp.sidebar_sections().contains(&SidebarSection::Tasks));
        assert!(!win10.sidebar_sections().contains(&SidebarSection::Tasks));
        assert!(
            win10
                .top_components()
                .contains(&ChromeComponent::CommandBar)
        );
        assert!(
            !frutiger
                .top_components()
                .contains(&ChromeComponent::CommandBar)
        );
        assert_eq!(
            frutiger.bottom_components(),
            vec![ChromeComponent::CommandBar]
        );
    }

    #[test]
    fn win98_win7_and_macos_use_distinct_structural_shells() {
        let themes = ["win98", "win7", "macos"].map(|id| Theme::builtin(id).unwrap());
        for theme in &themes {
            theme.validate().unwrap();
            let top = theme.top_components();
            let bottom = theme.bottom_components();
            let navigation = top
                .iter()
                .chain(bottom.iter())
                .filter(|component| **component == ChromeComponent::Navigation)
                .count();
            assert_eq!(navigation, 1);
        }
        for left in 0..themes.len() {
            for right in (left + 1)..themes.len() {
                assert_ne!(themes[left].shell_kind(), themes[right].shell_kind());
                assert_ne!(
                    themes[left].top_components(),
                    themes[right].top_components()
                );
            }
        }
    }
}
