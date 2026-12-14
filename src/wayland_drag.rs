//! Outgoing Wayland drag-and-drop source attached to winit's own `wl_display`.
//!
//! winit 0.30 (eframe 0.37) neither exposes the pointer button serial nor a
//! `wl_data_device`, so it cannot start a desktop drag on Wayland. Like
//! smithay-clipboard, this module attaches a second event queue to the display
//! winit already owns (`Backend::from_foreign_display`), binds its own
//! `wl_seat`/`wl_pointer`/`wl_data_device`, and records the serial and surface
//! of the latest primary button press. When an internal file drag leaves the
//! window while the button is still held, [`WaylandDragSource::start_drag`]
//! calls `wl_data_device.start_drag` with that serial, offering
//! `text/uri-list`, plain text, `x-special/gnome-copied-files` and a private
//! marker type, with a small drag icon.
//!
//! The compositor's implicit grab still belongs to RiceField's own surface at
//! that moment (labwc keeps pointer focus on the pressed surface), so the
//! serial validates. A drag that comes back and is dropped onto RiceField's
//! own window is reported as [`NativeDragOutcome::ReturnedToWindow`], so the
//! internal copy/move still happens. Nothing here deletes or moves files:
//! targets copy or move `file://` URIs themselves.

use std::{
    ffi::c_void,
    fs::File,
    io::Write,
    os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
};

use wayland_backend::client::Backend;
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_data_source::{self, WlDataSource},
        wl_pointer::{self, WlPointer},
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};

use crate::xdnd::{NativeDragOutcome, encode_gnome_copied_files, encode_uri_list};

/// Linux evdev code of the primary (left) mouse button.
const BTN_LEFT: u32 = 0x110;
/// Private type that lets RiceField recognise its own drag coming back.
pub const MARKER_MIME: &str = "application/x-ricefield-drag";
const URI_LIST: &str = "text/uri-list";
const MIME_TYPES: [&str; 6] = [
    URI_LIST,
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "x-special/gnome-copied-files",
    MARKER_MIME,
];
/// Logical edge length of the drag icon.
const ICON_SIZE: i32 = 40;

/// Bytes served for one offered MIME type, or `None` if it is not offered.
pub fn payload_for(mime: &str, paths: &[PathBuf]) -> Option<Vec<u8>> {
    match mime {
        URI_LIST => Some(encode_uri_list(paths)),
        "text/plain;charset=utf-8" | "text/plain" | "UTF8_STRING" => Some(
            paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("\n")
                .into_bytes(),
        ),
        "x-special/gnome-copied-files" => Some(encode_gnome_copied_files(paths, false)),
        MARKER_MIME => Some(std::process::id().to_string().into_bytes()),
        _ => None,
    }
}

/// Premultiplied ARGB8888 (little endian: B, G, R, A) icon of up to three
/// stacked document cards, `ICON_SIZE * scale` pixels square.
pub fn drag_icon_pixels(count: usize, scale: i32) -> (i32, Vec<u8>) {
    let scale = scale.clamp(1, 4);
    let size = ICON_SIZE * scale;
    let mut pixels = vec![0_u8; (size * size * 4) as usize];
    let layers = count.clamp(1, 3) as i32;
    let (card_w, card_h, step) = (26 * scale, 28 * scale, 4 * scale);
    let radius = (4 * scale) as f32;
    for layer in (0..layers).rev() {
        let left = 3 * scale + layer * step;
        let top = 3 * scale + (layers - 1 - layer) * step;
        for y in top..top + card_h {
            for x in left..left + card_w {
                let (dx, dy) = (
                    (x - left).min(left + card_w - 1 - x) as f32,
                    (y - top).min(top + card_h - 1 - y) as f32,
                );
                if dx < radius && dy < radius && (radius - dx).hypot(radius - dy) > radius + 0.5 {
                    continue;
                }
                let edge = dx < scale as f32 || dy < scale as f32;
                let header = y - top < 7 * scale;
                let (r, g, b) = if edge {
                    (0x8a, 0x93, 0xa3)
                } else if header && layer == 0 {
                    (0x2b, 0x6e, 0xf2)
                } else {
                    (0xfb, 0xfc, 0xfe)
                };
                let offset = ((y * size + x) * 4) as usize;
                pixels[offset..offset + 4].copy_from_slice(&[b, g, r, 0xff]);
            }
        }
    }
    (size, pixels)
}

#[derive(Clone)]
struct Press {
    serial: u32,
    surface: WlSurface,
}

struct ActiveDrag {
    source: WlDataSource,
    icon: Option<(WlSurface, WlBuffer)>,
    paths: Vec<PathBuf>,
    tx: Sender<NativeDragOutcome>,
    /// Any compositor feedback proves the drag really started.
    started: bool,
    returned: Option<(f64, f64)>,
}

