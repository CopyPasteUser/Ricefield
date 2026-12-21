//! Phantom: a noir-comic file manager. Black chrome with hard white strokes,
//! red slanted banners and a bright white file area. Everything is painted
//! from polygons and text; there are no bitmaps, and every control ends in the
//! same commands the other shells use.

use super::*;

const TITLE: f32 = 56.0;
const MENU: f32 = 28.0;
const NAV: f32 = 72.0;
const ACTIONS: f32 = 46.0;
const STATUS: f32 = 30.0;
/// Horizontal lean of every slanted shape.
const SKEW: f32 = 8.0;
const WHITE: Color32 = Color32::WHITE;
const DISABLED_FILL: Color32 = rgb(0x2e2e33);
const DISABLED_INK: Color32 = rgb(0x8a8a92);

/// The row of the sidebar that shows the current folder. It is painted last,
/// above the file area, because its banner reaches past the sidebar edge.
#[derive(Clone, Debug)]
pub(super) struct ActiveRow {
    rect: Rect,
    clip: Rect,
    glyph: String,
    label: String,
}

// --- Geometry (pure, tested) -------------------------------------------------

/// Parallelogram leaning to the right: the top edge is shifted by `skew`.
pub(super) fn slant(rect: Rect, skew: f32) -> [Pos2; 4] {
    let skew = skew.clamp(0.0, rect.width() * 0.34);
    [
        pos2(rect.left() + skew, rect.top()),
        pos2(rect.right(), rect.top()),
        pos2(rect.right() - skew, rect.bottom()),
        pos2(rect.left(), rect.bottom()),
    ]
}

