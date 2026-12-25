mod active_recipe;
mod active_theme;
mod aero;
mod app;
mod aqua;
mod archive;
mod benchmark;
mod chromeos;
mod classic98;
mod clipboard;
mod config;
mod custom_actions;
mod desktop;
mod dir_watch;
mod discovery;
mod duplicates;
mod external_drag;
mod file_view;
mod filesystem;
mod finder;
mod folder_tree;
mod i18n;
mod i18n_eu;
mod i18n_ro;
mod journal;
mod keyring;
mod launch;
mod location;
mod metadata;
mod network_mounts;
mod network_page;
mod open_with;
mod operation_queue;
mod picker;
mod portal;
mod preview;
mod remote_download;
mod remote_upload;
mod remote_upload_journal;
mod remote_upload_sftp;
mod remote_upload_smb;
mod shell_art;
mod shell_components;
mod shell_renderer;
mod system_scheme;
mod tags;
mod theme;
mod theme_editor;
mod theme_events;
mod thumbnail;
mod transfer_history;
mod trash_index;
mod trash_view;
mod udisks2;
mod volume;
mod wayland_drag;
mod win10;
mod xdnd;

use std::{env, ffi::OsString, path::PathBuf};

fn location_argument(argument: OsString) -> Result<location::Location, &'static str> {
    location::Location::parse(argument)
}

fn invalid_argument(message: &str) -> ! {
    eprintln!("ricefield: {message}");
    std::process::exit(2)
}

fn xwayland_dnd_available(wayland: bool, x11: bool) -> bool {
    // X11's native XDND receive path is available via XWayland on desktops
    // where winit 0.30's Wayland backend cannot deliver dropped files.
    wayland && x11
}

fn main() -> eframe::Result {
    // Portal picker is isolated from the ordinary Explorer and its settings.
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--file-picker")) {
        if env::args_os().len() != 2 {
            invalid_argument("--file-picker must be used on its own");
        }
        system_scheme::publish(system_scheme::current());
        return picker::run();
    }
    let mut selected_theme = None;
    let mut theme_file = None;
    let mut check_theme_file = None;
    let mut locations = Vec::<location::Location>::new();
    let mut show_trash = false;
    let mut separate_window = false;
    let mut file_manager_service = false;
    let mut xwayland_dnd = false;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!(
                    "RiceField {}\nUsage: ricefield [--theme ID] [--theme-file FILE] [LOCATION ...]\n       ricefield --check-theme-file FILE\n\n--version        Show the package version\n--list-themes    Show bundled profiles\n--theme ID       Select a RiceBowl visual profile\n--theme-file FILE  Load an external editable TOML theme or RiceProfile v1\n--check-theme-file FILE  Validate an external theme/RiceProfile without opening a GUI\n--separate-window  Open a secondary window without saving its tab session\n--file-manager-service  Offer FileManager1 on the session bus (opt-in; existing owner wins)\n--file-picker  Internal bounded selection protocol for XDG FileChooser\n--xwayland-dnd  Use XWayland/XDND for incoming external file drops (requires both displays)\n--benchmark      Measure disposable 100k-entry and verified-copy fixtures\n\nLocations accept local paths, file://, smb://, sftp://, dav(s):// and mtp:// URIs; trash:/// opens the Trash. Network tabs offer read-only browsing, previews and explicit local downloads. WebDAV, SFTP and SMB offer conditional single-file uploads after server-specific atomic no-replace probes; unsupported servers fail closed and MTP writes remain disabled. Credentials belong in RiceField's connection prompt, never in command-line URIs.\n\nLocal Archive menu: browse, verify, extract selected, and create ZIP/tar.gz/tar.xz/tar.zst/7z (system libarchive required); masked password prompts and optional AES-256 ZIP creation. Encrypted 7z/RAR support depends on the system backend.\n\nKeyboard: F3 two-folder split view, Ctrl+Shift+N separate window, Ctrl+L path, Ctrl+F search, Ctrl+T/W open/close tab, Ctrl+Shift+T reopen, Ctrl+Shift+PageUp/PageDown reorder; Ctrl+C/X/V copy/cut/paste, Ctrl+Shift+D native external drag helper, F2 rename, Delete trash, Shift+Delete permanent delete, Ctrl+A select all, Ctrl+D duplicate file, Alt+Enter properties, Space preview, Ctrl+H hidden, Ctrl+R refresh.",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            Some("--version" | "-V") => {
                println!("RiceField {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--list-themes") => {
                for id in theme::RELEASED_IDS {
                    println!("{id}");
                }
                return Ok(());
            }
            Some("--separate-window") => separate_window = true,
            Some("--file-manager-service") => file_manager_service = true,
            Some("--xwayland-dnd") => xwayland_dnd = true,
            Some("--benchmark") => {
                if let Err(error) = benchmark::run() {
                    eprintln!("ricefield benchmark: {error}");
                    std::process::exit(1);
                }
                return Ok(());
            }
            Some("--theme") => {
                let theme = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .unwrap_or_else(|| invalid_argument("--theme requires a UTF-8 theme ID"));
                selected_theme = Some(theme);
            }
            Some("--theme-file") => {
                let path = args
                    .next()
                    .unwrap_or_else(|| invalid_argument("--theme-file requires a path"));
                theme_file = Some(PathBuf::from(path));
            }
            Some("--check-theme-file") => {
                let path = args
                    .next()
                    .unwrap_or_else(|| invalid_argument("--check-theme-file requires a path"));
                check_theme_file = Some(PathBuf::from(path));
            }
            Some("--") => {
                for location in args.by_ref() {
                    if location.to_str().is_some_and(is_trash_uri) {
                        show_trash = true;
                        continue;
                    }
                    let path =
                        location_argument(location).unwrap_or_else(|error| invalid_argument(error));
                    locations.push(path);
                }
            }
            Some(value) if value.starts_with('-') => {
                invalid_argument("Unknown option; see --help");
            }
            Some(value) if is_trash_uri(value) => show_trash = true,
            _ => {
                let path = location_argument(arg).unwrap_or_else(|error| invalid_argument(error));
                locations.push(path);
            }
        }
    }
    if let Some(path) = check_theme_file {
        if selected_theme.is_some()
            || theme_file.is_some()
            || !locations.is_empty()
            || show_trash
            || separate_window
            || file_manager_service
            || xwayland_dnd
        {
            invalid_argument("--check-theme-file must be used on its own");
        }
        if let Err(error) = theme::Theme::from_file(&path) {
            invalid_argument(&format!("invalid theme: {error}"));
        }
        println!("Valid RiceField theme: {}", path.display());
        return Ok(());
    }
    // RiceBowl supplies a disposable profile only to clients launched inside
    // its session. Explicit CLI options always take precedence.
    system_scheme::publish(system_scheme::current());
    let startup = app::Startup::new(selected_theme, theme_file);
    if xwayland_dnd {
        if !xwayland_dnd_available(
            env::var_os("WAYLAND_DISPLAY").is_some(),
            env::var_os("DISPLAY").is_some(),
        ) {
            invalid_argument("--xwayland-dnd requires WAYLAND_DISPLAY and DISPLAY (XWayland)");
        }
        // SAFETY: performed on the main thread before eframe creates the
        // event loop or any background threads. winit 0.30 documents this as
        // its supported Linux backend selection mechanism.
        unsafe { env::remove_var("WAYLAND_DISPLAY") };
    }
    let icon = image::load_from_memory(include_bytes!("../assets/ricefield.png"))
        .expect("embedded PNG icon")
        .to_rgba8();
    let (width, height) = icon.dimensions();
    let icon = eframe::egui::IconData {
        rgba: icon.into_raw(),
        width,
        height,
    };
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([680.0, 440.0])
            .with_decorations(!startup.draws_frame())
            .with_transparent(true)
            .with_icon(std::sync::Arc::new(icon)),
        ..Default::default()
    };
    eframe::run_native(
        "RiceField",
        options,
        Box::new(move |creation| {
            let mut explorer = app::Explorer::new(
                &creation.egui_ctx,
                startup,
                locations,
                separate_window,
                file_manager_service,
            );
            if show_trash {
                explorer.open_trash_browser();
            }
            Ok(Box::new(explorer))
        }),
    )
}