#[derive(Default)]
struct Shared {
    pointer_surface: Option<WlSurface>,
    press: Option<Press>,
    active: Option<ActiveDrag>,
    offer: Option<WlDataOffer>,
    offer_is_ours: bool,
    offer_pos: (f64, f64),
}

#[derive(Default)]
struct OfferData {
    mimes: Mutex<Vec<String>>,
}

struct State {
    shared: Arc<Mutex<Shared>>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    seat_pointer: Option<WlPointer>,
}

impl State {
    fn finish(&mut self, cancelled: bool) {
        let finished = {
            let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            shared.active.take()
        };
        let Some(drag) = finished else {
            return;
        };
        drag.source.destroy();
        if let Some((surface, buffer)) = drag.icon {
            surface.destroy();
            buffer.destroy();
        }
        let outcome = match (cancelled, drag.started, drag.returned) {
            (true, false, _) => {
                NativeDragOutcome::Unavailable("compositor did not accept the Wayland drag".into())
            }
            (true, true, _) => NativeDragOutcome::Cancelled,
            (false, _, Some((x, y))) => NativeDragOutcome::ReturnedToWindow { x, y },
            (false, _, None) => NativeDragOutcome::Dropped,
        };
        let _ = drag.tx.send(outcome);
        (self.repaint)();
    }

    fn mark_started(&self) {
        let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = shared.active.as_mut() {
            active.started = true;
        }
    }
}

/// Handle to the background queue; dropping it stops and joins the worker.
pub struct WaylandDragSource {
    conn: Connection,
    qh: QueueHandle<State>,
    shared: Arc<Mutex<Shared>>,
    manager: WlDataDeviceManager,
    device: WlDataDevice,
    compositor: WlCompositor,
    shm: WlShm,
    wake: OwnedFd,
    worker: Option<JoinHandle<()>>,
}

impl WaylandDragSource {
    /// Attach to the Wayland display eframe runs on; `None` on X11 or when a
    /// required global is missing.
    pub fn attach(frame: &eframe::Frame, context: &eframe::egui::Context) -> Option<Self> {
        use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
        let handle = frame.display_handle().ok()?;
        let RawDisplayHandle::Wayland(wayland) = handle.as_raw() else {
            return None;
        };
        let context = context.clone();
        // SAFETY: winit owns this wl_display for the whole event loop; the
        // Explorer (and thus this handle, which joins its worker on drop) is
        // dropped before eframe drops the event loop.
        match unsafe {
            Self::from_display(
                wayland.display.as_ptr(),
                Arc::new(move || context.request_repaint()),
            )
        } {
            Ok(source) => Some(source),
            Err(error) => {
                eprintln!("ricefield: Wayland drag source unavailable: {error}");
                None
            }
        }
    }