/// Five-point star: ten vertices, tips first, inner radius 0.42 of the outer.
pub(super) fn star(center: Pos2, radius: f32) -> [Pos2; 10] {
    std::array::from_fn(|index| {
        let angle = (-90.0 + 36.0 * index as f32).to_radians();
        let r = if index % 2 == 0 {
            radius
        } else {
            radius * 0.42
        };
        center + vec2(angle.cos(), angle.sin()) * r
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Heading {
    Left,
    Right,
    Up,
}

/// A chunky arrow as two convex parts (shaft and head) that overlap, so the
/// pair can be outlined without a line across the joint.
pub(super) fn arrow(rect: Rect, heading: Heading) -> [Vec<Pos2>; 2] {
    let map = |points: &[(f32, f32)]| -> Vec<Pos2> {
        points
            .iter()
            .map(|&(u, v)| match heading {
                Heading::Right => pos2(
                    rect.left() + u * rect.width(),
                    rect.top() + v * rect.height(),
                ),
                Heading::Left => pos2(
                    rect.left() + (1.0 - u) * rect.width(),
                    rect.top() + v * rect.height(),
                ),
                Heading::Up => pos2(
                    rect.left() + v * rect.width(),
                    rect.top() + (1.0 - u) * rect.height(),
                ),
            })
            .collect()
    };
    [
        map(&[(0.0, 0.3), (0.58, 0.3), (0.58, 0.7), (0.0, 0.7)]),
        map(&[(0.42, 0.0), (1.0, 0.5), (0.42, 1.0)]),
    ]
}

/// Whether a closed polygon is convex (egui fills only convex shapes).
#[cfg(test)]
fn is_convex(points: &[Pos2]) -> bool {
    let mut sign = 0.0_f32;
    for index in 0..points.len() {
        let (a, b, c) = (
            points[index],
            points[(index + 1) % points.len()],
            points[(index + 2) % points.len()],
        );
        let cross = (b - a).x * (c - b).y - (b - a).y * (c - b).x;
        if cross.abs() < 1e-4 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

/// Outlined comic shape made of convex parts: all outlines first, then all
/// fills, so the seams between parts stay clean.
fn comic(painter: &Painter, parts: &[Vec<Pos2>], fill: Color32, outline: Color32, width: f32) {
    for part in parts {
        painter.add(egui::Shape::convex_polygon(
            part.clone(),
            Color32::TRANSPARENT,
            Stroke::new(width * 2.0, outline),
        ));
    }
    for part in parts {
        painter.add(egui::Shape::convex_polygon(
            part.clone(),
            fill,
            Stroke::NONE,
        ));
    }
}

fn paint_star(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let points = star(center, radius);
    for tip in (0..10).step_by(2) {
        painter.add(egui::Shape::convex_polygon(
            vec![points[(tip + 9) % 10], points[tip], points[(tip + 1) % 10]],
            color,
            Stroke::NONE,
        ));
    }
    painter.add(egui::Shape::convex_polygon(
        vec![points[1], points[3], points[5], points[7], points[9]],
        color,
        Stroke::NONE,
    ));
}

fn slanted(painter: &Painter, rect: Rect, skew: f32, fill: Color32, stroke: Stroke) {
    painter.add(egui::Shape::convex_polygon(
        slant(rect, skew).to_vec(),
        fill,
        stroke,
    ));
}

/// Red ring around a slanted shape that has the keyboard focus.
fn focus_ring(painter: &Painter, rect: Rect, skew: f32) {
    slanted(
        painter,
        rect.expand(3.0),
        skew,
        Color32::TRANSPARENT,
        Stroke::new(2.0, PH_RED_HOVER),
    );
}

/// Text in capitals, as every heading, tab and button of Phantom is set.
pub(super) fn caps(label: &str) -> String {
    label.to_uppercase()
}

// --- File pictures -------------------------------------------------------------

/// Symbol on the front of a folder, picked from the folder's own name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Glyph {
    Photo,
    Note,
    Film,
    Code,
    Star,
}

/// What the picture of an entry shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Picture {
    Folder(Glyph),
    Photo,
    Cassette,
    Clip,
    Papers,
    Notepad,
    Box,
    Sheet,
}

pub(super) fn folder_glyph(name: &str) -> Glyph {
    let lower = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if has(&["picture", "photo", "image", "wallpaper", "screenshot"]) {
        Glyph::Photo
    } else if has(&["music", "audio", "sound", "song", "podcast"]) {
        Glyph::Note
    } else if has(&["video", "movie", "film", "clip"]) {
        Glyph::Film
    } else if lower == "src"
        || lower == "bin"
        || lower == ".git"
        || has(&["script", "code", "source", "projects", "dev"])
    {
        Glyph::Code
    } else {
        Glyph::Star
    }
}

/// Picture for an entry: `folder` is its name when it is a directory and
/// `picture` the kind from `entry_picture`.
pub(super) fn picture_for(folder: Option<&str>, picture: &str) -> Picture {
    if let Some(name) = folder {
        return Picture::Folder(folder_glyph(name));
    }
    match picture {
        "image" => Picture::Photo,
        "audio" => Picture::Cassette,
        "video" => Picture::Clip,
        "pdf" | "writing" | "sheet" | "slides" => Picture::Papers,
        "text" => Picture::Notepad,
        "archive" => Picture::Box,
        _ => Picture::Sheet,
    }
}

fn shifted(parts: &[Vec<Pos2>], by: Vec2) -> Vec<Vec<Pos2>> {
    parts
        .iter()
        .map(|part| part.iter().map(|point| *point + by).collect())
        .collect()
}

/// Comic shape with a hard black shadow offset down and to the right.
fn shadowed(
    painter: &Painter,
    parts: &[Vec<Pos2>],
    fill: Color32,
    outline: Color32,
    width: f32,
    shadow: f32,
) {
    let dropped = shifted(parts, vec2(shadow, shadow));
    comic(painter, &dropped, PH_BLACK, PH_BLACK, width);
    comic(painter, parts, fill, outline, width);
}

fn quad(a: Pos2, b: Pos2) -> Vec<Pos2> {
    vec![a, pos2(b.x, a.y), b, pos2(a.x, b.y)]
}

/// Load a PNG strictly from the Phantom 48-icon pack (`assets/icons/phantom/`).
pub(super) fn draw_sheet_icon(painter: &Painter, area: Rect, name: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static CACHE: OnceLock<Mutex<HashMap<String, Option<egui::TextureHandle>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = match cache.lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let tex = if let Some(existing) = guard.get(name) {
        existing.clone()
    } else {
        let candidates = [
            std::path::PathBuf::from("/usr/lib/ricebowl-wayland/assets/icons/phantom").join(name),
            std::path::PathBuf::from("/home/simon/Ricebowl/assets/icons/phantom").join(name),
        ];
        let loaded = candidates
            .into_iter()
            .find(|p| p.is_file())
            .and_then(|p| image::open(p).ok())
            .map(|img| {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                painter.ctx().load_texture(
                    format!("phantom-icon-{name}"),
                    color_image,
                    egui::TextureOptions::LINEAR,
                )
            });
        guard.insert(name.to_owned(), loaded.clone());
        loaded
    };
    drop(guard);
    if let Some(handle) = tex {
        let side = area.width().min(area.height());
        let square = Rect::from_center_size(area.center(), vec2(side, side));
        painter.image(
            handle.id(),
            square,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        return true;
    }
    false
}

fn sheet_name_for_glyph(glyph: &str) -> &'static str {
    let g = glyph.to_ascii_lowercase();
    if g.contains("home") || g.contains("desktop") {
        "app_home.png"
    } else if g.contains("document") {
        "folder_documents.png"
    } else if g.contains("download") {
        "folder_downloads.png"
    } else if g.contains("picture") || g.contains("image") {
        "folder_pictures.png"
    } else if g.contains("music") || g.contains("audio") {
        "folder_music.png"
    } else if g.contains("video") {
        "folder_videos.png"
    } else if g.contains("trash") || g.contains("bin") {
        "app_trash_empty.png"
    } else if g.contains("computer") || g.contains("monitor") {
        "app_sys_monitor.png"
    } else if g.contains("external") || g.contains("usb") || g.contains("removable") {
        "app_store.png"
    } else if g.contains("server") || g.contains("network") {
        "app_browser.png"
    } else if g.contains("drive") || g.contains("disk") {
        "app_file_manager.png"
    } else {
        "folder_default.png"
    }
}

fn sheet_name_for_picture(kind: Picture) -> &'static str {
    match kind {
        Picture::Folder(Glyph::Photo) => "folder_pictures.png",
        Picture::Folder(Glyph::Note) => "folder_music.png",
        Picture::Folder(Glyph::Film) => "folder_videos.png",
        Picture::Folder(Glyph::Code) => "folder_code.png",
        Picture::Folder(Glyph::Star) => "folder_default.png",
        Picture::Photo => "file_png.png",
        Picture::Cassette => "file_mp3.png",
        Picture::Clip => "file_mp4.png",
        Picture::Papers => "file_pdf.png",
        Picture::Notepad => "file_txt.png",
        Picture::Box => "file_zip.png",
        Picture::Sheet => "file_conf.png",
    }
}

/// Comic picture of a folder or file inside `area`; `faded` for cut and
/// hidden entries.
pub(super) fn entry_icon(painter: &Painter, area: Rect, kind: Picture, symlink: bool, faded: bool) {
    let mut painter = painter.clone();
    if faded {
        painter.multiply_opacity(0.5);
    }
    let side = area.width().min(area.height());
    let square = Rect::from_center_size(area.center(), vec2(side, side));
    let at = |u: f32, v: f32| pos2(square.left() + u * side, square.top() + v * side);
    if !draw_sheet_icon(&painter, area, sheet_name_for_picture(kind)) {
        if side >= 40.0 {
            rich_icon(&painter, side, &at, kind);
        } else {
            simple_icon(&painter, side, &at, kind);
        }
    }
    let line = (side / 28.0).clamp(1.0, 3.0);
    if symlink {
        let badge = vec![at(0.0, 1.0), at(0.34, 1.0), at(0.0, 0.62)];
        comic(&painter, &[badge], PH_RED, PH_BLACK, line);
    }
}

fn simple_icon(painter: &Painter, side: f32, at: &dyn Fn(f32, f32) -> Pos2, kind: Picture) {
    let line = (side / 28.0).clamp(1.0, 2.0);
    if matches!(kind, Picture::Folder(_)) {
        let tab = vec![at(0.04, 0.2), at(0.38, 0.2), at(0.47, 0.34), at(0.04, 0.34)];
        let back = vec![at(0.04, 0.3), at(0.96, 0.3), at(0.96, 0.86), at(0.04, 0.86)];
        comic(painter, &[tab, back], PH_RED, PH_BLACK, line);
        let front = vec![
            at(0.04, 0.86),
            at(0.15, 0.46),
            at(0.98, 0.46),
            at(0.87, 0.86),
        ];
        comic(painter, &[front], PH_BLACK, PH_BLACK, line);
        if side >= 20.0 {
            paint_star(painter, at(0.54, 0.66), side * 0.12, WHITE);
        }
    } else {
        let sheet = vec![
            at(0.18, 0.06),
            at(0.62, 0.06),
            at(0.86, 0.3),
            at(0.86, 0.94),
            at(0.18, 0.94),
        ];
        comic(painter, &[sheet], PH_BLACK, PH_BLACK, line);
        let fold = vec![at(0.62, 0.06), at(0.86, 0.3), at(0.62, 0.3)];
        comic(painter, &[fold], PH_RED, PH_BLACK, line);
        if side >= 20.0 {
            for row in [0.5, 0.64, 0.78] {
                painter.hline(
                    at(0.3, row).x..=at(0.74, row).x,
                    at(0.3, row).y,
                    Stroke::new(line, WHITE),
                );
            }
        }
    }
}

fn rich_icon(painter: &Painter, side: f32, at: &dyn Fn(f32, f32) -> Pos2, kind: Picture) {
    let line = (side / 30.0).clamp(1.5, 3.5);
    let drop = side * 0.045;
    let ink = Stroke::new(line, PH_BLACK);
    let rect = |a: (f32, f32), b: (f32, f32)| quad(at(a.0, a.1), at(b.0, b.1));
    match kind {
        Picture::Folder(glyph) => {
            // Red outer outline around the black body, as in a comic panel.
            let tab = vec![
                at(0.05, 0.14),
                at(0.40, 0.14),
                at(0.50, 0.30),
                at(0.05, 0.30),
            ];
            let back = rect((0.05, 0.26), (0.95, 0.88));
            shadowed(painter, &[tab, back], PH_RED, PH_BLACK, line, drop);
            let front = vec![
                at(0.05, 0.88),
                at(0.15, 0.40),
                at(0.97, 0.40),
                at(0.87, 0.88),
            ];
            comic(painter, &[front], PH_BLACK, PH_RED, line);
            painter.hline(
                at(0.17, 0.44).x..=at(0.93, 0.44).x,
                at(0.17, 0.44).y,
                Stroke::new(line, WHITE),
            );
            let c = at(0.52, 0.66);
            let unit = side * 0.1;
            let white = Stroke::new(line * 1.2, WHITE);
            match glyph {
                Glyph::Star => paint_star(painter, c, unit * 1.6, WHITE),
                Glyph::Photo => {
                    for (a, b, d) in [(-1.4, 0.0, 1.2), (0.1, 1.5, 1.3)] {
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                c + vec2(a * unit, unit),
                                c + vec2((a + b) * 0.5 * unit + 0.4 * unit, -d * unit),
                                c + vec2((b + 1.0) * unit, unit),
                            ],
                            WHITE,
                            Stroke::NONE,
                        ));
                    }
                    painter.circle_filled(c + vec2(1.1 * unit, -0.9 * unit), unit * 0.35, WHITE);
                }
                Glyph::Note => {
                    for dx in [-0.9, 1.0] {
                        painter.circle_filled(c + vec2(dx * unit, unit), unit * 0.55, WHITE);
                        painter.line_segment(
                            [
                                c + vec2((dx + 0.5) * unit, unit),
                                c + vec2((dx + 0.5) * unit, -1.3 * unit),
                            ],
                            white,
                        );
                    }
                    painter.line_segment(
                        [
                            c + vec2(-0.4 * unit, -1.3 * unit),
                            c + vec2(1.5 * unit, -1.3 * unit),
                        ],
                        Stroke::new(line * 2.0, WHITE),
                    );
                }
                Glyph::Film => {
                    let frame = Rect::from_center_size(c, vec2(unit * 3.6, unit * 2.6));
                    painter.rect_stroke(frame, 0.0, white, StrokeKind::Middle);
                    for index in 0..4 {
                        let x = frame.left() + unit * (0.3 + 0.9 * index as f32);
                        for y in [frame.top() - unit * 0.1, frame.bottom() - unit * 0.3] {
                            painter.rect_filled(
                                Rect::from_min_size(pos2(x, y), vec2(unit * 0.4, unit * 0.4)),
                                0.0,
                                WHITE,
                            );
                        }
                    }
                    painter.add(egui::Shape::convex_polygon(
                        vec![
                            c + vec2(-0.5 * unit, -0.6 * unit),
                            c + vec2(0.7 * unit, 0.0),
                            c + vec2(-0.5 * unit, 0.6 * unit),
                        ],
                        WHITE,
                        Stroke::NONE,
                    ));
                }
                Glyph::Code => {
                    painter.text(
                        c,
                        Align2::CENTER_CENTER,
                        "</>",
                        FontId::new(side * 0.22, bold_family()),
                        WHITE,
                    );
                }
            }
        }
        Picture::Photo => {
            let outer = rect((0.1, 0.14), (0.9, 0.88));
            shadowed(painter, &[outer], PH_RED, PH_BLACK, line, drop);
            comic(
                painter,
                &[rect((0.19, 0.23), (0.81, 0.79))],
                WHITE,
                PH_BLACK,
                line,
            );
            for part in [
                vec![at(0.22, 0.79), at(0.42, 0.45), at(0.6, 0.79)],
                vec![at(0.5, 0.79), at(0.66, 0.56), at(0.81, 0.79)],
            ] {
                painter.add(egui::Shape::convex_polygon(part, PH_BLACK, Stroke::NONE));
            }
            painter.circle_filled(at(0.68, 0.36), side * 0.06, PH_RED);
        }
        Picture::Cassette => {
            let body = rect((0.06, 0.2), (0.94, 0.82));
            shadowed(painter, &[body], PH_BLACK, PH_RED, line * 1.4, drop);
            comic(
                painter,
                &[rect((0.16, 0.28), (0.84, 0.54))],
                WHITE,
                PH_BLACK,
                line * 0.8,
            );
            painter.hline(
                at(0.22, 0.4).x..=at(0.78, 0.4).x,
                at(0.22, 0.4).y,
                Stroke::new(line, PH_RED),
            );
            for x in [0.34, 0.66] {
                painter.circle_filled(at(x, 0.68), side * 0.07, WHITE);
                painter.circle_filled(at(x, 0.68), side * 0.03, PH_BLACK);
            }
        }
        Picture::Clip => {
            let body = rect((0.08, 0.2), (0.92, 0.8));
            shadowed(painter, &[body], PH_BLACK, PH_RED, line * 1.4, drop);
            for index in 0..5 {
                let x = 0.14 + 0.15 * index as f32;
                for y in [0.24, 0.72] {
                    painter.rect_filled(
                        Rect::from_min_size(at(x, y), vec2(side * 0.07, side * 0.05)),
                        0.0,
                        WHITE,
                    );
                }
            }
            painter.add(egui::Shape::convex_polygon(
                vec![at(0.42, 0.34), at(0.62, 0.5), at(0.42, 0.66)],
                PH_RED,
                Stroke::NONE,
            ));
        }
        Picture::Papers => {
            let back = vec![
                at(0.26, 0.08),
                at(0.86, 0.08),
                at(0.86, 0.84),
                at(0.26, 0.84),
            ];
            shadowed(painter, &[back], WHITE, PH_RED, line, drop);
            comic(
                painter,
                &[rect((0.14, 0.16), (0.74, 0.94))],
                WHITE,
                PH_BLACK,
                line,
            );
            painter.rect_filled(
                Rect::from_min_max(at(0.2, 0.22), at(0.52, 0.29)),
                0.0,
                PH_RED,
            );
            for row in [0.38, 0.47, 0.56] {
                painter.hline(at(0.2, row).x..=at(0.68, row).x, at(0.2, row).y, ink);
            }
            painter.rect_stroke(
                Rect::from_min_max(at(0.42, 0.66), at(0.68, 0.84)),
                0.0,
                Stroke::new(line, PH_RED),
                StrokeKind::Middle,
            );
            painter.hline(
                at(0.46, 0.75).x..=at(0.64, 0.75).x,
                at(0.46, 0.75).y,
                Stroke::new(line, PH_RED),
            );
        }
        Picture::Notepad => {
            let sheet = vec![
                at(0.12, 0.08),
                at(0.72, 0.08),
                at(0.72, 0.94),
                at(0.12, 0.94),
            ];
            shadowed(painter, &[sheet], WHITE, PH_BLACK, line, drop);
            for row in [0.22, 0.34, 0.46, 0.58] {
                painter.hline(at(0.2, row).x..=at(0.64, row).x, at(0.2, row).y, ink);
            }
            let (from, to) = (at(0.5, 0.78), at(0.9, 0.34));
            painter.line_segment([from, to], Stroke::new(side * 0.12 + line * 2.0, PH_BLACK));
            painter.line_segment([from, to], Stroke::new(side * 0.12, PH_RED));
            painter.add(egui::Shape::convex_polygon(
                vec![at(0.42, 0.9), at(0.46, 0.74), at(0.56, 0.82)],
                PH_BLACK,
                Stroke::NONE,
            ));
        }
        Picture::Box => {
            let lid = rect((0.08, 0.2), (0.92, 0.42));
            let base = rect((0.14, 0.4), (0.86, 0.9));
            shadowed(painter, &[base, lid], PH_RED, PH_BLACK, line, drop);
            comic(
                painter,
                &[rect((0.08, 0.2), (0.92, 0.42))],
                PH_BLACK,
                PH_BLACK,
                line,
            );
            comic(
                painter,
                &[rect((0.4, 0.5), (0.6, 0.62))],
                WHITE,
                PH_BLACK,
                line * 0.8,
            );
        }
        Picture::Sheet => {
            let tall = rect((0.18, 0.06), (0.62, 0.94));
            let wide = rect((0.18, 0.3), (0.86, 0.94));
            shadowed(painter, &[tall, wide], PH_BLACK, PH_BLACK, line, drop);
            let fold = vec![at(0.62, 0.06), at(0.86, 0.3), at(0.62, 0.3)];
            comic(painter, &[fold], PH_RED, PH_BLACK, line);
            for row in [0.5, 0.64, 0.78] {
                painter.hline(
                    at(0.3, row).x..=at(0.74, row).x,
                    at(0.3, row).y,
                    Stroke::new(line, WHITE),
                );
            }
        }
    }
}

