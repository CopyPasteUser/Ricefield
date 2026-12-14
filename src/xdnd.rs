//! Native X11 XDND v5 outbound drag-and-drop implementation.
//!
//! Loads `libX11.so.6` dynamically via `libloading` (already a dependency) so
//! dragging files out of RiceField onto browsers, editors, terminals, or the
//! desktop works directly in one continuous mouse gesture — just like Thunar —
//! with no intermediate popup window on X11 desktops.

use libc::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void};
use libloading::{Library, Symbol};
use std::{
    ffi::CString,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

type Display = c_void;
type Window = c_ulong;
type Atom = c_ulong;
type Time = c_ulong;
type Cursor = c_ulong;
type Bool = c_int;

const NONE: c_ulong = 0;
const CURRENT_TIME: Time = 0;
const FALSE: Bool = 0;
const TRUE: Bool = 1;

const GRAB_MODE_ASYNC: c_int = 1;
const GRAB_SUCCESS: c_int = 0;

const BUTTON_RELEASE_MASK: c_long = 1 << 3;
const POINTER_MOTION_MASK: c_long = 1 << 6;

const SHIFT_MASK: c_uint = 1 << 0;
const BUTTON1_MASK: c_uint = 1 << 8;

const KEY_PRESS: c_int = 2;
const BUTTON_RELEASE: c_int = 5;
const MOTION_NOTIFY: c_int = 6;
const SELECTION_REQUEST: c_int = 30;
const SELECTION_NOTIFY: c_int = 31;
const CLIENT_MESSAGE: c_int = 33;

const PROP_MODE_REPLACE: c_int = 0;
const XA_ATOM: Atom = 4;
const XA_WINDOW: Atom = 33;

const XC_HAND2: c_uint = 60;
const ESCAPE_KEYSYM: c_ulong = 0xff1b;

#[repr(C)]
#[derive(Copy, Clone)]
struct XAnyEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: Bool,
    display: *mut Display,
    window: Window,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct XKeyEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: Bool,
    display: *mut Display,
    window: Window,
    root: Window,
    subwindow: Window,
    time: Time,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    keycode: c_uint,
    same_screen: Bool,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct XButtonEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: Bool,
    display: *mut Display,
    window: Window,
    root: Window,
    subwindow: Window,
    time: Time,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    button: c_uint,
    same_screen: Bool,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct XMotionEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: Bool,
    display: *mut Display,
    window: Window,
    root: Window,
    subwindow: Window,
    time: Time,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    is_hint: c_char,
    same_screen: Bool,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct XSelectionRequestEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: Bool,
    display: *mut Display,
    owner: Window,
    requestor: Window,
    selection: Atom,
    target: Atom,
    property: Atom,
    time: Time,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct XSelectionEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: Bool,
    display: *mut Display,
    requestor: Window,
    selection: Atom,
    target: Atom,
    property: Atom,
    time: Time,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct XClientMessageEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: Bool,
    display: *mut Display,
    window: Window,
    message_type: Atom,
    format: c_int,
    data: [c_long; 5],
}

#[repr(C)]
#[derive(Copy, Clone)]
union XEvent {
    type_: c_int,
    xany: XAnyEvent,
    xkey: XKeyEvent,
    xbutton: XButtonEvent,
    xmotion: XMotionEvent,
    xselectionrequest: XSelectionRequestEvent,
    xselection: XSelectionEvent,
    xclient: XClientMessageEvent,
    pad: [c_long; 24],
}