    /// # Safety
    /// `display` must be a live `wl_display` that outlives the returned value.
    pub unsafe fn from_display(
        display: *mut c_void,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, String> {
        let backend = unsafe { Backend::from_foreign_display(display.cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, mut queue): (_, EventQueue<State>) =
            registry_queue_init(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=5, ()).map_err(|e| e.to_string())?;
        let manager: WlDataDeviceManager =
            globals.bind(&qh, 1..=3, ()).map_err(|e| e.to_string())?;
        let compositor: WlCompositor = globals.bind(&qh, 1..=4, ()).map_err(|e| e.to_string())?;
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut state = State {
            shared: shared.clone(),
            repaint,
            seat_pointer: None,
        };
        let device = manager.get_data_device(&seat, &qh, ());
        // Seat capabilities arrive in this roundtrip (or later, on hotplug)
        // and create the pointer.
        queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
        let mut fds = [0; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let (wake_read, wake) =
            unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        let worker_conn = conn.clone();
        let worker = thread::Builder::new()
            .name("ricefield-wl-drag".into())
            .spawn(move || run_queue(worker_conn, queue, state, wake_read))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            conn,
            qh,
            shared,
            manager,
            device,
            compositor,
            shm,
            wake,
            worker: Some(worker),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Start a compositor drag of `paths` from the held button press.
    pub fn start_drag(
        &self,
        paths: Vec<PathBuf>,
        scale: i32,
    ) -> Result<Receiver<NativeDragOutcome>, String> {
        if paths.is_empty() || paths.iter().any(|path| !path.is_absolute()) {
            return Err("nothing to drag".into());
        }
        let mut shared = self.lock();
        if shared.active.is_some() {
            return Err("a drag is already running".into());
        }
        let press = shared
            .press
            .clone()
            .ok_or_else(|| "the mouse button is no longer held".to_string())?;
        let source = self.manager.create_data_source(&self.qh, ());
        for mime in MIME_TYPES {
            source.offer(mime.into());
        }
        if self.manager.version() >= 3 {
            source.set_actions(DndAction::Copy | DndAction::Move);
        }
        let icon = self.icon(paths.len(), scale);
        self.device.start_drag(
            Some(&source),
            &press.surface,
            icon.as_ref().map(|(surface, _)| surface),
            press.serial,
        );
        if let Some((surface, buffer)) = &icon {
            if surface.version() >= 3 {
                surface.set_buffer_scale(scale.clamp(1, 4));
            }
            surface.attach(Some(buffer), 0, 0);
            surface.damage(0, 0, ICON_SIZE, ICON_SIZE);
            surface.commit();
        }
        let (tx, rx) = mpsc::channel();
        shared.active = Some(ActiveDrag {
            source,
            icon,
            paths,
            tx,
            started: false,
            returned: None,
        });
        drop(shared);
        self.conn.flush().map_err(|e| e.to_string())?;
        Ok(rx)
    }

    fn icon(&self, count: usize, scale: i32) -> Option<(WlSurface, WlBuffer)> {
        let (size, pixels) = drag_icon_pixels(count, scale);
        let fd = unsafe { libc::memfd_create(c"ricefield-drag-icon".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let mut file = unsafe { File::from_raw_fd(fd) };
        file.write_all(&pixels).ok()?;
        let pool = self
            .shm
            .create_pool(file.as_fd(), pixels.len() as i32, &self.qh, ());
        let buffer = pool.create_buffer(
            0,
            size,
            size,
            size * 4,
            wl_shm::Format::Argb8888,
            &self.qh,
            (),
        );
        pool.destroy();
        let surface = self.compositor.create_surface(&self.qh, ());
        Some((surface, buffer))
    }
}

impl Drop for WaylandDragSource {
    fn drop(&mut self) {
        let _ = unsafe { libc::write(self.wake.as_raw_fd(), [1_u8].as_ptr().cast(), 1) };
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run_queue(conn: Connection, mut queue: EventQueue<State>, mut state: State, wake: OwnedFd) {
    loop {
        if queue.dispatch_pending(&mut state).is_err() {
            break;
        }
        let _ = conn.flush();
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut fds = [
            libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if fds[1].revents != 0 {
            break;
        }
        if fds[0].revents & libc::POLLIN != 0 {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(error))
                    if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
        } else if fds[0].revents != 0 {
            break;
        }
    }
    state.finish(true);
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            // The compositor makes existing wl_pointers inert when the pointer
            // capability goes away (last mouse unplugged), so re-create ours
            // whenever it comes back.
            if caps.contains(wl_seat::Capability::Pointer) {
                if state.seat_pointer.is_none() {
                    state.seat_pointer = Some(seat.get_pointer(qh, ()));
                }
            } else if let Some(pointer) = state.seat_pointer.take() {
                if pointer.version() >= 3 {
                    pointer.release();
                }
                let mut shared = state.shared.lock().unwrap_or_else(|e| e.into_inner());
                shared.pointer_surface = None;
                shared.press = None;
            }
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut shared = state.shared.lock().unwrap_or_else(|e| e.into_inner());
        match event {
            wl_pointer::Event::Enter { surface, .. } => shared.pointer_surface = Some(surface),
            wl_pointer::Event::Leave { .. } => shared.pointer_surface = None,
            wl_pointer::Event::Button {
                serial,
                button: BTN_LEFT,
                state: WEnum::Value(button_state),
                ..
            } => {
                shared.press = match (button_state, shared.pointer_surface.clone()) {
                    (wl_pointer::ButtonState::Pressed, Some(surface)) => {
                        Some(Press { serial, surface })
                    }
                    _ => None,
                };
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlDataSource,
        event: wl_data_source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                state.mark_started();
                let payload = {
                    let shared = state.shared.lock().unwrap_or_else(|e| e.into_inner());
                    shared
                        .active
                        .as_ref()
                        .and_then(|drag| payload_for(&mime_type, &drag.paths))
                };
                if let Some(bytes) = payload {
                    // A large selection can exceed the pipe buffer; never block the queue.
                    thread::spawn(move || {
                        let _ = File::from(fd).write_all(&bytes);
                    });
                }
            }
            wl_data_source::Event::Target { .. }
            | wl_data_source::Event::Action { .. }
            | wl_data_source::Event::DndDropPerformed => state.mark_started(),
            wl_data_source::Event::DndFinished => state.finish(false),
            wl_data_source::Event::Cancelled => state.finish(true),
            _ => {}
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut shared = state.shared.lock().unwrap_or_else(|e| e.into_inner());
        match event {
            // Enter only arrives for RiceField's own surfaces; the marker type
            // tells our own drag apart from a drag started by another app.
            wl_data_device::Event::Enter {
                serial, x, y, id, ..
            } => {
                if let Some(old) = shared.offer.take() {
                    old.destroy();
                }
                if let Some(active) = shared.active.as_mut() {
                    active.started = true;
                }
                let Some(offer) = id else {
                    return;
                };
                let ours = shared.active.is_some()
                    && offer.data::<OfferData>().is_some_and(|data| {
                        data.mimes
                            .lock()
                            .map(|m| m.iter().any(|t| t == MARKER_MIME))
                            .unwrap_or(false)
                    });
                if ours {
                    offer.accept(serial, Some(URI_LIST.into()));
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Copy);
                    }
                }
                shared.offer_is_ours = ours;
                shared.offer_pos = (x, y);
                shared.offer = Some(offer);
            }
            wl_data_device::Event::Motion { x, y, .. } => shared.offer_pos = (x, y),
            wl_data_device::Event::Leave => {
                if let Some(offer) = shared.offer.take() {
                    offer.destroy();
                }
                shared.offer_is_ours = false;
            }
            wl_data_device::Event::Drop => {
                let pos = shared.offer_pos;
                if let Some(offer) = shared.offer.take() {
                    if shared.offer_is_ours {
                        if let Some(active) = shared.active.as_mut() {
                            active.returned = Some(pos);
                        }
                        if offer.version() >= 3 {
                            offer.finish();
                        }
                    }
                    offer.destroy();
                }
                shared.offer_is_ours = false;
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, OfferData::default())
    ]);
}

impl Dispatch<WlDataOffer, OfferData> for State {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        data: &OfferData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event
            && let Ok(mut mimes) = data.mimes.lock()
        {
            mimes.push(mime_type);
        }
    }
}

macro_rules! ignore_events {
    ($($iface:ty),*) => {$(
        impl Dispatch<$iface, ()> for State {
            fn event(_: &mut Self, _: &$iface, _: <$iface as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(
    WlDataDeviceManager,
    WlCompositor,
    WlShm,
    WlShmPool,
    WlBuffer,
    WlSurface
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_list_percent_encodes_spaces_and_umlauts() {
        let paths = vec![
            PathBuf::from("/tmp/Ordner mit Leerzeichen/Müller Ä.txt"),
            PathBuf::from("/tmp/plain.txt"),
        ];
        let text = String::from_utf8(payload_for(URI_LIST, &paths).unwrap()).unwrap();
        assert_eq!(
            text,
            "file:///tmp/Ordner%20mit%20Leerzeichen/M%C3%BCller%20%C3%84.txt\r\nfile:///tmp/plain.txt\r\n"
        );
    }

    #[test]
    fn plain_text_lists_paths_and_unknown_types_are_refused() {
        let paths = vec![PathBuf::from("/a b/ä"), PathBuf::from("/c")];
        assert_eq!(
            payload_for("text/plain;charset=utf-8", &paths).unwrap(),
            "/a b/ä\n/c".as_bytes()
        );
        assert_eq!(
            payload_for("text/plain", &paths),
            payload_for("UTF8_STRING", &paths)
        );
        assert!(
            String::from_utf8(payload_for("x-special/gnome-copied-files", &paths).unwrap())
                .unwrap()
                .starts_with("copy\nfile:///a%20b/%C3%A4\n")
        );
        assert_eq!(payload_for("image/png", &paths), None);
        for mime in MIME_TYPES {
            assert!(
                payload_for(mime, &paths).is_some(),
                "{mime} offered but not served"
            );
        }
    }

    #[test]
    fn drag_icon_is_scaled_premultiplied_and_has_transparent_corners() {
        for (count, scale) in [(1, 1), (3, 2), (12, 1)] {
            let (size, pixels) = drag_icon_pixels(count, scale);
            assert_eq!(size, ICON_SIZE * scale);
            assert_eq!(pixels.len(), (size * size * 4) as usize);
            assert_eq!(pixels[3], 0, "top-left corner must be transparent");
            for pixel in pixels.as_chunks::<4>().0 {
                assert!(pixel[3] == 0 || pixel[3] == 0xff);
                if pixel[3] == 0 {
                    assert_eq!(&pixel[..3], &[0, 0, 0], "premultiplied transparent pixel");
                }
            }
        }
        let opaque = |count| {
            drag_icon_pixels(count, 1)
                .1
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] != 0)
                .count()
        };
        assert!(
            opaque(3) > opaque(1),
            "a multi-file drag shows stacked cards"
        );
    }
}