/// Real thumbnails keep their pixels and get a black mat and a white frame.
pub(super) fn framed_thumbnail(
    painter: &Painter,
    texture: egui::TextureId,
    image: Rect,
    faded: bool,
) {
    let tint = if faded {
        Color32::from_white_alpha(128)
    } else {
        WHITE
    };
    painter.rect_filled(image.expand(3.0), 0.0, PH_BLACK);
    painter.image(
        texture,
        image,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        tint,
    );
    painter.rect_stroke(
        image.expand(3.0),
        0.0,
        Stroke::new(2.0, WHITE),
        StrokeKind::Outside,
    );
}

/// Red slanted banner behind the label of the selected entry.
pub(super) fn selection_banner(painter: &Painter, rect: Rect) {
    slanted(painter, rect, SKEW * 0.75, PH_RED, Stroke::NONE);
}

/// Hover mark of an entry: a thin slanted red outline.
pub(super) fn hover_outline(painter: &Painter, rect: Rect) {
    slanted(
        painter,
        rect,
        SKEW * 0.75,
        Color32::TRANSPARENT,
        Stroke::new(2.0, PH_RED_HOVER),
    );
}

// --- Window --------------------------------------------------------------------

/// Darker red dots that fade in towards the right of a red band.
fn halftone(painter: &Painter, area: Rect) {
    let dots = rgb(0x9e0310);
    let step = 9.0;
    let columns = (area.width() / step) as usize;
    let rows = (area.height() / step) as usize;
    for row in 0..rows {
        for column in 0..columns {
            let t = column as f32 / columns.max(1) as f32;
            let radius = 0.3 + 2.0 * t;
            if radius < 0.9 {
                continue;
            }
            let shift = if row % 2 == 0 { 0.0 } else { step * 0.5 };
            painter.circle_filled(
                pos2(
                    area.left() + column as f32 * step + shift,
                    area.top() + row as f32 * step + step * 0.5,
                ),
                radius,
                dots,
            );
        }
    }
}