struct X11Api {
    _lib: Library,
    open_display: unsafe extern "C" fn(*const c_char) -> *mut Display,
    close_display: unsafe extern "C" fn(*mut Display) -> c_int,
    default_root_window: unsafe extern "C" fn(*mut Display) -> Window,
    create_simple_window: unsafe extern "C" fn(
        *mut Display,
        Window,
        c_int,
        c_int,
        c_uint,
        c_uint,
        c_uint,
        c_ulong,
        c_ulong,
    ) -> Window,
    destroy_window: unsafe extern "C" fn(*mut Display, Window) -> c_int,
    intern_atom: unsafe extern "C" fn(*mut Display, *const c_char, Bool) -> Atom,
    set_selection_owner: unsafe extern "C" fn(*mut Display, Atom, Window, Time) -> c_int,
    grab_pointer: unsafe extern "C" fn(
        *mut Display,
        Window,
        Bool,
        c_uint,
        c_int,
        c_int,
        Window,
        Cursor,
        Time,
    ) -> c_int,
    ungrab_pointer: unsafe extern "C" fn(*mut Display, Time) -> c_int,
    grab_keyboard: unsafe extern "C" fn(*mut Display, Window, Bool, c_int, c_int, Time) -> c_int,
    ungrab_keyboard: unsafe extern "C" fn(*mut Display, Time) -> c_int,
    create_font_cursor: unsafe extern "C" fn(*mut Display, c_uint) -> Cursor,
    free_cursor: unsafe extern "C" fn(*mut Display, Cursor) -> c_int,
    query_pointer: unsafe extern "C" fn(
        *mut Display,
        Window,
        *mut Window,
        *mut Window,
        *mut c_int,
        *mut c_int,
        *mut c_int,
        *mut c_int,
        *mut c_uint,
    ) -> Bool,
    get_window_property: unsafe extern "C" fn(
        *mut Display,
        Window,
        Atom,
        c_long,
        c_long,
        Bool,
        Atom,
        *mut Atom,
        *mut c_int,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut c_uchar,
    ) -> c_int,
    change_property: unsafe extern "C" fn(
        *mut Display,
        Window,
        Atom,
        Atom,
        c_int,
        c_int,
        *const c_uchar,
        c_int,
    ) -> c_int,
    send_event: unsafe extern "C" fn(*mut Display, Window, Bool, c_long, *mut XEvent) -> c_int,
    pending: unsafe extern "C" fn(*mut Display) -> c_int,
    next_event: unsafe extern "C" fn(*mut Display, *mut XEvent) -> c_int,
    flush: unsafe extern "C" fn(*mut Display) -> c_int,
    free: unsafe extern "C" fn(*mut c_void) -> c_int,
    keysym_to_keycode: unsafe extern "C" fn(*mut Display, c_ulong) -> c_uchar,
}

impl X11Api {
    unsafe fn load() -> Result<Self, String> {
        let lib = unsafe { Library::new("libX11.so.6") }
            .or_else(|_| unsafe { Library::new("libX11.so") })
            .map_err(|e| format!("libX11 unavailable: {e}"))?;
        macro_rules! sym {
            ($name:literal) => {{
                let s: Symbol<'_, _> =
                    unsafe { lib.get($name) }.map_err(|e| format!("missing X11 symbol: {e}"))?;
                *s
            }};
        }
        let open_display = sym!(b"XOpenDisplay\0");
        let close_display = sym!(b"XCloseDisplay\0");
        let default_root_window = sym!(b"XDefaultRootWindow\0");
        let create_simple_window = sym!(b"XCreateSimpleWindow\0");
        let destroy_window = sym!(b"XDestroyWindow\0");
        let intern_atom = sym!(b"XInternAtom\0");
        let set_selection_owner = sym!(b"XSetSelectionOwner\0");
        let grab_pointer = sym!(b"XGrabPointer\0");
        let ungrab_pointer = sym!(b"XUngrabPointer\0");
        let grab_keyboard = sym!(b"XGrabKeyboard\0");
        let ungrab_keyboard = sym!(b"XUngrabKeyboard\0");
        let create_font_cursor = sym!(b"XCreateFontCursor\0");
        let free_cursor = sym!(b"XFreeCursor\0");
        let query_pointer = sym!(b"XQueryPointer\0");
        let get_window_property = sym!(b"XGetWindowProperty\0");
        let change_property = sym!(b"XChangeProperty\0");
        let send_event = sym!(b"XSendEvent\0");
        let pending = sym!(b"XPending\0");
        let next_event = sym!(b"XNextEvent\0");
        let flush = sym!(b"XFlush\0");
        let free = sym!(b"XFree\0");
        let keysym_to_keycode = sym!(b"XKeysymToKeycode\0");
        Ok(Self {
            _lib: lib,
            open_display,
            close_display,
            default_root_window,
            create_simple_window,
            destroy_window,
            intern_atom,
            set_selection_owner,
            grab_pointer,
            ungrab_pointer,
            grab_keyboard,
            ungrab_keyboard,
            create_font_cursor,
            free_cursor,
            query_pointer,
            get_window_property,
            change_property,
            send_event,
            pending,
            next_event,
            flush,
            free,
            keysym_to_keycode,
        })
    }

