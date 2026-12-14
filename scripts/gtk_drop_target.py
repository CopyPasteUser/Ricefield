#!/usr/bin/env python3
"""Real GTK3 drop target for RiceField's outgoing drag smoke test.

Opens one window (app id ``ricefield-drop-target``) that accepts ``text/uri-list``
drops (``--accept image/png`` makes it accept only a type RiceField never
offers, to exercise a refused drop). Every received drop is printed to stdout
as one JSON line: ``{"target": MIME, "uris": [...], "paths": [...]}`` where
``paths`` are the URIs decoded with GLib, exactly as a GTK application sees
them. Prints ``ready`` once the window is mapped. Never writes files.
"""
from __future__ import annotations

import argparse
import json
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--accept", default="text/uri-list")
    parser.add_argument("--size", default="600x500")
    args = parser.parse_args()
    GLib.set_prgname("ricefield-drop-target")
    width, height = (int(v) for v in args.size.split("x"))
    window = Gtk.Window(title="RiceField drop target")
    window.set_default_size(width, height)
    label = Gtk.Label(label=f"Drop here ({args.accept})")
    window.add(label)
    window.drag_dest_set(Gtk.DestDefaults.ALL, [Gtk.TargetEntry.new(args.accept, 0, 0)],
                         Gdk.DragAction.COPY | Gdk.DragAction.MOVE)

    def received(_widget, _context, _x, _y, data, _info, _time):
        uris = list(data.get_uris() or [])
        paths = [GLib.filename_from_uri(uri)[0] for uri in uris if uri.startswith("file://")]
        print(json.dumps({"target": str(data.get_target()), "uris": uris, "paths": paths},
                         ensure_ascii=False), flush=True)
        label.set_text(f"Received {len(uris)} item(s)")

    window.connect("drag-data-received", received)
    window.connect("destroy", Gtk.main_quit)
    window.connect("map-event", lambda *_: print("ready", flush=True))
    window.show_all()
    Gtk.main()
    return 0


if __name__ == "__main__":
    sys.exit(main())