/// White star with a black rim, as the small marks of the mockup.
fn rimmed_star(painter: &Painter, center: Pos2, radius: f32) {
    paint_star(painter, center, radius + 3.0, PH_BLACK);
    paint_star(painter, center, radius, WHITE);
}

impl Explorer {
    pub(super) fn phantom_shell(&mut self, ui: &mut Ui, look: &Look) {
        let full = ui.ctx().content_rect();
        self.native.phantom_active = None;
        let bar = |id: &'static str, height: f32, fill: Color32| {
            egui::Panel::top(id)
                .exact_size(height)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(fill))
        };
        bar("ph_title", TITLE, PH_RED).show(ui, |ui| self.phantom_title(ui, look));
        bar("ph_menu", MENU, PH_BLACK).show(ui, |ui| self.phantom_menu_bar(ui, look));
        bar("ph_nav", NAV, PH_RED).show(ui, |ui| self.phantom_navigation(ui, look));
        // The sidebar starts under the red band and runs to the window bottom;
        // the status line only spans the file column.
        if self.config.show_sidebar && full.width() > 560.0 {
            egui::Panel::left("ph_sidebar")
                .resizable(true)
                .default_size(if full.width() < 1000.0 { 210.0 } else { 250.0 })
                .size_range(150.0..=420.0)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(PH_BLACK))
                .show(ui, |ui| self.phantom_sidebar(ui, look));
        }
        egui::Panel::bottom("ph_status")
            .exact_size(STATUS)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(PH_BLACK))
            .show(ui, |ui| self.phantom_status(ui, look));
        // The action buttons are painted last, over the edge of the white panel.
        let actions = egui::Panel::top("ph_actions")
            .exact_size(ACTIONS)
            .show_separator_line(false)
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let (red, white) = rect.split_top_bottom_at_fraction(0.5);
                ui.painter().rect_filled(red, 0.0, PH_RED);
                ui.painter().rect_filled(white, 0.0, WHITE);
                rect
            })
            .inner;
        self.native_tabs(ui, look);
        self.recovery_banner(ui);
        self.transfer_strip(ui);
        self.preview_panel(ui);
        let area = ui.available_rect_before_wrap();
        self.native_main(ui, look);
        let panel = Rect::from_min_max(pos2(area.left(), actions.center().y), area.max);
        ui.painter()
            .rect_stroke(panel, 0.0, Stroke::new(3.0, PH_RED), StrokeKind::Inside);
        ui.painter().rect_stroke(
            panel.shrink(3.0),
            0.0,
            Stroke::new(3.0, PH_BLACK),
            StrokeKind::Inside,
        );
        self.phantom_actions(ui, actions);
        self.phantom_active_row(ui);
        if !ui.input(maximized) {
            let painter = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Background,
                egui::Id::unique("ph_frame"),
            ));
            painter.rect_stroke(full, 0.0, Stroke::new(2.0, PH_BLACK), StrokeKind::Inside);
            painter.rect_stroke(
                full.shrink(2.0),
                0.0,
                Stroke::new(3.0, WHITE),
                StrokeKind::Inside,
            );
        }
    }

    /// The banner of the active sidebar row, above everything of the page.
    fn phantom_active_row(&mut self, ui: &Ui) {
        let Some(row) = self.native.phantom_active.take() else {
            return;
        };
        let painter = ui
            .ctx()
            .layer_painter(egui::LayerId::new(
                egui::Order::Background,
                egui::Id::unique("ph_active_row"),
            ))
            .with_clip_rect(row.clip);
        let banner = Rect::from_min_max(
            pos2(row.rect.left() - 4.0, row.rect.top() - 2.0),
            pos2(row.rect.right() + 40.0, row.rect.bottom() + 2.0),
        );
        slanted(&painter, banner, SKEW, PH_RED, Stroke::new(2.0, WHITE));
        let middle = banner.center().y;
        shell_art::paint(
            &painter,
            &row.glyph,
            Rect::from_center_size(pos2(banner.left() + 28.0, middle), vec2(16.0, 16.0)),
            WHITE,
        );
        text(
            &painter,
            pos2(banner.left() + 46.0, middle),
            Align2::LEFT_CENTER,
            &row.label,
            FontId::new(13.0, bold_family()),
            WHITE,
            banner.width() - 46.0 - 44.0,
        );
        rimmed_star(&painter, pos2(banner.right() - 20.0, middle), 11.0);
    }

    // --- Title and menu bar ---

    fn phantom_title(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        self.title_area(ui, look, rect.shrink2(vec2(6.0, 0.0)), "title");
        let painter = ui.painter().clone();
        let large = ui.input(maximized);
        let middle = rect.center().y;
        // Window controls on the red band: a bar, a square and a large cross.
        let mut right = rect.right() - 14.0;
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
            let area = Rect::from_min_size(pos2(right - 40.0, middle - 22.0), vec2(40.0, 44.0));
            right -= 46.0;
            let response = hot(ui, area, ("window", index), name, true).on_hover_text(name);
            if response.has_focus() {
                painter.rect_stroke(area, 0.0, Stroke::new(2.0, PH_BLACK), StrokeKind::Inside);
            }
            let c = area.center();
            let lit = response.hovered();
            let ink = if lit { PH_BLACK } else { WHITE };
            match command {
                WindowCommand::Minimize => {
                    let (a, b) = (c + vec2(-11.0, 9.0), c + vec2(11.0, 9.0));
                    painter.line_segment([a, b], Stroke::new(8.0, PH_BLACK));
                    painter.line_segment([a, b], Stroke::new(4.0, ink));
                }
                WindowCommand::Maximize => {
                    let square = Rect::from_center_size(c, vec2(22.0, 20.0));
                    painter.rect_stroke(
                        square,
                        0.0,
                        Stroke::new(8.0, PH_BLACK),
                        StrokeKind::Middle,
                    );
                    painter.rect_stroke(square, 0.0, Stroke::new(4.0, ink), StrokeKind::Middle);
                }
                WindowCommand::Close => {
                    for side in [-1.0, 1.0] {
                        let (a, b) = (c + vec2(-12.0, -12.0 * side), c + vec2(12.0, 12.0 * side));
                        painter.line_segment([a, b], Stroke::new(9.0, PH_BLACK));
                    }
                    for side in [-1.0, 1.0] {
                        let (a, b) = (c + vec2(-12.0, -12.0 * side), c + vec2(12.0, 12.0 * side));
                        painter.line_segment([a, b], Stroke::new(5.0, ink));
                    }
                }
            }
            if pressed(ui, &response) {
                self.window_command(ui.ctx(), command);
            }
        }
        // The black tab with the title reaches over the top edge of the window.
        let folder = caps(&self.current_title(look));
        let big = FontId::new(26.0, bold_family());
        let lead = "RICEFIELD //";
        let badge_room = 90.0;
        let limit = (right - rect.left() - 24.0).max(120.0);
        let lead_width = text_width(&painter, lead, big.clone());
        let folder_width = text_width(&painter, &folder, big.clone());
        let wanted = badge_room + lead_width + 10.0 + folder_width + 50.0;
        let tab = Rect::from_min_max(
            pos2(rect.left(), rect.top()),
            pos2(rect.left() + wanted.min(limit), rect.bottom()),
        );
        painter.add(egui::Shape::convex_polygon(
            slant(tab, 18.0).to_vec(),
            PH_BLACK,
            Stroke::NONE,
        ));
        let slanted_tab = slant(tab, 18.0);
        painter.add(egui::Shape::line(
            vec![
                slanted_tab[3],
                slanted_tab[0],
                slanted_tab[1],
                slanted_tab[2],
            ],
            Stroke::new(3.0, WHITE),
        ));
        let badge = Rect::from_min_size(pos2(tab.left() + 24.0, middle - 19.0), vec2(48.0, 38.0));
        slanted(&painter, badge, 8.0, PH_RED, Stroke::new(2.0, WHITE));
        paint_star(&painter, badge.center(), 13.0, WHITE);
        let mut x = badge.right() + 14.0;
        let room = (tab.right() - 30.0 - x).max(0.0);
        let lead_shown = text(
            &painter,
            pos2(x, middle),
            Align2::LEFT_CENTER,
            lead,
            big.clone(),
            WHITE,
            room,
        );
        x = lead_shown.right() + 10.0;
        let left = tab.right() - 30.0 - x;
        if left > 30.0 {
            text(
                &painter,
                pos2(x, middle),
                Align2::LEFT_CENTER,
                &folder,
                big,
                PH_RED_HOVER,
                left,
            );
        }
    }

    fn phantom_menu_bar(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect().shrink2(vec2(8.0, 0.0));
        let painter = ui.painter().clone();
        let font = FontId::new(14.0, bold_family());
        let mut x = rect.left();
        for (index, title) in [
            i18n::tr("File"),
            i18n::tr("Edit"),
            i18n::tr("View"),
            i18n::tr("Go"),
            i18n::tr("Bookmarks"),
            i18n::tr("Tools"),
            i18n::tr("Help"),
        ]
        .into_iter()
        .enumerate()
        {
            let label = caps(title);
            let width = text_width(&painter, &label, font.clone()) + 26.0;
            if x + width > rect.right() {
                break;
            }
            let area =
                Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(width, rect.height() - 4.0));
            x += width + 2.0;
            let response = hot(ui, area, ("menu", index), title, true);
            let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
            if response.hovered() || open || response.has_focus() {
                slanted(&painter, area, 6.0, PH_RED, Stroke::NONE);
            }
            if response.has_focus() {
                focus_ring(&painter, area, 6.0);
            }
            text(
                &painter,
                area.center(),
                Align2::CENTER_CENTER,
                &label,
                font.clone(),
                WHITE,
                width - 8.0,
            );
            drop_menu(look, &response, |ui| match index {
                0 => self.phantom_file_menu(ui, look),
                1 => self.phantom_edit_menu(ui, look),
                2 => self.phantom_view_menu(ui, look),
                3 => self.phantom_go_menu(ui, look),
                4 => self.phantom_bookmarks_menu(ui, look),
                5 => self.more_items(ui, look, None),
                _ => self.phantom_help_menu(ui, look),
            });
        }
    }

    fn phantom_file_menu(&mut self, ui: &mut Ui, look: &Look) {
        ui.set_min_width(240.0);
        let folder = self.in_folder();
        if menu_item(
            ui,
            look,
            None,
            i18n::tr("New Folder"),
            "Ctrl+Shift+N",
            folder,
        ) {
            self.create_folder(menus::new_folder_name(Skin::Phantom));
        }
        if menu_item(ui, look, None, i18n::tr("New Window"), "Ctrl+N", true) {
            self.spawn_window();
        }
        if menu_item(ui, look, None, i18n::tr("New Tab"), "Ctrl+T", true) {
            self.tab_command(TabCommand::New);
        }
        if menu_item(ui, look, None, i18n::tr("Open terminal here"), "F4", folder) {
            self.open_terminal_for(self.current().path.clone());
        }
        menu_line(ui, look);
        let chosen = !self.current().selected.is_empty();
        if menu_item(ui, look, None, i18n::tr("Open"), "", chosen) {
            self.open_selected();
        }
        if menu_item(ui, look, None, i18n::tr("Properties"), "", chosen || folder) {
            self.show_properties();
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Close"), "Alt+F4", true) {
            self.window_command(ui.ctx(), WindowCommand::Close);
        }
    }

    fn phantom_edit_menu(&mut self, ui: &mut Ui, look: &Look) {
        ui.set_min_width(240.0);
        let chosen = !self.current().selected.is_empty();
        let folder = self.in_folder();
        let can_undo = self.latest_undo().is_some() && !self.busy;
        if menu_item(ui, look, None, i18n::tr("Undo"), "Ctrl+Z", can_undo) {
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
        if menu_item(ui, look, None, i18n::tr("Rename"), "F2", chosen) {
            self.rename_selected();
        }
        if menu_item(ui, look, None, i18n::tr("Select all"), "Ctrl+A", folder) {
            self.select_everything();
        }
        if menu_item(ui, look, None, i18n::tr("Move to Trash"), "Del", chosen) {
            self.ask_trash();
        }
    }

    fn phantom_view_menu(&mut self, ui: &mut Ui, look: &Look) {
        ui.set_min_width(240.0);
        self.view_menu(ui, look);
        menu_line(ui, look);
        menu_sub(ui, look, None, i18n::tr("Sort by"), |ui| {
            self.sort_menu(ui, look)
        });
        menu_line(ui, look);
        if menu_check(
            ui,
            look,
            self.config.show_hidden,
            i18n::tr("Show hidden files"),
        ) {
            self.toggle_hidden();
        }
        if menu_check(ui, look, self.config.show_sidebar, i18n::tr("Show Sidebar")) {
            self.config.show_sidebar = !self.config.show_sidebar;
            self.dirty_config = true;
        }
    }

    fn phantom_go_menu(&mut self, ui: &mut Ui, look: &Look) {
        ui.set_min_width(240.0);
        let (back, forward) = (
            !self.current().back.is_empty(),
            !self.current().forward.is_empty(),
        );
        let up = self.can_go_up();
        if menu_item(ui, look, None, i18n::tr("Back"), "Alt+Left", back) {
            self.history(true);
        }
        if menu_item(ui, look, None, i18n::tr("Forward"), "Alt+Right", forward) {
            self.history(false);
        }
        if menu_item(ui, look, None, i18n::tr("Up"), "Alt+Up", up) {
            self.parent();
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Home"), "Alt+Home", true) {
            self.navigate(config::home());
        }
        if menu_item(ui, look, None, i18n::tr("Computer"), "", true) {
            self.navigate(PathBuf::from(COMPUTER));
        }
        if menu_item(ui, look, None, i18n::tr("Network"), "", true) {
            self.open_discovery();
        }
        menu_line(ui, look);
        if menu_item(ui, look, None, i18n::tr("Refresh"), "F5", true) {
            self.refresh_drives();
            if self.current().remote_uri.is_some() || self.in_folder() {
                self.scan(self.active);
            }
        }
    }

    fn phantom_bookmarks_menu(&mut self, ui: &mut Ui, look: &Look) {
        ui.set_min_width(240.0);
        let local = self.current().remote_uri.is_none() && !is_computer(&self.current().path);
        let kept = self.config.bookmarks.contains(&self.current().path);
        let label = if kept {
            i18n::tr("Remove current folder")
        } else {
            i18n::tr("Add current folder")
        };
        if menu_item(ui, look, None, label, "", local) {
            self.toggle_bookmark();
        }
        if !self.config.bookmarks.is_empty() {
            menu_line(ui, look);
        }
        for path in self.config.bookmarks.clone() {
            let name = self.folder_title(look, &path);
            if menu_item(ui, look, None, &name, "", true) {
                self.navigate(path);
            }
        }
    }

    fn phantom_help_menu(&mut self, ui: &mut Ui, look: &Look) {
        ui.set_min_width(220.0);
        if menu_item(ui, look, None, i18n::tr("Keyboard shortcuts"), "F1", true) {
            self.dialog = Some(Dialog::Shortcuts {
                filter: String::new(),
            });
        }
    }

    fn can_go_up(&self) -> bool {
        !is_computer(&self.current().path) || self.current().remote_uri.is_some()
    }

    // --- Navigation row ---

    fn phantom_navigation(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        let middle = rect.center().y;
        let painter = ui.painter().clone();
        let (back, forward, up) = (
            !self.current().back.is_empty(),
            !self.current().forward.is_empty(),
            self.can_go_up(),
        );
        halftone(
            &painter,
            Rect::from_min_max(
                pos2(rect.right() - rect.width() * 0.4, rect.top()),
                rect.max,
            ),
        );
        let mut x = rect.left() + 16.0;
        for (heading, name, enabled) in [
            (Heading::Left, i18n::tr("Back"), back),
            (Heading::Right, i18n::tr("Forward"), forward),
            (Heading::Up, i18n::tr("Up"), up),
        ] {
            let area = Rect::from_min_size(pos2(x, middle - 23.0), vec2(56.0, 46.0));
            x += 64.0;
            let response = hot(ui, area, ("arrow", name), name, enabled).on_hover_text(name);
            let fill = if !enabled {
                DISABLED_FILL
            } else if response.hovered() {
                PH_RED_HOVER
            } else {
                PH_RED
            };
            if response.has_focus() {
                comic(
                    &painter,
                    &arrow(area.expand(4.0), heading),
                    Color32::TRANSPARENT,
                    WHITE,
                    4.0,
                );
            }
            // Thick black rim under a white one, filled red.
            comic(
                &painter,
                &arrow(area, heading),
                Color32::TRANSPARENT,
                PH_BLACK,
                4.0,
            );
            comic(&painter, &arrow(area, heading), fill, WHITE, 2.0);
            if pressed(ui, &response) {
                match heading {
                    Heading::Left => self.history(true),
                    Heading::Right => self.history(false),
                    Heading::Up => self.parent(),
                }
            }
            if heading != Heading::Up {
                context_menu(look, &response, |ui| self.history_menu(ui, look));
            }
        }
        x += 8.0;
        let search_width = (rect.width() * 0.26).clamp(170.0, 330.0);
        let search = Rect::from_min_max(
            pos2(rect.right() - 20.0 - search_width, middle - 19.0),
            pos2(rect.right() - 20.0, middle + 17.0),
        );
        let address = Rect::from_min_max(
            pos2(x, middle - 21.0),
            pos2((search.left() - 22.0).max(x + 80.0), middle + 19.0),
        );
        self.phantom_address(ui, look, address);
        self.phantom_search(ui, look, search);
    }

    fn phantom_address(&mut self, ui: &mut Ui, look: &Look, rect: Rect) {
        let painter = ui.painter().clone();
        slanted(&painter, rect, SKEW, WHITE, Stroke::new(3.0, PH_BLACK));
        // A small star at each end, as on the mockup's breadcrumb bar.
        rimmed_star(&painter, pos2(rect.left() + 2.0, rect.top() - 1.0), 7.0);
        rimmed_star(
            &painter,
            pos2(rect.right() - SKEW, rect.bottom() + 1.0),
            8.0,
        );
        let inside = Rect::from_min_max(
            pos2(rect.left() + SKEW + 12.0, rect.top() + 2.0),
            pos2(rect.right() - SKEW - 16.0, rect.bottom() - 2.0),
        );
        if self.breadcrumb_edit_address || self.focus_address {
            self.breadcrumb_edit_address = true;
            self.address_edit(ui, look, inside);
            return;
        }
        let ground = ui.interact(inside, ui.scope_id().with("address ground"), Sense::click());
        if ground.clicked() {
            self.breadcrumb_edit_address = true;
            self.focus_address = true;
        }
        let crumbs = self.crumbs(look);
        let font = FontId::new(12.5, bold_family());
        let arrow_width = 18.0;
        let labels: Vec<String> = crumbs.iter().map(|(label, _)| caps(label)).collect();
        let widths: Vec<f32> = labels
            .iter()
            .map(|label| text_width(ui.painter(), label, font.clone()).min(220.0) + 10.0)
            .collect();
        let mut first = 0;
        while first + 1 < crumbs.len()
            && widths[first..]
                .iter()
                .map(|width| width + arrow_width)
                .sum::<f32>()
                > inside.width() - 16.0
        {
            first += 1;
        }
        let mut x = inside.left();
        if first > 0 {
            text(
                ui.painter(),
                pos2(x, inside.center().y),
                Align2::LEFT_CENTER,
                "…",
                font.clone(),
                PH_BLACK,
                12.0,
            );
            x += 16.0;
        }
        for (index, (_, target)) in crumbs.iter().enumerate().skip(first) {
            let area = Rect::from_min_size(
                pos2(x, inside.top()),
                vec2(widths[index].min(inside.right() - x), inside.height()),
            );
            if area.width() < 14.0 {
                break;
            }
            let response = hot(ui, area, ("crumb", index), &crumbs[index].0, true);
            let last = index + 1 == crumbs.len();
            let ink = if response.hovered() || response.has_focus() {
                PH_RED
            } else {
                PH_BLACK
            };
            text(
                ui.painter(),
                pos2(area.left() + 4.0, area.center().y),
                Align2::LEFT_CENTER,
                &labels[index],
                font.clone(),
                ink,
                area.width() - 6.0,
            );
            if response.has_focus() {
                ui.painter().rect_stroke(
                    area.shrink2(vec2(0.0, 3.0)),
                    0.0,
                    Stroke::new(2.0, PH_RED),
                    StrokeKind::Inside,
                );
            }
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
            if !last && x + arrow_width < inside.right() {
                let chevron =
                    Rect::from_min_size(pos2(x, inside.top()), vec2(arrow_width, inside.height()));
                let menu = hot(
                    ui,
                    chevron,
                    ("crumb arrow", index),
                    i18n::tr("Locations"),
                    matches!(target, Target::Local(_)),
                );
                if menu.clicked() {
                    self.native.crumb_list = None;
                }
                let c = chevron.center();
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![
                        c + vec2(-3.0, -6.0),
                        c + vec2(4.0, 0.0),
                        c + vec2(-3.0, 6.0),
                    ],
                    if menu.hovered() { PH_RED_HOVER } else { PH_RED },
                    Stroke::NONE,
                ));
                drop_menu(look, &menu, |ui| self.crumb_menu(ui, look, target));
                x = chevron.right();
            }
        }
    }

    fn phantom_search(&mut self, ui: &mut Ui, look: &Look, rect: Rect) {
        let painter = ui.painter().clone();
        slanted(&painter, rect, SKEW, WHITE, Stroke::new(3.0, PH_BLACK));
        let searching = !self.current().query.is_empty();
        let close = Rect::from_center_size(
            pos2(rect.right() - SKEW - 10.0, rect.center().y),
            vec2(20.0, 20.0),
        );
        let field = Rect::from_min_max(
            pos2(rect.left() + SKEW + 8.0, rect.top() + 2.0),
            pos2(close.left() - 2.0, rect.bottom() - 2.0),
        );
        let hint = caps(i18n::tr("Search files"));
        // The hint sits on white: egui takes its colour from the weak text colour.
        let search = ui
            .scope(|ui| {
                ui.visuals_mut().weak_text_color = Some(PH_MUTED_ON_WHITE);
                self.search_edit(ui, look, field, hint)
            })
            .inner;
        if search.has_focus() {
            slanted(
                &painter,
                rect.shrink(4.0),
                SKEW,
                Color32::TRANSPARENT,
                Stroke::new(2.0, PH_RED),
            );
        }
        if searching {
            let clear = hot(ui, close, "clear search", i18n::tr("Clear"), true)
                .on_hover_text(i18n::tr("Clear"));
            let ink = if clear.hovered() { PH_RED } else { PH_BLACK };
            let c = close.center();
            for side in [-1.0, 1.0] {
                painter.line_segment(
                    [c + vec2(-4.0, -4.0 * side), c + vec2(4.0, 4.0 * side)],
                    Stroke::new(2.0, ink),
                );
            }
            if pressed(ui, &clear) {
                self.clear_query();
                search.request_focus();
            }
        } else {
            shell_art::paint(&painter, "glyph/search", close.shrink(2.0), PH_BLACK);
        }
    }

    // --- Action buttons ---

    fn phantom_actions(&mut self, ui: &mut Ui, rect: Rect) {
        let middle = rect.center().y;
        let painter = ui.painter().clone();
        let folder = self.in_folder();
        let chosen = !self.current().selected.is_empty();
        let details = self.config.view == "list";
        let view_label = format!(
            "{} {}",
            i18n::tr("View"),
            if details {
                i18n::tr("Icons")
            } else {
                i18n::tr("Details")
            }
        );
        let terminal_label = format!("{} {}", i18n::tr("Open"), i18n::tr("Terminal"));
        let trash_label = format!("{} // {}", i18n::tr("Delete"), i18n::tr("Trash"));
        let buttons: [(&str, String, bool); 5] = [
            ("new", i18n::tr("New Folder").to_owned(), folder),
            ("view", view_label, true),
            ("terminal", terminal_label, folder),
            (
                "properties",
                i18n::tr("Properties").to_owned(),
                chosen || folder,
            ),
            ("trash", trash_label, chosen),
        ];
        let skews = [8.0, 12.0, 6.0, 10.0, 7.0];
        let font = FontId::new(12.5, bold_family());
        let wanted: Vec<f32> = buttons
            .iter()
            .map(|(_, label, _)| text_width(&painter, &caps(label), font.clone()) + 34.0)
            .collect();
        let gap = if rect.width() < 760.0 { 10.0 } else { 14.0 };
        let room = rect.width() - 56.0 - gap * (buttons.len() - 1) as f32;
        let total: f32 = wanted.iter().sum();
        let scale = (room / total).min(1.0);
        let mut x = rect.left() + 28.0;
        for (index, (id, label, enabled)) in buttons.into_iter().enumerate() {
            let width = (wanted[index] * scale).floor();
            let area = Rect::from_min_size(pos2(x, middle - 18.0), vec2(width, 36.0));
            x += width + gap;
            let skew = skews[index];
            let response = hot(ui, area, ("action", id), &label, enabled).on_hover_text(&label);
            let dark = index % 2 == 0;
            let lit = enabled && (response.hovered() || response.is_pointer_button_down_on());
            let (fill, line, ink) = match (enabled, lit, dark) {
                (false, _, true) => (DISABLED_FILL, DISABLED_INK, DISABLED_INK),
                (false, _, false) => (rgb(0xdcdce0), PH_BLACK, rgb(0x6a6a72)),
                (true, true, true) => (PH_RED_HOVER, WHITE, WHITE),
                (true, true, false) => (PH_RED_HOVER, PH_BLACK, WHITE),
                (true, false, true) => (PH_BLACK, WHITE, WHITE),
                (true, false, false) => (WHITE, PH_BLACK, PH_BLACK),
            };
            // Hard black shadow, then the button.
            slanted(
                &painter,
                area.translate(vec2(4.0, 4.0)),
                skew,
                PH_BLACK,
                Stroke::NONE,
            );
            slanted(
                &painter,
                area,
                skew,
                fill,
                Stroke::new(if dark { 2.0 } else { 3.0 }, line),
            );
            if response.has_focus() {
                slanted(
                    &painter,
                    area.expand(3.0),
                    skew,
                    Color32::TRANSPARENT,
                    Stroke::new(2.0, WHITE),
                );
                slanted(
                    &painter,
                    area.expand(5.0),
                    skew,
                    Color32::TRANSPARENT,
                    Stroke::new(2.0, PH_BLACK),
                );
            }
            text(
                &painter,
                area.center(),
                Align2::CENTER_CENTER,
                &caps(&label),
                font.clone(),
                ink,
                width - skew * 2.0 - 8.0,
            );
            if pressed(ui, &response) {
                match id {
                    "new" => self.create_folder(menus::new_folder_name(Skin::Phantom)),
                    "view" => self.set_view(if details { "grid" } else { "list" }),
                    "terminal" => self.open_terminal_for(self.current().path.clone()),
                    "properties" => self.show_properties(),
                    _ => self.ask_trash(),
                }
            }
        }
    }

    // --- Sidebar ---

    fn phantom_heading(&self, ui: &mut Ui, title: &str) {
        let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        let label = caps(title);
        let font = FontId::new(13.0, bold_family());
        let wide = text_width(ui.painter(), &label, font.clone()) + 56.0;
        // Flush with the left edge of the window, leaning to the right.
        let bar = Rect::from_min_max(
            pos2(slot.left(), slot.top() + 4.0),
            pos2(
                (slot.left() + wide).min(slot.right() - 8.0),
                slot.bottom() - 4.0,
            ),
        );
        let corners = slant(bar, 16.0);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                corners[0] - vec2(16.0, 0.0),
                corners[1],
                corners[2],
                corners[3],
            ],
            PH_RED,
            Stroke::NONE,
        ));
        text(
            ui.painter(),
            pos2(bar.left() + 16.0, bar.center().y),
            Align2::LEFT_CENTER,
            &label,
            font,
            WHITE,
            bar.width() - 16.0 - 28.0,
        );
    }

    fn phantom_row(
        &mut self,
        ui: &mut Ui,
        glyph: &str,
        label: &str,
        selected: bool,
        opacity: f32,
    ) -> Response {
        let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        let rect = Rect::from_min_max(
            pos2(slot.left() + 4.0, slot.top() + 1.0),
            pos2(slot.right() - 14.0, slot.bottom() - 1.0),
        );
        let response = hot(ui, rect, ("side", glyph, label), label, true);
        let painter = ui.painter().clone();
        if selected {
            let clip = ui.clip_rect();
            self.native.phantom_active = Some(ActiveRow {
                rect,
                clip: Rect::from_min_max(clip.min, pos2(clip.max.x + 50.0, clip.max.y)),
                glyph: glyph.to_owned(),
                label: label.to_owned(),
            });
            return response;
        }
        if response.hovered() {
            slanted(
                &painter,
                rect,
                SKEW,
                Color32::TRANSPARENT,
                Stroke::new(2.0, PH_RED_HOVER),
            );
        }
        if response.has_focus() {
            focus_ring(&painter, rect, SKEW);
        }
        let icon_rect = Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(20.0, 20.0));
        if !draw_sheet_icon(&painter, icon_rect, sheet_name_for_glyph(glyph)) {
            shell_art::paint(
                &painter,
                glyph,
                icon_rect,
                Color32::from_white_alpha((255.0 * opacity) as u8),
            );
        }
        text(
            &painter,
            pos2(rect.left() + 40.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::new(13.0, bold_family()),
            WHITE.gamma_multiply(opacity),
            rect.width() - 40.0 - SKEW,
        );
        response
    }

    fn phantom_sidebar(&mut self, ui: &mut Ui, look: &Look) {
        // A floating bar takes no room from the rows and the white rule.
        ui.style_mut().spacing.scroll = egui::style::ScrollStyle::floating();
        ui.style_mut().spacing.scroll.bar_width = 6.0;
        let edge = ui.max_rect();
        // The frame only covers what the rows use; fill the whole column.
        ui.painter().rect_filled(edge, 0.0, PH_BLACK);
        let here = match &self.current().remote_uri {
            Some(_) => None,
            None => Some(self.current().path.clone()),
        };
        egui::ScrollArea::vertical()
            .id_salt("ph_sidebar")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.add_space(8.0);
                self.phantom_heading(
                    ui,
                    &format!("{} // {}", i18n::tr("Places"), i18n::tr("Folders")),
                );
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
                    let response = self.phantom_row(ui, glyph, &name, selected, 1.0);
                    self.native_place(ui, look, &response, &path);
                }
                for path in self.config.bookmarks.clone() {
                    let selected = !taken && here.as_ref() == Some(&path);
                    taken |= selected;
                    let name = self.folder_title(look, &path);
                    let opacity = self.place_opacity(&path);
                    let response = self.phantom_row(ui, "glyph/folder", &name, selected, opacity);
                    self.native_place(ui, look, &response, &path);
                }
                ui.add_space(10.0);
                self.phantom_heading(ui, i18n::tr("Devices"));
                let computer = PathBuf::from(COMPUTER);
                let at_computer = here.as_deref().is_some_and(is_computer);
                let response =
                    self.phantom_row(ui, "glyph/computer", i18n::tr("Computer"), at_computer, 1.0);
                self.native_place(ui, look, &response, &computer);
                for drive in self.drives() {
                    let selected = !taken && here.as_ref() == Some(&drive.path);
                    let opacity = if drive.reachable { 1.0 } else { 0.45 };
                    let response =
                        self.phantom_row(ui, drive.glyph(), &drive.title, selected, opacity);
                    if drive.can_eject() {
                        let eject = Rect::from_center_size(
                            pos2(response.rect.right() - 12.0, response.rect.center().y),
                            vec2(18.0, 18.0),
                        );
                        let name = format!("{} {}", i18n::tr("Eject"), drive.title);
                        let button = hot(ui, eject, ("eject", &drive.title), &name, true)
                            .on_hover_text(&name);
                        shell_art::paint(
                            ui.painter(),
                            "glyph/eject",
                            eject.shrink(3.0),
                            if button.hovered() {
                                PH_RED_HOVER
                            } else {
                                WHITE
                            },
                        );
                        if button.clicked() {
                            self.eject_drive(&drive);
                        }
                    }
                    if pressed(ui, &response) {
                        self.open_drive(&drive);
                    }
                    context_menu(look, &response, |ui| self.any_drive_menu(ui, look, &drive));
                }
                let response =
                    self.phantom_row(ui, "glyph/network", i18n::tr("Network"), false, 1.0);
                if pressed(ui, &response) {
                    self.open_discovery();
                }
                context_menu(look, &response, |ui| self.network_menu(ui, look));
                ui.add_space(10.0);
                // A few stars fill the empty space under the last row.
                let free = ui.cursor().top();
                for (u, v, radius) in [(0.74, 0.0, 9.0), (0.2, 0.5, 13.0), (0.62, 0.9, 7.0)] {
                    let y = free + 24.0 + (edge.bottom() - free - 48.0).max(0.0) * v;
                    if y + radius < edge.bottom() - 6.0 && y - radius > free + 6.0 {
                        paint_star(
                            ui.painter(),
                            pos2(edge.left() + edge.width() * u, y),
                            radius,
                            WHITE,
                        );
                    }
                }
            });
    }

    // --- Status line ---

    fn phantom_status(&mut self, ui: &mut Ui, look: &Look) {
        let rect = ui.max_rect();
        let middle = rect.center().y;
        let painter = ui.painter().clone();
        let font = FontId::new(11.5, bold_family());
        let mut parts: Vec<String> = Vec::new();
        let (all, chosen) = self.counts(look);
        parts.push(caps(&all));
        let tab = self.current();
        if tab.remote_uri.is_none()
            && !is_computer(&tab.path)
            && let Some(free) = tab.free_space
        {
            parts.push(caps(&format!(
                "{} {}",
                filesystem::human_size(free),
                i18n::tr("free")
            )));
        }
        if let Some(chosen) = chosen {
            parts.push(caps(&chosen));
        }
        let limit = rect.right() - 18.0;
        let mark_font = FontId::new(14.0, bold_family());
        let mark_width = text_width(&painter, "//", mark_font.clone()) + 10.0;
        let used: f32 = parts
            .iter()
            .map(|part| text_width(&painter, part, font.clone()) + 10.0)
            .sum::<f32>()
            + mark_width * parts.len().saturating_sub(1) as f32;
        // Right-aligned, unless there is too much to say or a message follows.
        let mut x = if self.activity().is_some() {
            rect.left() + 16.0
        } else {
            (limit - used).max(rect.left() + 12.0)
        };
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                let mark = text(
                    &painter,
                    pos2(x, middle),
                    Align2::LEFT_CENTER,
                    "//",
                    mark_font.clone(),
                    PH_RED_HOVER,
                    30.0,
                );
                x = mark.right() + 10.0;
            }
            let shown = text(
                &painter,
                pos2(x, middle),
                Align2::LEFT_CENTER,
                part,
                font.clone(),
                WHITE,
                (limit - x).max(0.0),
            );
            x = shown.right() + 10.0;
            if x >= limit {
                return;
            }
        }
        if let Some((message, error)) = self.activity() {
            let width = (limit - x - 12.0).max(0.0);
            if width < 40.0 {
                return;
            }
            let label = caps(&message);
            let wide = text_width(&painter, &label, font.clone()).min(width - SKEW * 2.0 - 12.0);
            let tag = Rect::from_min_size(
                pos2(x + 4.0, middle - 10.0),
                vec2(wide + SKEW * 2.0 + 12.0, 20.0),
            );
            if error {
                slanted(&painter, tag, SKEW * 0.6, PH_RED, Stroke::new(2.0, WHITE));
            }
            text(
                &painter,
                tag.center(),
                Align2::CENTER_CENTER,
                &label,
                font,
                WHITE,
                wide,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slanted_bars_lean_right_and_stay_convex() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(120.0, 30.0));
        let points = slant(rect, SKEW);
        assert_eq!(points[0], pos2(18.0, 20.0));
        assert_eq!(points[2], pos2(122.0, 50.0));
        assert!(is_convex(&points));
        // A very narrow bar never folds over itself.
        let tiny = slant(Rect::from_min_size(pos2(0.0, 0.0), vec2(6.0, 10.0)), 40.0);
        assert!(tiny[0].x < tiny[1].x);
        assert!(is_convex(&tiny));
    }

    #[test]
    fn star_has_ten_vertices_alternating_between_tips_and_notches() {
        let center = pos2(50.0, 50.0);
        let points = star(center, 10.0);
        assert_eq!(points.len(), 10);
        for (index, point) in points.iter().enumerate() {
            let distance = (*point - center).length();
            let expected = if index % 2 == 0 { 10.0 } else { 4.2 };
            assert!((distance - expected).abs() < 0.01, "{index}: {distance}");
        }
        // The first tip points straight up.
        assert!((points[0].x - 50.0).abs() < 0.01 && points[0].y < 50.0);
        // The inner pentagon is convex; the star as a whole is not.
        let inner: Vec<Pos2> = points.iter().skip(1).step_by(2).copied().collect();
        assert!(is_convex(&inner));
        assert!(!is_convex(&points));
    }

    #[test]
    fn arrows_are_two_convex_parts_that_overlap_inside_the_rect() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(46.0, 34.0));
        for heading in [Heading::Left, Heading::Right, Heading::Up] {
            let [shaft, head] = arrow(rect, heading);
            assert!(is_convex(&shaft) && is_convex(&head), "{heading:?}");
            for point in shaft.iter().chain(&head) {
                assert!(rect.expand(0.01).contains(*point), "{heading:?} {point:?}");
            }
            let bounds = |part: &[Pos2]| Rect::from_points(part);
            assert!(bounds(&shaft).intersects(bounds(&head)), "{heading:?}");
        }
        // The tip of the right arrow touches the right edge, the left one the left edge.
        assert_eq!(arrow(rect, Heading::Right)[1][1].x, rect.right());
        assert_eq!(arrow(rect, Heading::Left)[1][1].x, rect.left());
        assert_eq!(arrow(rect, Heading::Up)[1][1].y, rect.top());
    }

    #[test]
    fn folders_get_a_glyph_from_their_name() {
        assert_eq!(folder_glyph("Pictures"), Glyph::Photo);
        assert_eq!(folder_glyph("Music"), Glyph::Note);
        assert_eq!(folder_glyph("Videos"), Glyph::Film);
        assert_eq!(folder_glyph("src"), Glyph::Code);
        assert_eq!(folder_glyph(".git"), Glyph::Code);
        assert_eq!(folder_glyph("Archive"), Glyph::Star);
    }

    #[test]
    fn files_get_a_picture_from_their_kind() {
        assert_eq!(picture_for(None, "image"), Picture::Photo);
        assert_eq!(picture_for(None, "audio"), Picture::Cassette);
        assert_eq!(picture_for(None, "pdf"), Picture::Papers);
        assert_eq!(picture_for(None, "text"), Picture::Notepad);
        assert_eq!(picture_for(None, "archive"), Picture::Box);
        assert_eq!(picture_for(None, "other"), Picture::Sheet);
        assert_eq!(
            picture_for(Some("Music"), "folder"),
            Picture::Folder(Glyph::Note)
        );
    }

    #[test]
    fn labels_are_set_in_capitals() {
        assert_eq!(caps("Documents"), "DOCUMENTS");
        assert_eq!(caps("Größe"), "GRÖSSE");
    }

    #[test]
    fn only_the_bundled_phantom_theme_gets_this_shell() {
        let theme = Theme::builtin("phantom").unwrap();
        assert_eq!(Skin::of(&theme), Some(Skin::Phantom));
        assert_eq!(Skin::Phantom.id(), "phantom");
        let edited = Theme::from_text(Theme::builtin_source("phantom").unwrap()).unwrap();
        assert_eq!(Skin::of(&edited), None);
        for id in ["win10", "xp-luna", "macos"] {
            assert_ne!(Skin::of(&Theme::builtin(id).unwrap()), Some(Skin::Phantom));
        }
    }

    #[test]
    fn phantom_reads_the_same_in_light_and_dark() {
        let theme = Theme::builtin("phantom").unwrap();
        let look = Look::new(Skin::Phantom, &theme);
        assert_eq!(look.content, Color32::WHITE);
        assert_eq!(look.chrome, PH_BLACK);
        assert_eq!(look.select, PH_RED);
        let ratio = crate::theme::contrast_ratio(look.text, look.content, look.content);
        assert!(ratio >= 7.0, "text on the white canvas: {ratio}");
        let ratio = crate::theme::contrast_ratio(look.select_text, look.select, look.content);
        assert!(ratio >= 4.5, "white on the red banner: {ratio}");
        let ratio = crate::theme::contrast_ratio(look.menu_hover_text, look.menu, look.menu);
        assert!(ratio >= 7.0, "white on the black menu: {ratio}");
    }
}