    unsafe fn atom(&self, dpy: *mut Display, name: &str) -> Atom {
        let c = CString::new(name).expect("valid atom name");
        unsafe { (self.intern_atom)(dpy, c.as_ptr(), FALSE) }
    }

    unsafe fn window_xdnd_aware(
        &self,
        dpy: *mut Display,
        win: Window,
        aware_atom: Atom,
    ) -> Option<u32> {
        let mut actual_type: Atom = 0;
        let mut actual_format: c_int = 0;
        let mut nitems: c_ulong = 0;
        let mut bytes_after: c_ulong = 0;
        let mut prop: *mut c_uchar = ptr::null_mut();
        let status = unsafe {
            (self.get_window_property)(
                dpy,
                win,
                aware_atom,
                0,
                1,
                FALSE,
                0, // AnyPropertyType
                &mut actual_type,
                &mut actual_format,
                &mut nitems,
                &mut bytes_after,
                &mut prop,
            )
        };
        if status == 0 && !prop.is_null() && nitems >= 1 && actual_format == 32 {
            let version = unsafe { *(prop as *const c_ulong) } as u32;
            unsafe { (self.free)(prop.cast()) };
            if version >= 3 {
                return Some(version.min(5));
            }
        } else if !prop.is_null() {
            unsafe { (self.free)(prop.cast()) };
        }
        None
    }

    unsafe fn window_xdnd_proxy(
        &self,
        dpy: *mut Display,
        win: Window,
        proxy_atom: Atom,
    ) -> Option<Window> {
        let mut actual_type: Atom = 0;
        let mut actual_format: c_int = 0;
        let mut nitems: c_ulong = 0;
        let mut bytes_after: c_ulong = 0;
        let mut prop: *mut c_uchar = ptr::null_mut();
        let status = unsafe {
            (self.get_window_property)(
                dpy,
                win,
                proxy_atom,
                0,
                1,
                FALSE,
                XA_WINDOW,
                &mut actual_type,
                &mut actual_format,
                &mut nitems,
                &mut bytes_after,
                &mut prop,
            )
        };
        if status == 0 && !prop.is_null() && nitems >= 1 && actual_format == 32 {
            let proxy = unsafe { *(prop as *const Window) };
            unsafe { (self.free)(prop.cast()) };
            if proxy != NONE {
                return Some(proxy);
            }
        } else if !prop.is_null() {
            unsafe { (self.free)(prop.cast()) };
        }
        None
    }

    /// Walk the X11 window hierarchy under the pointer to find the deepest XdndAware window.
    unsafe fn find_target(
        &self,
        dpy: *mut Display,
        root: Window,
        source_win: Window,
        aware_atom: Atom,
        proxy_atom: Atom,
    ) -> Option<(Window, Window, u32)> {
        let mut current = root;
        let mut found: Option<(Window, u32)> = None;
        for _ in 0..32 {
            let mut root_ret: Window = 0;
            let mut child: Window = 0;
            let mut rx: c_int = 0;
            let mut ry: c_int = 0;
            let mut wx: c_int = 0;
            let mut wy: c_int = 0;
            let mut mask: c_uint = 0;
            let ok = unsafe {
                (self.query_pointer)(
                    dpy,
                    current,
                    &mut root_ret,
                    &mut child,
                    &mut rx,
                    &mut ry,
                    &mut wx,
                    &mut wy,
                    &mut mask,
                )
            };
            if ok == FALSE || child == NONE || child == source_win {
                break;
            }
            if let Some(version) = unsafe { self.window_xdnd_aware(dpy, child, aware_atom) } {
                found = Some((child, version));
            }
            current = child;
        }
        let (target_win, version) = found?;
        let receiver = unsafe { self.window_xdnd_proxy(dpy, target_win, proxy_atom) }
            .filter(|&proxy| unsafe { self.window_xdnd_aware(dpy, proxy, aware_atom) }.is_some())
            .unwrap_or(target_win);
        Some((target_win, receiver, version))
    }

