//! The drive overview ("This PC", "My Computer") and everything about drives.

use super::*;

/// One drive, mounted or not, or one saved network address.
#[derive(Clone)]
pub(super) struct Drive {
    /// Mount point; a made-up key for anything that is not mounted.
    pub(super) path: PathBuf,
    pub(super) title: String,
    pub(super) network: bool,
    pub(super) removable: bool,
    pub(super) reachable: bool,
    /// Free and total bytes.
    space: Option<(u64, u64)>,
    device: Option<crate::udisks2::DeviceVolume>,
    uri: Option<String>,
    mounted: bool,
}

impl Drive {
    pub(super) fn picture(&self) -> &'static str {
        if self.network { "network" } else { "drive" }
    }

    pub(super) fn glyph(&self) -> &'static str {
        if self.network {
            "glyph/server"
        } else if self.removable {
            "glyph/external"
        } else {
            "glyph/drive"
        }
    }

    /// Whether the sidebar offers the eject button.
    pub(super) fn can_eject(&self) -> bool {
        self.mounted && self.path != Path::new("/")
    }
}

/// A drive or folder tile together with the group it belongs to.
pub(super) struct Group {
    title: String,
    pub(super) places: Vec<(String, PathBuf)>,
    pub(super) drives: Vec<Drive>,
}

/// GVfs names a share `smb-share:server=nas,share=media`; people know it as
/// "media (nas)".
fn share_title(name: &str) -> String {
    let Some((scheme, rest)) = name.split_once(':') else {
        return name.to_owned();
    };
    let value = |key: &str| {
        rest.split(',')
            .find_map(|part| part.strip_prefix(key)?.strip_prefix('='))
            .filter(|value| !value.is_empty())
    };
    match (value("share"), value("server").or_else(|| value("host"))) {
        (Some(share), Some(server)) => format!("{share} ({server})"),
        (None, Some(server)) => format!("{server} ({scheme})"),
        _ => name.to_owned(),
    }
}

impl Explorer {
    pub(super) fn root_label(&self, skin: Skin) -> String {
        match skin {
            Skin::Mac => i18n::tr("System"),
            _ => i18n::tr("Local Disk"),
        }
        .to_owned()
    }

    /// System disk, mounted drives, drives waiting to be mounted and saved
    /// network addresses, in this order.
    pub(super) fn drives(&self) -> Vec<Drive> {
        let skin = self.native_skin().unwrap_or(Skin::Ten);
        let mut output = vec![Drive {
            path: PathBuf::from("/"),
            title: self.root_label(skin),
            network: false,
            removable: false,
            reachable: true,
            space: self.volume_space.get(Path::new("/")).copied(),
            device: None,
            uri: None,
            mounted: true,
        }];
        for volume in &self.volumes {
            // The bare GVfs mount only holds the shares listed beside it.
            if volume.path == Path::new("/") || volume.path.ends_with("gvfs") {
                continue;
            }
            let device = self
                .device_volumes
                .iter()
                .find(|device| device.mount_paths.contains(&volume.path))
                .cloned();
            let title = device
                .as_ref()
                .map(|device| device.label.clone())
                .filter(|label| !label.trim().is_empty())
                .unwrap_or_else(|| {
                    volume
                        .path
                        .file_name()
                        .map(|name| share_title(&name.to_string_lossy()))
                        .unwrap_or_else(|| volume.path.display().to_string())
                });
            output.push(Drive {
                title,
                network: volume.network,
                removable: device.as_ref().is_some_and(|device| device.removable),
                reachable: !network_mounts::covers(&self.unreachable_mounts, &volume.path),
                space: self.volume_space.get(&volume.path).copied(),
                path: volume.path.clone(),
                device,
                uri: None,
                mounted: true,
            });
        }
        for device in &self.device_volumes {
            if device.mount_paths.is_empty() {
                output.push(Drive {
                    path: PathBuf::from(format!("device:{}", device.object_path)),
                    title: device.label.clone(),
                    network: false,
                    removable: device.removable,
                    reachable: true,
                    space: None,
                    device: Some(device.clone()),
                    uri: None,
                    mounted: false,
                });
            }
        }
        for uri in &self.config.remote_favorites {
            if matches!(Location::parse(uri.clone().into()), Ok(Location::Remote(_))) {
                output.push(Drive {
                    path: PathBuf::from(format!("remote:{uri}")),
                    title: network_favorite_label(uri),
                    network: true,
                    removable: false,
                    reachable: true,
                    space: None,
                    device: None,
                    uri: Some(uri.clone()),
                    mounted: false,
                });
            }
        }
        output
    }

