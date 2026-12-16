//! Embedded pictures of the native shells (see assets/shell/README.md).
//! A picture is scaled once per pixel size and then kept as a texture.

use eframe::egui::{self, Color32, Painter, Rect, TextureHandle};
use std::{cell::RefCell, collections::HashMap};

const ART: &[(&str, &[u8])] = &[
    ("ten/app", include_bytes!("../assets/shell/ten/app.png")),
    (
        "ten/archive",
        include_bytes!("../assets/shell/ten/archive.png"),
    ),
    ("ten/audio", include_bytes!("../assets/shell/ten/audio.png")),
    (
        "ten/bin-full",
        include_bytes!("../assets/shell/ten/bin-full.png"),
    ),
    ("ten/bin", include_bytes!("../assets/shell/ten/bin.png")),
    ("ten/code", include_bytes!("../assets/shell/ten/code.png")),
    (
        "ten/computer",
        include_bytes!("../assets/shell/ten/computer.png"),
    ),
    (
        "ten/desktop",
        include_bytes!("../assets/shell/ten/desktop.png"),
    ),
    (
        "ten/documents",
        include_bytes!("../assets/shell/ten/documents.png"),
    ),
    (
        "ten/downloads",
        include_bytes!("../assets/shell/ten/downloads.png"),
    ),
    ("ten/drive", include_bytes!("../assets/shell/ten/drive.png")),
    ("ten/file", include_bytes!("../assets/shell/ten/file.png")),
    (
        "ten/folder",
        include_bytes!("../assets/shell/ten/folder.png"),
    ),
    ("ten/home", include_bytes!("../assets/shell/ten/home.png")),
    ("ten/image", include_bytes!("../assets/shell/ten/image.png")),
    ("ten/link", include_bytes!("../assets/shell/ten/link.png")),
    ("ten/music", include_bytes!("../assets/shell/ten/music.png")),
    (
        "ten/network",
        include_bytes!("../assets/shell/ten/network.png"),
    ),
    ("ten/pdf", include_bytes!("../assets/shell/ten/pdf.png")),
    (
        "ten/pictures",
        include_bytes!("../assets/shell/ten/pictures.png"),
    ),
    ("ten/sheet", include_bytes!("../assets/shell/ten/sheet.png")),
    (
        "ten/slides",
        include_bytes!("../assets/shell/ten/slides.png"),
    ),
    ("ten/text", include_bytes!("../assets/shell/ten/text.png")),
    ("ten/video", include_bytes!("../assets/shell/ten/video.png")),
    (
        "ten/videos",
        include_bytes!("../assets/shell/ten/videos.png"),
    ),
    (
        "ten/writing",
        include_bytes!("../assets/shell/ten/writing.png"),
    ),
    ("luna/app", include_bytes!("../assets/shell/luna/app.png")),
    (
        "luna/archive",
        include_bytes!("../assets/shell/luna/archive.png"),
    ),
    (
        "luna/audio",
        include_bytes!("../assets/shell/luna/audio.png"),
    ),
    (
        "luna/bin-full",
        include_bytes!("../assets/shell/luna/bin-full.png"),
    ),
    ("luna/bin", include_bytes!("../assets/shell/luna/bin.png")),
    ("luna/code", include_bytes!("../assets/shell/luna/code.png")),
    (
        "luna/computer",
        include_bytes!("../assets/shell/luna/computer.png"),
    ),
    (
        "luna/desktop",
        include_bytes!("../assets/shell/luna/desktop.png"),
    ),
    (
        "luna/documents",
        include_bytes!("../assets/shell/luna/documents.png"),
    ),
    (
        "luna/downloads",
        include_bytes!("../assets/shell/luna/downloads.png"),
    ),
    (
        "luna/drive",
        include_bytes!("../assets/shell/luna/drive.png"),
    ),
    ("luna/file", include_bytes!("../assets/shell/luna/file.png")),
    (
        "luna/folder",
        include_bytes!("../assets/shell/luna/folder.png"),
    ),
    ("luna/home", include_bytes!("../assets/shell/luna/home.png")),
    (
        "luna/image",
        include_bytes!("../assets/shell/luna/image.png"),
    ),
    ("luna/link", include_bytes!("../assets/shell/luna/link.png")),
    (
        "luna/music",
        include_bytes!("../assets/shell/luna/music.png"),
    ),
    (
        "luna/network",
        include_bytes!("../assets/shell/luna/network.png"),
    ),
    ("luna/pdf", include_bytes!("../assets/shell/luna/pdf.png")),
    (
        "luna/pictures",
        include_bytes!("../assets/shell/luna/pictures.png"),
    ),
    (
        "luna/search",
        include_bytes!("../assets/shell/luna/search.png"),
    ),
    (
        "luna/settings",
        include_bytes!("../assets/shell/luna/settings.png"),
    ),
    (
        "luna/sheet",
        include_bytes!("../assets/shell/luna/sheet.png"),
    ),
    (
        "luna/slides",
        include_bytes!("../assets/shell/luna/slides.png"),
    ),
    ("luna/text", include_bytes!("../assets/shell/luna/text.png")),
    (
        "luna/video",
        include_bytes!("../assets/shell/luna/video.png"),
    ),
    (
        "luna/videos",
        include_bytes!("../assets/shell/luna/videos.png"),
    ),
    (
        "luna/writing",
        include_bytes!("../assets/shell/luna/writing.png"),
    ),
    ("mac/app", include_bytes!("../assets/shell/mac/app.png")),
    (
        "mac/archive",
        include_bytes!("../assets/shell/mac/archive.png"),
    ),
    ("mac/audio", include_bytes!("../assets/shell/mac/audio.png")),
    (
        "mac/bin-full",
        include_bytes!("../assets/shell/mac/bin-full.png"),
    ),
    ("mac/bin", include_bytes!("../assets/shell/mac/bin.png")),
    ("mac/code", include_bytes!("../assets/shell/mac/code.png")),
    (
        "mac/computer",
        include_bytes!("../assets/shell/mac/computer.png"),
    ),
    (
        "mac/desktop",
        include_bytes!("../assets/shell/mac/desktop.png"),
    ),
    (
        "mac/documents",
        include_bytes!("../assets/shell/mac/documents.png"),
    ),
    (
        "mac/downloads",
        include_bytes!("../assets/shell/mac/downloads.png"),
    ),
    ("mac/drive", include_bytes!("../assets/shell/mac/drive.png")),
    ("mac/file", include_bytes!("../assets/shell/mac/file.png")),
    (
        "mac/folder",
        include_bytes!("../assets/shell/mac/folder.png"),
    ),
    ("mac/home", include_bytes!("../assets/shell/mac/home.png")),
    ("mac/image", include_bytes!("../assets/shell/mac/image.png")),
    ("mac/link", include_bytes!("../assets/shell/mac/link.png")),
    ("mac/music", include_bytes!("../assets/shell/mac/music.png")),
    (
        "mac/network",
        include_bytes!("../assets/shell/mac/network.png"),
    ),
    ("mac/pdf", include_bytes!("../assets/shell/mac/pdf.png")),
    (
        "mac/pictures",
        include_bytes!("../assets/shell/mac/pictures.png"),
    ),
    ("mac/sheet", include_bytes!("../assets/shell/mac/sheet.png")),
    (
        "mac/slides",
        include_bytes!("../assets/shell/mac/slides.png"),
    ),
    ("mac/text", include_bytes!("../assets/shell/mac/text.png")),
    ("mac/video", include_bytes!("../assets/shell/mac/video.png")),
    (
        "mac/videos",
        include_bytes!("../assets/shell/mac/videos.png"),
    ),
    (
        "mac/writing",
        include_bytes!("../assets/shell/mac/writing.png"),
    ),
    (
        "cmd/connect",
        include_bytes!("../assets/shell/cmd/connect.png"),
    ),
    (
        "cmd/copy-to",
        include_bytes!("../assets/shell/cmd/copy-to.png"),
    ),
    ("cmd/copy", include_bytes!("../assets/shell/cmd/copy.png")),
    ("cmd/cut", include_bytes!("../assets/shell/cmd/cut.png")),
    (
        "cmd/delete-luna",
        include_bytes!("../assets/shell/cmd/delete-luna.png"),
    ),
    (
        "cmd/delete",
        include_bytes!("../assets/shell/cmd/delete.png"),
    ),
    ("cmd/edit", include_bytes!("../assets/shell/cmd/edit.png")),
    ("cmd/eject", include_bytes!("../assets/shell/cmd/eject.png")),
    (
        "cmd/folders",
        include_bytes!("../assets/shell/cmd/folders.png"),
    ),
    ("cmd/go", include_bytes!("../assets/shell/cmd/go.png")),
    (
        "cmd/hidden",
        include_bytes!("../assets/shell/cmd/hidden.png"),
    ),
    ("cmd/info", include_bytes!("../assets/shell/cmd/info.png")),
    (
        "cmd/invert",
        include_bytes!("../assets/shell/cmd/invert.png"),
    ),
    ("cmd/mail", include_bytes!("../assets/shell/cmd/mail.png")),
    ("cmd/move", include_bytes!("../assets/shell/cmd/move.png")),
    (
        "cmd/nav-back",
        include_bytes!("../assets/shell/cmd/nav-back.png"),
    ),
    (
        "cmd/nav-forward",
        include_bytes!("../assets/shell/cmd/nav-forward.png"),
    ),
    (
        "cmd/nav-up",
        include_bytes!("../assets/shell/cmd/nav-up.png"),
    ),
    (
        "cmd/new-folder",
        include_bytes!("../assets/shell/cmd/new-folder.png"),
    ),
    (
        "cmd/new-item",
        include_bytes!("../assets/shell/cmd/new-item.png"),
    ),
    ("cmd/open", include_bytes!("../assets/shell/cmd/open.png")),
    (
        "cmd/options",
        include_bytes!("../assets/shell/cmd/options.png"),
    ),
    (
        "cmd/pane-nav",
        include_bytes!("../assets/shell/cmd/pane-nav.png"),
    ),
    (
        "cmd/pane-preview",
        include_bytes!("../assets/shell/cmd/pane-preview.png"),
    ),
    ("cmd/paste", include_bytes!("../assets/shell/cmd/paste.png")),
    ("cmd/path", include_bytes!("../assets/shell/cmd/path.png")),
    ("cmd/pin", include_bytes!("../assets/shell/cmd/pin.png")),
    (
        "cmd/properties",
        include_bytes!("../assets/shell/cmd/properties.png"),
    ),
    (
        "cmd/refresh-luna",
        include_bytes!("../assets/shell/cmd/refresh-luna.png"),
    ),
    (
        "cmd/rename",
        include_bytes!("../assets/shell/cmd/rename.png"),
    ),
    (
        "cmd/select-all",
        include_bytes!("../assets/shell/cmd/select-all.png"),
    ),
    (
        "cmd/select-none",
        include_bytes!("../assets/shell/cmd/select-none.png"),
    ),
    ("cmd/share", include_bytes!("../assets/shell/cmd/share.png")),
    ("cmd/sort", include_bytes!("../assets/shell/cmd/sort.png")),
    (
        "cmd/view-details",
        include_bytes!("../assets/shell/cmd/view-details.png"),
    ),
    (
        "cmd/view-grid",
        include_bytes!("../assets/shell/cmd/view-grid.png"),
    ),
    (
        "cmd/view-list",
        include_bytes!("../assets/shell/cmd/view-list.png"),
    ),
    (
        "cmd/view-tiles",
        include_bytes!("../assets/shell/cmd/view-tiles.png"),
    ),
    ("cmd/zip", include_bytes!("../assets/shell/cmd/zip.png")),
    (
        "glyph/arrow-left",
        include_bytes!("../assets/shell/glyph/arrow-left.png"),
    ),
    (
        "glyph/arrow-right",
        include_bytes!("../assets/shell/glyph/arrow-right.png"),
    ),
    (
        "glyph/arrow-up",
        include_bytes!("../assets/shell/glyph/arrow-up.png"),
    ),
    (
        "glyph/check",
        include_bytes!("../assets/shell/glyph/check.png"),
    ),
    (
        "glyph/chevron-down",
        include_bytes!("../assets/shell/glyph/chevron-down.png"),
    ),
    (
        "glyph/chevron-left",
        include_bytes!("../assets/shell/glyph/chevron-left.png"),
    ),
    (
        "glyph/chevron-right",
        include_bytes!("../assets/shell/glyph/chevron-right.png"),
    ),
    (
        "glyph/chevron-up",
        include_bytes!("../assets/shell/glyph/chevron-up.png"),
    ),
    (
        "glyph/clock",
        include_bytes!("../assets/shell/glyph/clock.png"),
    ),
    (
        "glyph/close",
        include_bytes!("../assets/shell/glyph/close.png"),
    ),
    (
        "glyph/compact",
        include_bytes!("../assets/shell/glyph/compact.png"),
    ),
    (
        "glyph/computer",
        include_bytes!("../assets/shell/glyph/computer.png"),
    ),
    (
        "glyph/desktop",
        include_bytes!("../assets/shell/glyph/desktop.png"),
    ),
    (
        "glyph/documents",
        include_bytes!("../assets/shell/glyph/documents.png"),
    ),
    (
        "glyph/downloads",
        include_bytes!("../assets/shell/glyph/downloads.png"),
    ),
    (
        "glyph/drive",
        include_bytes!("../assets/shell/glyph/drive.png"),
    ),
    (
        "glyph/eject",
        include_bytes!("../assets/shell/glyph/eject.png"),
    ),
    (
        "glyph/external",
        include_bytes!("../assets/shell/glyph/external.png"),
    ),
    ("glyph/eye", include_bytes!("../assets/shell/glyph/eye.png")),
    (
        "glyph/folder",
        include_bytes!("../assets/shell/glyph/folder.png"),
    ),
    (
        "glyph/grid",
        include_bytes!("../assets/shell/glyph/grid.png"),
    ),
    (
        "glyph/home",
        include_bytes!("../assets/shell/glyph/home.png"),
    ),
    (
        "glyph/link",
        include_bytes!("../assets/shell/glyph/link.png"),
    ),
    (
        "glyph/list",
        include_bytes!("../assets/shell/glyph/list.png"),
    ),
    (
        "glyph/more",
        include_bytes!("../assets/shell/glyph/more.png"),
    ),
    (
        "glyph/music",
        include_bytes!("../assets/shell/glyph/music.png"),
    ),
    (
        "glyph/network",
        include_bytes!("../assets/shell/glyph/network.png"),
    ),
    (
        "glyph/new-folder",
        include_bytes!("../assets/shell/glyph/new-folder.png"),
    ),
    (
        "glyph/pictures",
        include_bytes!("../assets/shell/glyph/pictures.png"),
    ),
    ("glyph/pin", include_bytes!("../assets/shell/glyph/pin.png")),
    (
        "glyph/refresh",
        include_bytes!("../assets/shell/glyph/refresh.png"),
    ),
    (
        "glyph/search",
        include_bytes!("../assets/shell/glyph/search.png"),
    ),
    (
        "glyph/server",
        include_bytes!("../assets/shell/glyph/server.png"),
    ),
    (
        "glyph/share",
        include_bytes!("../assets/shell/glyph/share.png"),
    ),
    (
        "glyph/sidebar",
        include_bytes!("../assets/shell/glyph/sidebar.png"),
    ),
    (
        "glyph/sort",
        include_bytes!("../assets/shell/glyph/sort.png"),
    ),
    (
        "glyph/star",
        include_bytes!("../assets/shell/glyph/star.png"),
    ),
    ("glyph/tag", include_bytes!("../assets/shell/glyph/tag.png")),
    (
        "glyph/trash",
        include_bytes!("../assets/shell/glyph/trash.png"),
    ),
    (
        "glyph/video",
        include_bytes!("../assets/shell/glyph/video.png"),
    ),
];

