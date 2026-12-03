//! On-demand bridge to a native Linux drag source.
//!
//! eframe 0.37 uses winit 0.30, which cannot initiate an outbound desktop
//! data transfer. A separately installed ripdrag/dragon helper owns that
//! native interaction on X11/Wayland without altering our event loop. This
//! is explicitly invoked from the file context menu, never during an internal
//! drag, so the built-in safe copy-by-drag behavior remains unchanged.

use std::{
    io,
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
};

const EMBEDDED_GTK3_DRAG_BRIDGE: &str = r#"
import os, sys, urllib.parse
try:
    import gi
    gi.require_version("Gtk", "3.0")
    from gi.repository import Gtk, Gdk, GLib
except Exception as err:
    sys.stderr.write(f"GTK3 drag bridge unavailable: {err}\n")
    sys.exit(2)

paths = [os.path.abspath(p) for p in sys.argv[1:] if p]
if not paths:
    sys.exit(1)

uris = ["file://" + urllib.parse.quote(p, safe="/") for p in paths]
uri_list = ("\r\n".join(uris) + "\r\n").encode("utf-8")
gnome_copied = ("copy\n" + "\n".join(uris)).encode("utf-8")
plain_text = "\n".join(paths).encode("utf-8")

win = Gtk.Window(title="Drag to target app")
win.set_position(Gtk.WindowPosition.MOUSE)
win.set_keep_above(True)
win.set_skip_taskbar_hint(True)
win.set_resizable(False)
win.set_border_width(10)

box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
ev = Gtk.EventBox()
card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)
card.set_margin_top(6)
card.set_margin_bottom(6)
card.set_margin_start(10)
card.set_margin_end(10)

first = os.path.basename(paths[0]) or paths[0]
title = first if len(paths) == 1 else f"{first}  (+{len(paths) - 1} more)"
lbl_title = Gtk.Label()
lbl_title.set_markup(f"<b>{GLib.markup_escape_text(title)}</b>")
lbl_sub = Gtk.Label(label="Drag this card into the target app  (Esc to close)")
lbl_sub.set_opacity(0.75)
card.pack_start(lbl_title, False, False, 0)
card.pack_start(lbl_sub, False, False, 0)
ev.add(card)
box.pack_start(ev, True, True, 0)
win.add(box)

targets = [
    Gtk.TargetEntry.new("text/uri-list", 0, 1),
    Gtk.TargetEntry.new("x-special/gnome-copied-files", 0, 2),
    Gtk.TargetEntry.new("UTF8_STRING", 0, 3),
]
ev.drag_source_set(
    Gdk.ModifierType.BUTTON1_MASK,
    targets,
    Gdk.DragAction.COPY | Gdk.DragAction.MOVE,
)

def on_drag_data_get(_widget, _ctx, data, info, _time):
    if info == 1:
        data.set_uris(uris)
    elif info == 2:
        data.set(Gdk.Atom.intern("x-special/gnome-copied-files", False), 8, gnome_copied)
    else:
        data.set_text(plain_text.decode("utf-8"), -1)

def on_drag_end(_widget, _ctx):
    GLib.idle_add(Gtk.main_quit)

def on_key(_widget, event):
    if event.keyval == Gdk.KEY_Escape:
        Gtk.main_quit()
        return True
    return False

ev.connect("drag-data-get", on_drag_data_get)
ev.connect("drag-end", on_drag_end)
win.connect("key-press-event", on_key)
win.connect("destroy", Gtk.main_quit)
win.show_all()
Gtk.main()
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Helper {
    Ripdrag,
    Dragon,
    DragonDrop,
    GtkBridge,
}

impl Helper {
    fn candidates() -> [Self; 4] {
        [
            Self::Ripdrag,
            Self::Dragon,
            Self::DragonDrop,
            Self::GtkBridge,
        ]
    }