    pub(super) fn open_drive(&mut self, drive: &Drive) {
        if let Some(uri) = &drive.uri {
            self.navigate_remote(uri.clone());
        } else if drive.mounted {
            self.navigate(drive.path.clone());
        } else if let Some(device) = &drive.device
            && !self.volume_busy
        {
            if device.encrypted && !device.unlocked {
                volume::clear_password(&mut self.volume_unlock_password);
                self.volume_unlock_target =
                    Some((device.object_path.clone(), device.label.clone()));
            } else {
                self.start_volume_action(
                    VolumeAction::MountDevice(device.object_path.clone()),
                    false,
                );
            }
        }
    }

    pub(super) fn eject_drive(&mut self, drive: &Drive) {
        if self.volume_busy || !drive.can_eject() {
            return;
        }
        self.volume_confirm = Some(match &drive.device {
            Some(device) if device.ejectable => VolumeAction::EjectDrive(device.drive_path.clone()),
            Some(device) => VolumeAction::UnmountDevice {
                object_path: device.object_path.clone(),
                mount_point: drive.path.clone(),
            },
            None => VolumeAction::Unmount(drive.path.clone()),
        });
    }

    /// Entries a drive adds to the menu of an ordinary place.
    pub(super) fn drive_menu(&mut self, ui: &mut Ui, look: &Look, drive: &Drive) {
        if drive.can_eject() {
            menu_line(ui, look);
            let label = match (look.skin, drive.network) {
                (Skin::Mac, _) => i18n::tr("Eject"),
                (_, true) => i18n::tr("Disconnect"),
                (_, false) => i18n::tr("Eject"),
            };
            if menu_item(ui, look, None, label, "", !self.volume_busy) {
                self.eject_drive(drive);
            }
        }
        if let Some(device) = &drive.device {
            if device.encrypted
                && device.unlocked
                && menu_item(
                    ui,
                    look,
                    None,
                    i18n::tr("Lock drive"),
                    "",
                    !self.volume_busy,
                )
            {
                self.volume_confirm = Some(VolumeAction::LockEncrypted(device.object_path.clone()));
            }
            if device.can_power_off
                && menu_item(
                    ui,
                    look,
                    None,
                    i18n::tr("Safely remove device"),
                    "",
                    !self.volume_busy,
                )
            {
                self.volume_confirm = Some(VolumeAction::PowerOffDrive(device.drive_path.clone()));
            }
        }
        if let Some(uri) = &drive.uri
            && menu_item(ui, look, None, i18n::tr("Remove"), "", true)
        {
            self.config.remote_favorites.retain(|kept| kept != uri);
            self.dirty_config = true;
        }
        if drive.mounted {
            menu_line(ui, look);
            if menu_item(ui, look, None, i18n::tr("Properties"), "", drive.reachable) {
                self.open_properties(drive.path.clone());
            }
        }
    }

    /// Menu of a drive row, also for drives that are not mounted.
    pub(super) fn any_drive_menu(&mut self, ui: &mut Ui, look: &Look, drive: &Drive) {
        if drive.mounted {
            self.place_menu(ui, look, &drive.path);
        } else {
            if menu_item(ui, look, None, i18n::tr("Open"), "", !self.volume_busy) {
                self.open_drive(drive);
            }
            self.drive_menu(ui, look, drive);
        }
    }