thread_local! {
    static TEXTURES: RefCell<HashMap<(&'static str, u32), TextureHandle>> =
        RefCell::new(HashMap::new());
}

fn find(name: &str) -> Option<(&'static str, &'static [u8])> {
    ART.iter().find(|(id, _)| *id == name).copied()
}

/// Scale with premultiplied colour, so transparent edges do not turn dark.
fn scaled(bytes: &[u8], pixels: u32) -> Option<egui::ColorImage> {
    let mut picture = image::load_from_memory(bytes).ok()?.to_rgba8();
    for pixel in picture.pixels_mut() {
        let alpha = u16::from(pixel.0[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let small = image::imageops::resize(
        &picture,
        pixels,
        pixels,
        image::imageops::FilterType::CatmullRom,
    );
    Some(egui::ColorImage::new(
        [pixels as usize, pixels as usize],
        small
            .pixels()
            .map(|pixel| {
                let [r, g, b, a] = pixel.0;
                Color32::from_rgba_premultiplied(r.min(a), g.min(a), b.min(a), a)
            })
            .collect(),
    ))
}

/// Paint a square picture centred in `rect`, on whole screen pixels.
pub fn paint(painter: &Painter, name: &str, rect: Rect, tint: Color32) {
    let Some((id, bytes)) = find(name) else {
        debug_assert!(false, "unknown shell picture {name}");
        return;
    };
    let scale = painter.ctx().pixels_per_point();
    let side = rect.width().min(rect.height());
    let pixels = ((side * scale).round() as u32).clamp(8, 256);
    let texture = TEXTURES.with_borrow_mut(|textures| {
        if let Some(texture) = textures.get(&(id, pixels)) {
            return Some(texture.id());
        }
        let texture = painter.ctx().load_texture(
            format!("shell-{id}-{pixels}"),
            scaled(bytes, pixels)?,
            egui::TextureOptions::LINEAR,
        );
        let texture_id = texture.id();
        textures.insert((id, pixels), texture);
        Some(texture_id)
    });
    let Some(texture) = texture else { return };
    let side = pixels as f32 / scale;
    let corner = rect.center() - egui::vec2(side, side) * 0.5;
    let corner = egui::pos2(
        (corner.x * scale).round() / scale,
        (corner.y * scale).round() / scale,
    );
    painter.image(
        texture,
        Rect::from_min_size(corner, egui::vec2(side, side)),
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_decodes_and_scales_without_coloured_halo() {
        for (name, bytes) in ART {
            for pixels in [16, 48] {
                let picture = scaled(bytes, pixels).unwrap_or_else(|| panic!("{name}"));
                // Thin glyph lines cover a 16 pixel cell only in part.
                assert!(picture.pixels.iter().any(|pixel| pixel.a() > 110), "{name}");
                assert!(
                    picture
                        .pixels
                        .iter()
                        .all(|pixel| pixel.r().max(pixel.g()).max(pixel.b()) <= pixel.a()),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn each_shell_has_the_whole_place_and_document_set() {
        for shell in ["ten", "luna", "mac"] {
            for name in [
                "app",
                "archive",
                "audio",
                "bin",
                "code",
                "computer",
                "desktop",
                "documents",
                "downloads",
                "drive",
                "file",
                "folder",
                "home",
                "image",
                "link",
                "music",
                "network",
                "pdf",
                "pictures",
                "sheet",
                "slides",
                "text",
                "video",
                "videos",
                "writing",
            ] {
                assert!(find(&format!("{shell}/{name}")).is_some(), "{shell}/{name}");
            }
        }
    }
}