    fn executable(self) -> &'static str {
        match self {
            Self::Ripdrag => "ripdrag",
            Self::Dragon => "dragon",
            Self::DragonDrop => "dragon-drop",
            Self::GtkBridge => "python3",
        }
    }

    fn display_name(self) -> &'static str {
        match self {
            Self::Ripdrag => "ripdrag",
            Self::Dragon => "dragon",
            Self::DragonDrop => "dragon-drop",
            Self::GtkBridge => "GTK drag bridge",
        }
    }

    fn configure(self, paths: &[PathBuf]) -> Command {
        let mut command = Command::new(self.executable());
        match self {
            Self::Ripdrag => {
                command.arg("--and-exit");
            }
            Self::Dragon | Self::DragonDrop => {
                command.arg("-x");
            }
            Self::GtkBridge => {
                command.arg("-c").arg(EMBEDDED_GTK3_DRAG_BRIDGE);
            }
        }
        // Absolute paths cannot be interpreted as option flags. Passing them
        // as individual OsStr arguments also avoids all shell expansion.
        command
            .args(paths)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }
}

fn validate_paths(paths: &[PathBuf]) -> Result<(), &'static str> {
    if paths.is_empty() || paths.len() > 128 {
        return Err("Select between 1 and 128 local files or folders to drag");
    }
    if paths.iter().any(|path| !path.is_absolute()) {
        return Err("External drag requires absolute local filesystem paths");
    }
    Ok(())
}

pub struct DragSession {
    pub helper: &'static str,
    pub completed: Receiver<io::Result<ExitStatus>>,
}

fn launch_with<F>(paths: &[PathBuf], mut start: F) -> Result<DragSession, String>
where
    F: FnMut(Helper, &[PathBuf]) -> io::Result<Child>,
{
    validate_paths(paths).map_err(str::to_owned)?;
    for helper in Helper::candidates() {
        match start(helper, paths) {
            Ok(mut child) => {
                // Reap off-thread and report helper failures to the UI.
                let (sender, completed) = mpsc::channel();
                thread::spawn(move || {
                    let _ = sender.send(child.wait());
                });
                return Ok(DragSession {
                    helper: helper.display_name(),
                    completed,
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("Cannot launch {}: {error}", helper.display_name())),
        }
    }
    Err("External drag needs ripdrag, dragon-drop, or python3-gi (GTK3). No files were changed; use Ctrl+C and paste into the destination app instead.".into())
}

pub fn launch(paths: &[PathBuf]) -> Result<DragSession, String> {
    launch_with(paths, |helper, paths| helper.configure(paths).spawn())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outbound_drag_only_accepts_absolute_local_paths() {
        assert!(validate_paths(&[]).is_err());
        assert!(validate_paths(&[PathBuf::from("relative")]).is_err());
        assert!(validate_paths(&[PathBuf::from("/tmp/a b\n --untrusted")]).is_ok());
        assert!(validate_paths(&vec![PathBuf::from("/tmp/file"); 129]).is_err());
    }

    #[test]
    fn failed_helper_exit_is_reported_without_blocking_gui() {
        use std::time::Duration;
        let files = [PathBuf::from("/tmp/ricefield-drag-source")];
        let session = launch_with(&files, |_, _| Command::new("false").spawn()).unwrap();
        let status = session
            .completed
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert!(!status.success());
        assert_eq!(session.helper, "ripdrag");
    }

    #[test]
    fn bridge_does_not_invoke_shell() {
        let paths = [PathBuf::from("/tmp/a file; $(false)")];
        let command = Helper::Ripdrag.configure(&paths);
        assert_eq!(command.get_program(), "ripdrag");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec!["--and-exit", "/tmp/a file; $(false)"]
        );
        let gtk_cmd = Helper::GtkBridge.configure(&paths);
        assert_eq!(gtk_cmd.get_program(), "python3");
        let args: Vec<_> = gtk_cmd.get_args().collect();
        assert_eq!(args[0], "-c");
        assert_eq!(args[2], "/tmp/a file; $(false)");
    }
}