    pub(super) fn network_menu(&mut self, ui: &mut Ui, look: &Look) {
        let connect = match look.skin {
            Skin::Mac => i18n::tr("Connect to Server…"),
            _ => i18n::tr("Map network drive…"),
        };
        if menu_item(ui, look, None, connect, "", true) {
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
    }

    pub(super) fn open_discovery(&mut self) {
        self.discovery_open = true;
        if self.discovery_hosts.is_empty() {
            self.start_discovery();
        }
    }

    pub(super) fn computer_groups(&self, skin: Skin) -> Vec<Group> {
        let drives = self.drives();
        let pick = |test: &dyn Fn(&Drive) -> bool| -> Vec<Drive> {
            drives.iter().filter(|drive| test(drive)).cloned().collect()
        };
        let folders = |labels: &[&str]| -> Vec<(String, PathBuf)> {
            labels
                .iter()
                .filter_map(|label| {
                    let (name, path) = self.places.iter().find(|(name, _)| name == label)?;
                    Some((i18n::tr(name).to_owned(), path.clone()))
                })
                .collect()
        };
        let group = |title: &'static str, places, drives| Group {
            title: i18n::tr(title).to_owned(),
            places,
            drives,
        };
        match skin {
            Skin::Ten | Skin::Phantom => {
                let mut places = folders(&[
                    "Desktop",
                    "Documents",
                    "Downloads",
                    "Music",
                    "Pictures",
                    "Videos",
                ]);
                places.sort_by_key(|(name, _)| name.to_lowercase());
                vec![
                    group("Folders", places, Vec::new()),
                    group(
                        "Devices and drives",
                        Vec::new(),
                        pick(&|drive| !drive.network),
                    ),
                    group(
                        "Network locations",
                        Vec::new(),
                        pick(&|drive| drive.network),
                    ),
                ]
            }
            Skin::Luna => {
                let mut places = folders(&["Documents"]);
                places.push((i18n::tr("Home").to_owned(), config::home()));
                vec![
                    group("Files Stored on This Computer", places, Vec::new()),
                    group(
                        "Hard Disk Drives",
                        Vec::new(),
                        pick(&|drive| !drive.network && !drive.removable),
                    ),
                    group(
                        "Devices with Removable Storage",
                        Vec::new(),
                        pick(&|drive| !drive.network && drive.removable),
                    ),
                    group("Network Drives", Vec::new(), pick(&|drive| drive.network)),
                ]
            }
            Skin::Mac => vec![Group {
                title: String::new(),
                places: Vec::new(),
                drives,
            }],
        }
        .into_iter()
        .filter(|group| !group.places.is_empty() || !group.drives.is_empty())
        .collect()
    }