    unsafe fn send_client_message(
        &self,
        dpy: *mut Display,
        dest: Window,
        message_type: Atom,
        data: [c_long; 5],
    ) {
        let mut ev = XEvent {
            xclient: XClientMessageEvent {
                type_: CLIENT_MESSAGE,
                serial: 0,
                send_event: TRUE,
                display: dpy,
                window: dest,
                message_type,
                format: 32,
                data,
            },
        };
        unsafe {
            (self.send_event)(dpy, dest, FALSE, 0, &mut ev);
            (self.flush)(dpy);
        }
    }
}

pub fn encode_uri_list(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = String::new();
    for path in paths {
        out.push_str(&path_to_file_uri(path));
        out.push_str("\r\n");
    }
    out.into_bytes()
}

pub fn encode_gnome_copied_files(paths: &[PathBuf], cut: bool) -> Vec<u8> {
    let mut out = String::from(if cut { "cut" } else { "copy" });
    for path in paths {
        out.push('\n');
        out.push_str(&path_to_file_uri(path));
    }
    out.into_bytes()
}

fn path_to_file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~') {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

#[derive(Debug, Clone, PartialEq)]
pub enum NativeDragOutcome {
    Dropped,
    Cancelled,
    Unavailable(String),
    /// A Wayland drag came back and was dropped on RiceField's own window at
    /// this surface-local logical position.
    ReturnedToWindow {
        x: f64,
        y: f64,
    },
}

/// Returns true when an X11 display is configured and we are not on pure Wayland.
pub fn is_x11_session_available() -> bool {
    let has_display = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    if !has_display {
        return false;
    }
    // On pure Wayland sessions without explicit X11 backend, XGrabPointer cannot
    // observe native Wayland windows.
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let forced_x11 = std::env::var("WINIT_UNIX_BACKEND")
        .map(|v| v.eq_ignore_ascii_case("x11"))
        .unwrap_or(false);
    !wayland || forced_x11
}

/// Release winit's implicit passive pointer grab on its own X11 connection so
/// our isolated XDND v5 thread can acquire `XGrabPointer` cleanly while button
/// 1 is still held down.
pub fn release_winit_pointer_grab(frame: &eframe::Frame) {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    let Ok(handle) = frame.display_handle() else {
        return;
    };
    match handle.as_raw() {
        RawDisplayHandle::Xlib(xlib) => {
            if let Some(dpy) = xlib.display
                && let Ok(api) = unsafe { X11Api::load() }
            {
                unsafe {
                    (api.ungrab_pointer)(dpy.as_ptr(), CURRENT_TIME);
                    (api.flush)(dpy.as_ptr());
                }
            }
        }
        RawDisplayHandle::Xcb(xcb) => {
            if let Some(conn) = xcb.connection
                && let Ok(lib) = unsafe { Library::new("libxcb.so.1") }
                    .or_else(|_| unsafe { Library::new("libxcb.so") })
            {
                type UngrabFn = unsafe extern "C" fn(*mut c_void, u32) -> u32;
                type FlushFn = unsafe extern "C" fn(*mut c_void) -> c_int;
                if let (Ok(ungrab), Ok(flush)) = unsafe {
                    (
                        lib.get::<UngrabFn>(b"xcb_ungrab_pointer\0"),
                        lib.get::<FlushFn>(b"xcb_flush\0"),
                    )
                } {
                    unsafe {
                        ungrab(conn.as_ptr(), 0);
                        flush(conn.as_ptr());
                    }
                }
            }
        }
        _ => {}
    }
}

/// Start a native, windowless X11 XDND v5 drag session on a background thread.
/// Returns a receiver that reports `Dropped`, `Cancelled`, or `Unavailable`.
pub fn start_native_drag(paths: Vec<PathBuf>) -> Receiver<NativeDragOutcome> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let outcome = run_xdnd_session(&paths);
        let _ = tx.send(outcome);
    });
    rx
}