/// The desktop's Trash icon opens `trash:///`: RiceField has its own trash
/// browser, so only the root is meaningful and no location is created.
fn is_trash_uri(value: &str) -> bool {
    matches!(value, "trash:" | "trash:/" | "trash:///")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_trash_root_opens_the_trash_browser() {
        for uri in ["trash:", "trash:/", "trash:///"] {
            assert!(is_trash_uri(uri));
        }
        for uri in ["trash:///a", "trash://host", "/trash", "Trash:///x"] {
            assert!(!is_trash_uri(uri));
        }
    }

    #[test]
    fn xwayland_drag_mode_requires_both_backend_displays() {
        assert!(xwayland_dnd_available(true, true));
        assert!(!xwayland_dnd_available(true, false));
        assert!(!xwayland_dnd_available(false, true));
        assert!(!xwayland_dnd_available(false, false));
    }

    #[test]
    fn local_file_uris_preserve_paths() {
        assert_eq!(
            location_argument("file:///tmp/a%20b%23c".into()).unwrap(),
            location::Location::Local(PathBuf::from("/tmp/a b#c"))
        );
        assert_eq!(
            location_argument("file://LOCALHOST/home/user".into()).unwrap(),
            location::Location::Local(PathBuf::from("/home/user"))
        );
        assert_eq!(
            location_argument("FILE:///tmp/README".into()).unwrap(),
            location::Location::Local(PathBuf::from("/tmp/README"))
        );
        assert_eq!(
            location_argument("notes:2026".into()).unwrap(),
            location::Location::Local(PathBuf::from("notes:2026"))
        );
    }

    #[test]
    fn remote_uris_enter_the_read_only_backend() {
        for (uri, scheme) in [
            ("smb://server/share", location::RemoteScheme::Smb),
            ("sftp://example.org/home", location::RemoteScheme::Sftp),
            ("davs://example.org/drive", location::RemoteScheme::Davs),
            ("mtp://[usb:001,008]/", location::RemoteScheme::Mtp),
        ] {
            assert_eq!(
                location_argument(uri.into()).unwrap(),
                location::Location::Remote(location::RemoteLocation {
                    scheme,
                    uri: uri.into()
                })
            );
        }
    }

    #[test]
    fn malformed_uris_are_rejected_before_backend_use() {
        for uri in [
            "smb://name:password@server/share",
            "trash:///",
            "file://remote-host/home",
            "file:///tmp/a%XXb",
            "file:///tmp/a%00b",
            "file:///tmp/name#fragment",
        ] {
            assert!(location_argument(uri.into()).is_err(), "accepted: {uri}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_non_utf8_names_survive_argument_parsing() {
        use std::os::unix::ffi::OsStringExt;
        let raw = OsString::from_vec(b"/tmp/\xffname".to_vec());
        assert_eq!(
            location_argument(raw.clone()).unwrap(),
            location::Location::Local(raw.into())
        );
        assert_eq!(
            location_argument("file:///tmp/%FFname".into()).unwrap(),
            location::Location::Local(OsString::from_vec(b"/tmp/\xffname".to_vec()).into())
        );
    }
}