    pub(super) fn computer_page(&mut self, ui: &mut Ui, look: &Look) {
        let frame = egui::Frame::new().fill(look.content);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let background = ui.interact(
                ui.max_rect(),
                ui.scope_id().with("computer_background"),
                Sense::click(),
            );
            if background.clicked() {
                self.native.page_selected = None;
            }
            context_menu(look, &background, |ui| {
                if menu_item(ui, look, None, i18n::tr("Refresh"), "", true) {
                    self.refresh_drives();
                }
                menu_line(ui, look);
                self.network_menu(ui, look);
                menu_line(ui, look);
                self.more_menu(ui, look, None);
            });
            egui::ScrollArea::vertical()
                .id_salt("computer_page")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for group in self.computer_groups(look.skin) {
                        self.computer_group(ui, look, &group);
                    }
                    ui.add_space(12.0);
                });
        });
    }

    /// Ask for the list of drives now instead of at the next regular check.
    pub(super) fn refresh_drives(&mut self) {
        self.network_checked = None;
        self.last_refresh_check = Instant::now() - Duration::from_secs(60);
    }

    fn computer_group(&mut self, ui: &mut Ui, look: &Look, group: &Group) {
        let count = group.places.len() + group.drives.len();
        let (head, cell, pad) = match look.skin {
            Skin::Ten | Skin::Phantom => (34.0, vec2(258.0, 62.0), 16.0),
            Skin::Luna => (38.0, vec2(226.0, 60.0), 14.0),
            Skin::Mac => (16.0, vec2(128.0, 126.0), 18.0),
        };
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, head), Sense::hover());
        let painter = ui.painter().clone();
        match look.skin {
            Skin::Ten | Skin::Phantom => {
                let ink = if look.dark {
                    rgb(0xdedede)
                } else {
                    rgb(0x1e3287)
                };
                let middle = rect.center().y + 3.0;
                shell_art::paint(
                    &painter,
                    "glyph/chevron-down",
                    Rect::from_center_size(pos2(rect.left() + 13.0, middle), vec2(9.0, 9.0)),
                    look.muted,
                );
                let title = text(
                    &painter,
                    pos2(rect.left() + 24.0, middle),
                    Align2::LEFT_CENTER,
                    &format!("{} ({count})", group.title),
                    look.font(),
                    ink,
                    width - 50.0,
                );
                painter.hline(
                    title.right() + 8.0..=rect.right() - 14.0,
                    middle.floor() + 0.5,
                    Stroke::new(1.0, if look.dark { look.line } else { rgb(0xe2e2e2) }),
                );
            }
            Skin::Luna => {
                let title = text(
                    &painter,
                    pos2(rect.left() + 14.0, rect.center().y + 2.0),
                    Align2::LEFT_CENTER,
                    &group.title,
                    look.bold(),
                    look.text,
                    width - 30.0,
                );
                // The line fades from blue to nothing, like the original.
                let y = title.bottom() + 3.0;
                let mut mesh = egui::Mesh::default();
                let (left, right) = (rect.left(), rect.left() + (width * 0.72).min(420.0));
                for (x, color) in [(left, rgb(0x70bfff)), (right, Color32::WHITE)] {
                    mesh.colored_vertex(pos2(x, y), color);
                    mesh.colored_vertex(pos2(x, y + 1.0), color);
                }
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(1, 2, 3);
                painter.add(mesh);
            }
            Skin::Mac => {}
        }
        let columns = (((width - pad * 2.0) / cell.x).floor() as usize).max(1);
        let rows = count.div_ceil(columns);
        let (area, _) = ui.allocate_exact_size(
            vec2(
                width,
                rows as f32 * cell.y + if look.skin == Skin::Luna { 8.0 } else { 4.0 },
            ),
            Sense::hover(),
        );
        let place = |index: usize| {
            Rect::from_min_size(
                area.min
                    + vec2(
                        pad + (index % columns) as f32 * cell.x,
                        (index / columns) as f32 * cell.y,
                    ),
                cell - vec2(6.0, 4.0),
            )
        };
        for (index, (name, path)) in group.places.iter().enumerate() {
            let rect = place(index);
            let response = self.page_tile(
                ui,
                look,
                rect,
                path,
                name,
                &self.path_picture(look, path),
                1.0,
            );
            if response.double_clicked() || opened_by_key(ui, &response) {
                self.navigate(path.clone());
            }
            context_menu(look, &response, |ui| self.place_menu(ui, look, path));
        }
        for (index, drive) in group.drives.iter().enumerate() {
            let rect = place(index + group.places.len());
            let opacity = if drive.reachable && (drive.mounted || drive.network) {
                1.0
            } else {
                0.5
            };
            let picture = if look.skin == Skin::Phantom && drive.removable && !drive.network {
                "removable".to_owned()
            } else {
                look.picture(drive.picture())
            };
            let response =
                self.page_tile(ui, look, rect, &drive.path, &drive.title, &picture, opacity);
            if look.skin == Skin::Ten {
                self.drive_space(ui, look, rect, drive);
            }
            let response = match (drive.space, drive.mounted) {
                (Some((free, total)), _) => response.on_hover_text(format!(
                    "{}: {}\n{}: {}",
                    i18n::tr("Free Space"),
                    short_size(free, look.skin),
                    i18n::tr("Total Size"),
                    short_size(total, look.skin),
                )),
                _ => response,
            };
            if response.double_clicked() || opened_by_key(ui, &response) {
                self.open_drive(drive);
            }
            context_menu(look, &response, |ui| self.any_drive_menu(ui, look, drive));
        }
    }

    /// Windows 10 shows how full a drive is below its name.
    fn drive_space(&self, ui: &Ui, look: &Look, rect: Rect, drive: &Drive) {
        let left = rect.left() + 58.0;
        let painter = ui.painter();
        let ink = if look.dark { rgb(0xb4b4b4) } else { look.muted };
        let below = pos2(left, rect.top() + 46.0);
        let note = if !drive.reachable {
            i18n::tr("Disconnected").to_owned()
        } else if let Some((free, total)) = drive.space.filter(|(_, total)| *total > 0) {
            let bar = Rect::from_min_size(
                pos2(left, rect.top() + 23.0),
                vec2((rect.right() - left - 12.0).max(10.0), 15.0),
            );
            let used = (total.saturating_sub(free) as f32 / total as f32).clamp(0.0, 1.0);
            painter.rect_filled(
                bar,
                0.0,
                if look.dark {
                    rgb(0x333333)
                } else {
                    rgb(0xe6e6e6)
                },
            );
            painter.rect_filled(
                Rect::from_min_size(bar.min, vec2(bar.width() * used, bar.height())),
                0.0,
                if used > 0.9 {
                    rgb(0xda2626)
                } else {
                    rgb(0x26a0da)
                },
            );
            painter.rect_stroke(
                bar,
                0.0,
                Stroke::new(
                    1.0,
                    if look.dark {
                        rgb(0x5a5a5a)
                    } else {
                        rgb(0xbcbcbc)
                    },
                ),
                StrokeKind::Inside,
            );
            i18n::template(
                "{free} free of {total}",
                &[
                    ("free", short_size(free, look.skin)),
                    ("total", short_size(total, look.skin)),
                ],
            )
        } else if !drive.mounted && !drive.network {
            i18n::tr("Not mounted").to_owned()
        } else {
            return;
        };
        text(
            painter,
            below,
            Align2::LEFT_CENTER,
            &note,
            look.font(),
            ink,
            rect.right() - left - 6.0,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn page_tile(
        &mut self,
        ui: &mut Ui,
        look: &Look,
        rect: Rect,
        key: &Path,
        name: &str,
        picture: &str,
        opacity: f32,
    ) -> Response {
        let response = hot(ui, rect, ("computer", key), name, true);
        if response.clicked() || response.secondary_clicked() || response.gained_focus() {
            self.native.page_selected = Some(key.to_path_buf());
        }
        let selected = self.native.page_selected.as_deref() == Some(key);
        let painter = ui.painter().clone();
        let tint = Color32::from_white_alpha((255.0 * opacity) as u8);
        match look.skin {
            Skin::Phantom => {
                if selected {
                    painter.rect_filled(rect, 0.0, Color32::from_rgb(0xd9, 0x04, 0x16));
                } else if response.hovered() {
                    painter.rect_filled(rect, 0.0, Color32::from_rgb(0x2a, 0x08, 0x0c));
                }
                let icon = Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(48.0, 48.0));
                paint_phantom_computer_icon(&painter, icon, picture);
                let has_bar = picture.ends_with("drive")
                    || picture.ends_with("network")
                    || picture.ends_with("removable");
                let y = if has_bar {
                    rect.top() + 12.0
                } else {
                    icon.center().y
                };
                text(
                    &painter,
                    pos2(rect.left() + 58.0, y),
                    Align2::LEFT_CENTER,
                    name,
                    look.font(),
                    if selected { Color32::WHITE } else { look.text },
                    rect.width() - 64.0,
                );
            }
            Skin::Ten => {
                if selected {
                    painter.rect_filled(rect, 0.0, look.select);
                } else if response.hovered() {
                    painter.rect_filled(rect, 0.0, look.hover);
                }
                let icon = Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(48.0, 48.0));
                shell_art::paint(&painter, picture, icon, tint);
                let has_bar = picture.ends_with("drive") || picture.ends_with("network");
                let y = if has_bar {
                    rect.top() + 12.0
                } else {
                    icon.center().y
                };
                text(
                    &painter,
                    pos2(rect.left() + 58.0, y),
                    Align2::LEFT_CENTER,
                    name,
                    look.font(),
                    look.text,
                    rect.width() - 64.0,
                );
            }
            Skin::Luna => {
                let icon = Rect::from_min_size(rect.min + vec2(2.0, 4.0), vec2(48.0, 48.0));
                shell_art::paint(&painter, picture, icon, tint);
                if selected {
                    shell_art::paint(
                        &painter,
                        picture,
                        icon,
                        Color32::from_rgba_unmultiplied(49, 106, 197, 110),
                    );
                }
                let area = Rect::from_min_max(
                    pos2(rect.left() + 56.0, icon.top()),
                    pos2(rect.right(), icon.bottom()),
                );
                self.line_pill(&painter, look, area, name, selected);
            }
            Skin::Mac => {
                let icon = Rect::from_center_size(
                    pos2(rect.center().x, rect.top() + 40.0),
                    vec2(64.0, 64.0),
                );
                if selected {
                    painter.rect_filled(
                        icon.expand(4.0),
                        6.0,
                        if look.dark {
                            Color32::from_white_alpha(38)
                        } else {
                            Color32::from_black_alpha(28)
                        },
                    );
                }
                shell_art::paint(&painter, picture, icon, tint);
                let top = pos2(rect.center().x, icon.bottom() + 8.0);
                self.pill(&painter, look, top, name, rect.width(), selected, 2.0, 4.0);
            }
        }
        response
    }
}