fn run_xdnd_session(paths: &[PathBuf]) -> NativeDragOutcome {
    if paths.is_empty() || paths.iter().any(|p| !p.is_absolute()) {
        return NativeDragOutcome::Cancelled;
    }
    let api = match unsafe { X11Api::load() } {
        Ok(api) => api,
        Err(err) => return NativeDragOutcome::Unavailable(err),
    };
    let dpy = unsafe { (api.open_display)(ptr::null()) };
    if dpy.is_null() {
        return NativeDragOutcome::Unavailable("Cannot open X11 display".into());
    }

    let root = unsafe { (api.default_root_window)(dpy) };
    let source_win = unsafe { (api.create_simple_window)(dpy, root, -100, -100, 1, 1, 0, 0, 0) };

    let xdnd_aware = unsafe { api.atom(dpy, "XdndAware") };
    let xdnd_proxy = unsafe { api.atom(dpy, "XdndProxy") };
    let xdnd_selection = unsafe { api.atom(dpy, "XdndSelection") };
    let xdnd_enter = unsafe { api.atom(dpy, "XdndEnter") };
    let xdnd_position = unsafe { api.atom(dpy, "XdndPosition") };
    let xdnd_status = unsafe { api.atom(dpy, "XdndStatus") };
    let xdnd_leave = unsafe { api.atom(dpy, "XdndLeave") };
    let xdnd_drop = unsafe { api.atom(dpy, "XdndDrop") };
    let xdnd_finished = unsafe { api.atom(dpy, "XdndFinished") };
    let xdnd_action_copy = unsafe { api.atom(dpy, "XdndActionCopy") };
    let xdnd_action_move = unsafe { api.atom(dpy, "XdndActionMove") };
    let targets_atom = unsafe { api.atom(dpy, "TARGETS") };
    let uri_list_atom = unsafe { api.atom(dpy, "text/uri-list") };
    let gnome_copied_atom = unsafe { api.atom(dpy, "x-special/gnome-copied-files") };
    let utf8_atom = unsafe { api.atom(dpy, "UTF8_STRING") };
    let plain_atom = unsafe { api.atom(dpy, "text/plain") };

    let cursor = unsafe { (api.create_font_cursor)(dpy, XC_HAND2) };
    let esc_keycode = unsafe { (api.keysym_to_keycode)(dpy, ESCAPE_KEYSYM) };

    unsafe {
        (api.set_selection_owner)(dpy, xdnd_selection, source_win, CURRENT_TIME);
    }

    let mut grab = -1;
    for _ in 0..16 {
        grab = unsafe {
            (api.grab_pointer)(
                dpy,
                root,
                FALSE,
                (BUTTON_RELEASE_MASK | POINTER_MOTION_MASK) as c_uint,
                GRAB_MODE_ASYNC,
                GRAB_MODE_ASYNC,
                NONE,
                cursor,
                CURRENT_TIME,
            )
        };
        if grab == GRAB_SUCCESS {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    if grab != GRAB_SUCCESS {
        unsafe {
            (api.free_cursor)(dpy, cursor);
            (api.destroy_window)(dpy, source_win);
            (api.close_display)(dpy);
        }
        return NativeDragOutcome::Unavailable("X11 pointer grab busy".into());
    }
    let _ = unsafe {
        (api.grab_keyboard)(
            dpy,
            root,
            FALSE,
            GRAB_MODE_ASYNC,
            GRAB_MODE_ASYNC,
            CURRENT_TIME,
        )
    };

    // Verify primary mouse button is still held; if already released, exit cleanly.
    let mut root_ret: Window = 0;
    let mut child_ret: Window = 0;
    let mut rx: c_int = 0;
    let mut ry: c_int = 0;
    let mut wx: c_int = 0;
    let mut wy: c_int = 0;
    let mut mask: c_uint = 0;
    unsafe {
        (api.query_pointer)(
            dpy,
            root,
            &mut root_ret,
            &mut child_ret,
            &mut rx,
            &mut ry,
            &mut wx,
            &mut wy,
            &mut mask,
        );
    }
    if (mask & BUTTON1_MASK) == 0 {
        unsafe {
            (api.ungrab_keyboard)(dpy, CURRENT_TIME);
            (api.ungrab_pointer)(dpy, CURRENT_TIME);
            (api.free_cursor)(dpy, cursor);
            (api.destroy_window)(dpy, source_win);
            (api.close_display)(dpy);
        }
        return NativeDragOutcome::Cancelled;
    }

    let uri_bytes = encode_uri_list(paths);
    let plain_bytes: Vec<u8> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes();

    let answer_selection = |req: XSelectionRequestEvent, moving: bool| {
        let prop = if req.property == NONE {
            req.target
        } else {
            req.property
        };
        let mut replied_prop = NONE;
        if req.target == targets_atom {
            let supported: [Atom; 5] = [
                targets_atom,
                uri_list_atom,
                gnome_copied_atom,
                utf8_atom,
                plain_atom,
            ];
            unsafe {
                (api.change_property)(
                    dpy,
                    req.requestor,
                    prop,
                    XA_ATOM,
                    32,
                    PROP_MODE_REPLACE,
                    supported.as_ptr().cast(),
                    supported.len() as c_int,
                );
            }
            replied_prop = prop;
        } else if req.target == uri_list_atom {
            unsafe {
                (api.change_property)(
                    dpy,
                    req.requestor,
                    prop,
                    uri_list_atom,
                    8,
                    PROP_MODE_REPLACE,
                    uri_bytes.as_ptr(),
                    uri_bytes.len() as c_int,
                );
            }
            replied_prop = prop;
        } else if req.target == gnome_copied_atom {
            let gnome_bytes = encode_gnome_copied_files(paths, moving);
            unsafe {
                (api.change_property)(
                    dpy,
                    req.requestor,
                    prop,
                    gnome_copied_atom,
                    8,
                    PROP_MODE_REPLACE,
                    gnome_bytes.as_ptr(),
                    gnome_bytes.len() as c_int,
                );
            }
            replied_prop = prop;
        } else if req.target == utf8_atom || req.target == plain_atom {
            unsafe {
                (api.change_property)(
                    dpy,
                    req.requestor,
                    prop,
                    req.target,
                    8,
                    PROP_MODE_REPLACE,
                    plain_bytes.as_ptr(),
                    plain_bytes.len() as c_int,
                );
            }
            replied_prop = prop;
        }
        let mut notify = XEvent {
            xselection: XSelectionEvent {
                type_: SELECTION_NOTIFY,
                serial: 0,
                send_event: TRUE,
                display: dpy,
                requestor: req.requestor,
                selection: req.selection,
                target: req.target,
                property: replied_prop,
                time: req.time,
            },
        };
        unsafe {
            (api.send_event)(dpy, req.requestor, FALSE, 0, &mut notify);
            (api.flush)(dpy);
        }
    };

    let mut current_target: Option<(Window, Window, u32)> = None;
    let mut target_accepted = false;
    let mut moving = (mask & SHIFT_MASK) != 0;
    let mut drop_sent_at: Option<Instant> = None;
    let mut outcome = NativeDragOutcome::Cancelled;
    let started = Instant::now();

    loop {
        if started.elapsed() > Duration::from_secs(120) {
            break;
        }
        if let Some(dropped_at) = drop_sent_at
            && dropped_at.elapsed() > Duration::from_millis(1800)
        {
            break;
        }

        if unsafe { (api.pending)(dpy) } == 0 {
            thread::sleep(Duration::from_millis(4));
            continue;
        }
        let mut ev = XEvent { pad: [0; 24] };
        unsafe { (api.next_event)(dpy, &mut ev) };
        let ev_type = unsafe { ev.type_ };

        match ev_type {
            KEY_PRESS if drop_sent_at.is_none() => {
                let key = unsafe { ev.xkey };
                if key.keycode as c_uchar == esc_keycode {
                    if let Some((_, receiver, _)) = current_target {
                        unsafe {
                            api.send_client_message(
                                dpy,
                                receiver,
                                xdnd_leave,
                                [source_win as c_long, 0, 0, 0, 0],
                            );
                        }
                    }
                    break;
                }
            }
            MOTION_NOTIFY if drop_sent_at.is_none() => {
                let mot = unsafe { ev.xmotion };
                moving = (mot.state & SHIFT_MASK) != 0;
                let found =
                    unsafe { api.find_target(dpy, root, source_win, xdnd_aware, xdnd_proxy) };
                if found.map(|t| t.0) != current_target.map(|t| t.0) {
                    if let Some((_, old_recv, _)) = current_target {
                        unsafe {
                            api.send_client_message(
                                dpy,
                                old_recv,
                                xdnd_leave,
                                [source_win as c_long, 0, 0, 0, 0],
                            );
                        }
                    }
                    target_accepted = false;
                    current_target = found;
                    if let Some((_, new_recv, version)) = current_target {
                        let flags = ((version as c_long) << 24) & 0xff00_0000;
                        unsafe {
                            api.send_client_message(
                                dpy,
                                new_recv,
                                xdnd_enter,
                                [
                                    source_win as c_long,
                                    flags,
                                    uri_list_atom as c_long,
                                    gnome_copied_atom as c_long,
                                    utf8_atom as c_long,
                                ],
                            );
                        }
                    }
                }
                if let Some((_, recv, _)) = current_target {
                    let coords = (((mot.x_root as c_long) & 0xffff) << 16)
                        | ((mot.y_root as c_long) & 0xffff);
                    let action = if moving {
                        xdnd_action_move
                    } else {
                        xdnd_action_copy
                    };
                    unsafe {
                        api.send_client_message(
                            dpy,
                            recv,
                            xdnd_position,
                            [
                                source_win as c_long,
                                0,
                                coords,
                                mot.time as c_long,
                                action as c_long,
                            ],
                        );
                    }
                }
            }
            CLIENT_MESSAGE => {
                let cm = unsafe { ev.xclient };
                if cm.message_type == xdnd_status {
                    target_accepted = (cm.data[1] & 1) != 0;
                } else if cm.message_type == xdnd_finished && drop_sent_at.is_some() {
                    outcome = NativeDragOutcome::Dropped;
                    break;
                }
            }
            SELECTION_REQUEST => {
                let req = unsafe { ev.xselectionrequest };
                answer_selection(req, moving);
                if drop_sent_at.is_some() {
                    outcome = NativeDragOutcome::Dropped;
                }
            }
            BUTTON_RELEASE if drop_sent_at.is_none() => {
                let btn = unsafe { ev.xbutton };
                unsafe {
                    (api.ungrab_keyboard)(dpy, CURRENT_TIME);
                    (api.ungrab_pointer)(dpy, CURRENT_TIME);
                }
                if let Some((_, recv, _)) = current_target {
                    if target_accepted {
                        unsafe {
                            api.send_client_message(
                                dpy,
                                recv,
                                xdnd_drop,
                                [source_win as c_long, 0, btn.time as c_long, 0, 0],
                            );
                        }
                        drop_sent_at = Some(Instant::now());
                    } else {
                        unsafe {
                            api.send_client_message(
                                dpy,
                                recv,
                                xdnd_leave,
                                [source_win as c_long, 0, 0, 0, 0],
                            );
                        }
                        break;
                    }
                } else {
                    break;
                }
            }
            _ => {}
        }
    }

    unsafe {
        (api.ungrab_keyboard)(dpy, CURRENT_TIME);
        (api.ungrab_pointer)(dpy, CURRENT_TIME);
        (api.free_cursor)(dpy, cursor);
        (api.destroy_window)(dpy, source_win);
        (api.close_display)(dpy);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_rfc2483_uri_list_and_gnome_copied_files() {
        let paths = vec![
            PathBuf::from("/tmp/hello world.txt"),
            PathBuf::from("/tmp/a#b%20.png"),
        ];
        assert_eq!(
            String::from_utf8(encode_uri_list(&paths)).unwrap(),
            "file:///tmp/hello%20world.txt\r\nfile:///tmp/a%23b%2520.png\r\n"
        );
        assert_eq!(
            String::from_utf8(encode_gnome_copied_files(&paths, false)).unwrap(),
            "copy\nfile:///tmp/hello%20world.txt\nfile:///tmp/a%23b%2520.png"
        );
        assert_eq!(
            String::from_utf8(encode_gnome_copied_files(&paths, true)).unwrap(),
            "cut\nfile:///tmp/hello%20world.txt\nfile:///tmp/a%23b%2520.png"
        );
    }
}