/// Distinct Noir-Comic icon for each Computer page entry kind, drawn
/// exclusively from the 48-icon Phantom pack when available.
fn paint_phantom_computer_icon(painter: &egui::Painter, icon: Rect, picture: &str) {
    let p = picture.to_ascii_lowercase();
    let sheet_name = if p.contains("removable") || p.contains("usb") {
        "app_store.png"
    } else if p.contains("network") || p.contains("server") {
        "app_browser.png"
    } else if p.contains("drive") || p.contains("disk") {
        "app_file_manager.png"
    } else if p.contains("trash") || p.contains("bin") {
        "app_trash_empty.png"
    } else if p.contains("home") {
        "app_home.png"
    } else if p.contains("doc") {
        "folder_documents.png"
    } else if p.contains("down") {
        "folder_downloads.png"
    } else if p.contains("music") || p.contains("audio") {
        "folder_music.png"
    } else if p.contains("pic") || p.contains("image") {
        "folder_pictures.png"
    } else if p.contains("vid") || p.contains("movie") {
        "folder_videos.png"
    } else if p.contains("code") || p.contains("dev") {
        "folder_code.png"
    } else {
        "folder_default.png"
    };
    if super::phantom::draw_sheet_icon(painter, icon, sheet_name) {
        return;
    }
    let ink = Color32::from_rgb(0x0a, 0x0a, 0x0c);
    let crimson = Color32::from_rgb(0xd9, 0x04, 0x16);
    let white = Color32::WHITE;
    let card = vec![
        pos2(icon.left() + 4.0, icon.top() + 2.0),
        pos2(icon.right() - 1.0, icon.top() + 2.0),
        pos2(icon.right() - 5.0, icon.bottom() - 2.0),
        pos2(icon.left(), icon.bottom() - 2.0),
    ];
    painter.add(egui::Shape::convex_polygon(
        card,
        ink,
        egui::Stroke::new(2.0, white),
    ));
    let stripe = vec![
        pos2(icon.left() + 3.0, icon.bottom() - 10.0),
        pos2(icon.right() - 4.0, icon.bottom() - 10.0),
        pos2(icon.right() - 6.0, icon.bottom() - 4.0),
        pos2(icon.left() + 1.0, icon.bottom() - 4.0),
    ];
    painter.add(egui::Shape::convex_polygon(
        stripe,
        crimson,
        egui::Stroke::NONE,
    ));

    let c = icon.center() - vec2(0.0, 3.0);
    let stroke = egui::Stroke::new(2.0, white);
    let kind = picture.rsplit('/').next().unwrap_or(picture);
    match kind {
        "drive" | "harddisk" | "disk" => {
            let body = Rect::from_center_size(c, vec2(26.0, 18.0));
            painter.rect_filled(body, 0.0, white);
            painter.circle_filled(pos2(c.x - 3.0, c.y), 5.5, ink);
            painter.circle_filled(pos2(c.x - 3.0, c.y), 2.0, white);
            painter.rect_filled(
                Rect::from_center_size(pos2(c.x + 8.0, c.y + 4.0), vec2(4.0, 3.0)),
                0.0,
                crimson,
            );
        }
        "removable" | "usb" | "external" => {
            painter.rect_stroke(
                Rect::from_center_size(pos2(c.x, c.y + 3.0), vec2(12.0, 15.0)),
                0.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.rect_filled(
                Rect::from_center_size(pos2(c.x, c.y - 7.0), vec2(8.0, 6.0)),
                0.0,
                white,
            );
            painter.rect_filled(
                Rect::from_center_size(pos2(c.x, c.y + 3.0), vec2(4.0, 7.0)),
                0.0,
                crimson,
            );
        }
        "network" | "server" => {
            painter.circle_stroke(c, 9.5, stroke);
            painter.line_segment([pos2(c.x - 9.5, c.y), pos2(c.x + 9.5, c.y)], stroke);
            painter.add(egui::Shape::closed_line(
                vec![
                    pos2(c.x, c.y - 9.5),
                    pos2(c.x + 4.5, c.y),
                    pos2(c.x, c.y + 9.5),
                    pos2(c.x - 4.5, c.y),
                ],
                egui::Stroke::new(1.6, white),
            ));
            painter.circle_filled(pos2(c.x + 7.0, c.y - 7.0), 2.8, crimson);
        }
        "home" => {
            let roof = vec![
                pos2(c.x, c.y - 10.0),
                pos2(c.x + 12.0, c.y),
                pos2(c.x - 12.0, c.y),
            ];
            painter.add(egui::Shape::convex_polygon(roof, white, egui::Stroke::NONE));
            painter.rect_filled(
                Rect::from_min_max(pos2(c.x - 8.5, c.y), pos2(c.x + 8.5, c.y + 10.0)),
                0.0,
                white,
            );
            painter.rect_filled(
                Rect::from_min_max(pos2(c.x - 2.5, c.y + 3.0), pos2(c.x + 2.5, c.y + 10.0)),
                0.0,
                crimson,
            );
        }
        "desktop" => {
            let screen = Rect::from_center_size(pos2(c.x, c.y - 2.0), vec2(22.0, 14.0));
            painter.rect_stroke(screen, 0.0, stroke, egui::StrokeKind::Middle);
            painter.rect_filled(screen.shrink(3.0), 0.0, crimson);
            painter.line_segment([pos2(c.x, c.y + 5.0), pos2(c.x, c.y + 9.0)], stroke);
            painter.line_segment(
                [pos2(c.x - 6.0, c.y + 9.5), pos2(c.x + 6.0, c.y + 9.5)],
                stroke,
            );
        }
        "documents" | "document" => {
            let page = Rect::from_center_size(c, vec2(17.0, 21.0));
            painter.rect_filled(page, 0.0, white);
            let fold = vec![
                pos2(page.right() - 6.0, page.top()),
                pos2(page.right(), page.top() + 6.0),
                pos2(page.right() - 6.0, page.top() + 6.0),
            ];
            painter.add(egui::Shape::convex_polygon(
                fold,
                crimson,
                egui::Stroke::NONE,
            ));
            for dy in [-3.0, 1.5, 6.0] {
                painter.line_segment(
                    [
                        pos2(page.left() + 3.0, c.y + dy),
                        pos2(page.right() - 3.0, c.y + dy),
                    ],
                    egui::Stroke::new(1.8, ink),
                );
            }
        }
        "downloads" | "download" => {
            painter.line_segment(
                [pos2(c.x, c.y - 10.0), pos2(c.x, c.y + 3.0)],
                egui::Stroke::new(3.0, white),
            );
            let arrow = vec![
                pos2(c.x - 6.5, c.y - 1.5),
                pos2(c.x + 6.5, c.y - 1.5),
                pos2(c.x, c.y + 5.5),
            ];
            painter.add(egui::Shape::convex_polygon(
                arrow,
                crimson,
                egui::Stroke::NONE,
            ));
            painter.line_segment(
                [pos2(c.x - 9.0, c.y + 9.0), pos2(c.x + 9.0, c.y + 9.0)],
                stroke,
            );
        }
        "music" | "audio" => {
            painter.line_segment(
                [pos2(c.x - 4.0, c.y + 5.0), pos2(c.x - 4.0, c.y - 8.0)],
                stroke,
            );
            painter.line_segment(
                [pos2(c.x + 6.0, c.y + 3.0), pos2(c.x + 6.0, c.y - 10.0)],
                stroke,
            );
            painter.line_segment(
                [pos2(c.x - 4.0, c.y - 8.0), pos2(c.x + 6.0, c.y - 10.0)],
                egui::Stroke::new(3.2, crimson),
            );
            painter.circle_filled(pos2(c.x - 6.5, c.y + 5.5), 3.6, white);
            painter.circle_filled(pos2(c.x + 3.5, c.y + 3.5), 3.6, white);
        }
        "pictures" | "picture" | "images" => {
            let frame = Rect::from_center_size(c, vec2(22.0, 17.0));
            painter.rect_stroke(frame, 0.0, stroke, egui::StrokeKind::Middle);
            let mtn = vec![
                pos2(frame.left() + 2.0, frame.bottom() - 2.0),
                pos2(c.x - 3.0, c.y - 2.0),
                pos2(c.x + 2.0, c.y + 2.0),
                pos2(c.x + 6.0, c.y - 4.0),
                pos2(frame.right() - 2.0, frame.bottom() - 2.0),
            ];
            painter.add(egui::Shape::line(mtn, egui::Stroke::new(2.0, white)));
            painter.circle_filled(pos2(frame.left() + 6.0, frame.top() + 5.0), 2.5, crimson);
        }
        "videos" | "video" | "movies" => {
            let frame = Rect::from_center_size(c, vec2(22.0, 17.0));
            painter.rect_stroke(frame, 0.0, stroke, egui::StrokeKind::Middle);
            let play = vec![
                pos2(c.x - 3.5, c.y - 4.5),
                pos2(c.x + 5.5, c.y),
                pos2(c.x - 3.5, c.y + 4.5),
            ];
            painter.add(egui::Shape::convex_polygon(
                play,
                crimson,
                egui::Stroke::NONE,
            ));
        }
        "trash" | "bin" => {
            painter.line_segment(
                [pos2(c.x - 9.0, c.y - 6.0), pos2(c.x + 9.0, c.y - 6.0)],
                stroke,
            );
            painter.rect_filled(
                Rect::from_center_size(pos2(c.x, c.y - 8.5), vec2(7.0, 2.5)),
                0.0,
                crimson,
            );
            painter.rect_stroke(
                Rect::from_min_max(pos2(c.x - 7.0, c.y - 4.0), pos2(c.x + 7.0, c.y + 9.0)),
                0.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.line_segment(
                [pos2(c.x - 2.5, c.y - 2.0), pos2(c.x - 2.5, c.y + 7.0)],
                egui::Stroke::new(1.5, white),
            );
            painter.line_segment(
                [pos2(c.x + 2.5, c.y - 2.0), pos2(c.x + 2.5, c.y + 7.0)],
                egui::Stroke::new(1.5, white),
            );
        }
        _ => {
            let tab = Rect::from_min_max(pos2(c.x - 11.0, c.y - 9.0), pos2(c.x - 1.0, c.y - 4.0));
            let body = Rect::from_min_max(pos2(c.x - 11.0, c.y - 5.0), pos2(c.x + 11.0, c.y + 9.0));
            painter.rect_filled(tab, 0.0, crimson);
            painter.rect_filled(body, 0.0, white);
            painter.rect_filled(
                Rect::from_min_size(pos2(c.x - 8.0, c.y - 2.0), vec2(12.0, 2.5)),
                0.0,
                ink,
            );
        }
    }
}

fn opened_by_key(ui: &Ui, response: &Response) -> bool {
    response.has_focus() && ui.input(|input| input.key_pressed(Key::Enter))
}

#[cfg(test)]
mod tests {
    use super::share_title;

    #[test]
    fn gvfs_shares_get_readable_names() {
        assert_eq!(
            share_title("smb-share:server=nas,share=media"),
            "media (nas)"
        );
        assert_eq!(share_title("sftp:host=pi,user=me"), "pi (sftp)");
        assert_eq!(share_title("media"), "media");
        assert_eq!(share_title("odd:name"), "odd:name");
    }
}
