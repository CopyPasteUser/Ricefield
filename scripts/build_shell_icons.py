#!/usr/bin/env python3
"""Render RiceField's shell icon sets to PNG.

Every picture here is original RiceBowl/RiceField artwork: the folder, place and
document icons come from RiceBowl's own icon packs, everything else is drawn
below. No Microsoft or Apple artwork is used.

Usage: build_shell_icons.py RICEBOWL_ICON_DIR
"""
import pathlib
import re
import sys

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf, Gio, GLib  # noqa: E402

OUT = pathlib.Path(__file__).resolve().parent.parent / "assets" / "shell"
SIZE = 128

PACK = [
    "app", "archive", "audio", "bin", "bin-full", "code", "computer", "documents",
    "downloads", "drive", "file", "folder", "home", "image", "link", "music",
    "network", "pdf", "pictures", "sheet", "slides", "text", "video", "writing",
]

LUNA = {
    "folder": "places/folder", "documents": "places/folder-documents",
    "downloads": "places/folder-download", "music": "places/folder-music",
    "pictures": "places/folder-pictures", "videos": "places/folder-videos",
    "home": "places/user-home", "desktop": "places/user-desktop",
    "computer": "places/computer",
    "network": "places/network-workgroup", "search": "apps/system-search", "settings": "apps/preferences-system",
}

# Extra folders: the pack's music folder with another mark on it.
MARKS = {
    "videos": '<rect x="-7" y="-5.5" width="14" height="11" rx="1.6" fill="{0}"/><path d="M-2 -2.8L3 0L-2 2.8Z" fill="#fff"/>',
    "desktop": '<rect x="-7" y="-5.5" width="14" height="9" rx="1.2" fill="{0}"/><path d="M-3.4 6.2H3.4M0 3.5V6" stroke="{0}" stroke-width="1.8"/>',
}


def svg(body, box=64, extra=""):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {box} {box}">'
            f"<defs>{extra}</defs>{body}</svg>")


# --- XP style document icons: white sheet, blue-grey edge, coloured pictogram ---
SHEET_DEFS = ('<linearGradient id="p" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#fff"/>'
              '<stop offset=".6" stop-color="#f6f8fd"/><stop offset="1" stop-color="#cfd9ee"/></linearGradient>'
              '<linearGradient id="t" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#7db2f5"/>'
              '<stop offset="1" stop-color="#2a62c4"/></linearGradient>'
              '<linearGradient id="s" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#f4f6fa"/>'
              '<stop offset="1" stop-color="#9fb0cc"/></linearGradient>')


def sheet(mark):
    return svg('<path d="M13 5H40L53 18V60H13Z" fill="#20304f" opacity=".22" transform="translate(2 1)"/>'
               '<path d="M12 4H39L52 17V59H12Z" fill="url(#p)" stroke="#6f83a8" stroke-width="1.8" stroke-linejoin="round"/>'
               '<path d="M39 4V17H52Z" fill="#c3d0e8" stroke="#6f83a8" stroke-width="1.8" stroke-linejoin="round"/>'
               + mark, extra=SHEET_DEFS)


def lines(color="#8ea2c6", top=24, count=6, left=18, right=46):
    return "".join(f'<path d="M{left} {top + 5 * i}H{right if i % 3 != 2 else right - 9}" '
                   f'stroke="{color}" stroke-width="1.8"/>' for i in range(count))


LUNA_DOCS = {
    "file": sheet('<path d="M18 13H33" stroke="#b9c6de" stroke-width="1.8"/>'),
    "text": sheet(lines() + '<path d="M18 13H33" stroke="#8ea2c6" stroke-width="1.8"/>'),
    "writing": sheet('<rect x="6" y="26" width="27" height="25" rx="2.5" fill="url(#t)" stroke="#1d4796" stroke-width="1.6"/>'
                     '<path d="M12 33H27M12 38H27M12 43H21" stroke="#fff" stroke-width="2.6"/>' + lines(left=37, count=6)),
    "sheet": sheet('<rect x="6" y="25" width="29" height="26" rx="2.5" fill="#2f9e4a" stroke="#1a6b2f" stroke-width="1.6"/>'
                   '<path d="M11 33H30M11 39H30M11 45H30M17 29V48M24 29V48" stroke="#fff" stroke-width="1.8"/>' + lines(left=39, count=6)),
    "slides": sheet('<rect x="6" y="26" width="29" height="24" rx="2.5" fill="#e07b2c" stroke="#9c4d10" stroke-width="1.6"/>'
                    '<path d="M20 31A8 8 0 1 0 28 39H20Z" fill="#fff"/><path d="M23 29A8 8 0 0 1 30 36H23Z" fill="#ffe1c2"/>' + lines(left=39, count=6)),
    "pdf": sheet('<rect x="6" y="30" width="36" height="18" rx="2" fill="#d03b2f" stroke="#8c1d14" stroke-width="1.6"/>'
                 '<path d="M11 44V34H14.6Q17 34 17 37T14.6 40H11M20 34H23Q28 34 28 39T23 44H20ZM31 44V34H37M31 39H36" '
                 'fill="none" stroke="#fff" stroke-width="2"/>'),
    "image": sheet('<rect x="17" y="22" width="30" height="25" fill="#bfe1ff" stroke="#47699c" stroke-width="1.6"/>'
                   '<circle cx="39" cy="29" r="3.4" fill="#ffd548"/><path d="M18 46L27 33L34 42L38 38L46 46Z" fill="#3f9b45"/>'),
    "audio": sheet('<path d="M27 47V26L43 22V43" fill="none" stroke="#2a62c4" stroke-width="3.2"/>'
                   '<ellipse cx="23" cy="47" rx="5" ry="4" fill="#2a62c4"/><ellipse cx="39" cy="43" rx="5" ry="4" fill="#2a62c4"/>'),
    "video": sheet('<rect x="16" y="25" width="32" height="24" fill="#2b3446" stroke="#161c28" stroke-width="1.4"/>'
                        '<path d="M16 29H48M16 45H48" stroke="#fff" stroke-width="3" stroke-dasharray="3 3"/>'
                        '<path d="M28 32L38 37L28 42Z" fill="#7db2f5"/>'),
    "code": sheet('<path d="M26 29L18 37L26 45M38 29L46 37L38 45M34 26L30 48" fill="none" stroke="#2a62c4" stroke-width="3"/>'),
    "archive": sheet('<path d="M31 5V36" stroke="#c99116" stroke-width="5" stroke-dasharray="3.2 3.2"/>'
                     '<rect x="25" y="35" width="12" height="15" rx="2" fill="#ffd76b" stroke="#a8740c" stroke-width="1.8"/>'
                     '<path d="M31 41V46" stroke="#a8740c" stroke-width="2.6"/>'),
    "app": svg('<rect x="6" y="10" width="54" height="46" rx="3" fill="#20304f" opacity=".2"/>'
               '<rect x="4" y="8" width="54" height="46" rx="3" fill="#fff" stroke="#1d4796" stroke-width="2"/>'
               '<path d="M4 11Q4 8 7 8H55Q58 8 58 11V19H4Z" fill="url(#t)" stroke="#1d4796" stroke-width="2"/>'
               '<rect x="48" y="11" width="6" height="5" rx="1" fill="#e2573c"/>'
               '<rect x="10" y="25" width="17" height="22" fill="#cfe0fb"/><path d="M32 27H52M32 34H52M32 41H45" stroke="#8ea2c6" stroke-width="2.6"/>',
               extra=SHEET_DEFS),
    "link": sheet('<rect x="14" y="33" width="22" height="22" rx="2" fill="#fff" stroke="#51658c" stroke-width="1.8"/>'
                  '<path d="M19 50Q19 41 28 41M24 36.5L30 41.2L24 46" fill="none" stroke="#1c57c0" stroke-width="3"/>'),
}

# --- Coloured commands, shared by the ribbon, the XP toolbar and task lists ---
CMD_DEFS = SHEET_DEFS + (
    '<linearGradient id="f" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#ffe9a6"/><stop offset="1" stop-color="#f2bc45"/></linearGradient>'
    '<radialGradient id="g" cx=".38" cy=".28" r=".85"><stop stop-color="#b9f0a4"/><stop offset=".45" stop-color="#4fb548"/><stop offset="1" stop-color="#1d7a25"/></radialGradient>'
    '<radialGradient id="r" cx=".38" cy=".28" r=".85"><stop stop-color="#ffc0ad"/><stop offset=".5" stop-color="#e25a3c"/><stop offset="1" stop-color="#a52a12"/></radialGradient>')


def page(x, y, w=26, h=34):
    return (f'<path d="M{x} {y}H{x + w - 8}L{x + w} {y + 8}V{y + h}H{x}Z" fill="#fff" stroke="#5b6f93" stroke-width="2.2" stroke-linejoin="round"/>'
            f'<path d="M{x + 5} {y + 14}H{x + w - 5}M{x + 5} {y + 20}H{x + w - 5}M{x + 5} {y + 26}H{x + w - 9}" stroke="#4a8ad8" stroke-width="2"/>')


FOLDER = ('<path d="M6 16Q6 13 9 13H24L30 19H55Q58 19 58 22V51H6Z" fill="#e0a52f"/>'
          '<path d="M6 25H58V50Q58 53 55 53H9Q6 53 6 50Z" fill="url(#f)" stroke="#c78a1b" stroke-width="1.5"/>')


def cmd(body):
    return svg(body, extra=CMD_DEFS)


def disc(fill, body):
    edge = "#14561b" if fill == "g" else "#7c1b09"
    return cmd(f'<circle cx="32" cy="32" r="27" fill="url(#{fill})" stroke="{edge}" stroke-width="2"/>'
               f'<ellipse cx="30" cy="18" rx="17" ry="9" fill="#fff" opacity=".35"/>{body}')


ARROW = '<path d="M{} 32H{}M{} 19L{} 32L{} 45" fill="none" stroke="#fff" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"/>'
COMMANDS = {
    "copy": cmd(page(9, 8) + page(27, 22)),
    "paste": cmd('<rect x="8" y="10" width="40" height="48" rx="3" fill="#d9a05a" stroke="#8c5a1d" stroke-width="2"/>'
                 '<rect x="19" y="5" width="18" height="11" rx="3" fill="#c9d1de" stroke="#5c687d" stroke-width="2"/>' + page(27, 24)),
    "cut": cmd('<path d="M22 6L40 42M42 6L24 42" stroke="#76849c" stroke-width="5" stroke-linecap="round"/>'
               '<circle cx="19" cy="49" r="8" fill="none" stroke="#2f6fcb" stroke-width="5"/><circle cx="45" cy="49" r="8" fill="none" stroke="#2f6fcb" stroke-width="5"/>'),
    "path": cmd('<rect x="5" y="18" width="54" height="28" fill="#fff" stroke="#5b6f93" stroke-width="2.4"/>'
                '<path d="M12 39L20 25M25 39L33 25" stroke="#2f6fcb" stroke-width="3.4"/><path d="M38 37H52" stroke="#2f6fcb" stroke-width="3.4"/>'),
    "move": cmd(FOLDER + '<path d="M18 39H42M33 29L44 39L33 49" fill="none" stroke="#1f62c9" stroke-width="6" stroke-linejoin="round"/>'),
    "copy-to": cmd(FOLDER + page(20, 22, 24, 30)),
    "delete": cmd('<path d="M14 14L50 50M50 14L14 50" stroke="#d5311f" stroke-width="10" stroke-linecap="round"/>'),
    "delete-luna": disc("r", '<path d="M22 22L42 42M42 22L22 42" stroke="#fff" stroke-width="7" stroke-linecap="round"/>'),
    "rename": cmd('<rect x="4" y="22" width="56" height="22" fill="#fff" stroke="#5b6f93" stroke-width="2.4"/><rect x="9" y="27" width="28" height="12" fill="#2f7fe0"/>'
                  '<path d="M43 12H53M48 12V53M43 53H53" stroke="#33415c" stroke-width="3"/>'),
    "new-folder": cmd(FOLDER + '<path d="M50 4L52.6 12.4L61 15L52.6 17.6L50 26L47.4 17.6L39 15L47.4 12.4Z" fill="#fff36b" stroke="#e09b12" stroke-width="1.6"/>'),
    "new-item": cmd(page(13, 10, 34, 44) + '<path d="M49 3L51.6 11.4L60 14L51.6 16.6L49 25L46.4 16.6L38 14L46.4 11.4Z" fill="#fff36b" stroke="#e09b12" stroke-width="1.6"/>'),
    "properties": cmd(page(10, 5, 40, 54) + '<path d="M21 42L29 50L50 27" fill="none" stroke="#d5311f" stroke-width="6" stroke-linecap="round" stroke-linejoin="round"/>'),
    "open": cmd(FOLDER + '<path d="M22 50L34 33L58 33L50 53Z" fill="#fff1bf" stroke="#c78a1b" stroke-width="1.5"/>'),
    "edit": cmd(page(8, 6, 36, 50) + '<path d="M25 46L50 16L57 22L32 52L23 55Z" fill="#f6b73c" stroke="#8c5a1d" stroke-width="2" stroke-linejoin="round"/>'),
    "select-all": cmd("".join(f'<rect x="{x}" y="{y}" width="22" height="22" fill="#a9cff6" stroke="#2f7fe0" stroke-width="2.4"/>' for x in (7, 35) for y in (7, 35))),
    "select-none": cmd("".join(f'<rect x="{x}" y="{y}" width="22" height="22" fill="#fff" stroke="#7687a6" stroke-width="2.4" stroke-dasharray="4 3"/>' for x in (7, 35) for y in (7, 35))),
    "invert": cmd("".join(f'<rect x="{x}" y="{y}" width="22" height="22" fill="{c}" stroke="#2f7fe0" stroke-width="2.4"/>'
                          for x, y, c in ((7, 7, "#a9cff6"), (35, 7, "#fff"), (7, 35, "#fff"), (35, 35, "#a9cff6")))),
    "zip": cmd(FOLDER + '<path d="M44 14V36" stroke="#6b5216" stroke-width="5" stroke-dasharray="3 3"/><rect x="39" y="36" width="10" height="13" rx="2" fill="#e6eaf2" stroke="#59657b" stroke-width="2"/>'),
    "pane-nav": cmd('<rect x="5" y="9" width="54" height="46" fill="#fff" stroke="#5b6f93" stroke-width="2.4"/><rect x="5" y="9" width="19" height="46" fill="#7fb4ee" stroke="#5b6f93" stroke-width="2.4"/><path d="M30 20H53M30 29H53M30 38H53" stroke="#a9b6cd" stroke-width="2.4"/>'),
    "pane-preview": cmd('<rect x="5" y="9" width="54" height="46" fill="#fff" stroke="#5b6f93" stroke-width="2.4"/><rect x="36" y="9" width="23" height="46" fill="#7fb4ee" stroke="#5b6f93" stroke-width="2.4"/><path d="M11 20H31M11 29H31M11 38H31" stroke="#a9b6cd" stroke-width="2.4"/>'),
    "view-grid": cmd("".join(f'<rect x="{x}" y="{y}" width="20" height="17" fill="#7fb4ee" stroke="#33588f" stroke-width="2"/><path d="M{x + 2} {y + 23}H{x + 18}" stroke="#6b7a94" stroke-width="2.6"/>' for x in (8, 36) for y in (5, 34))),
    "view-list": cmd("".join(f'<rect x="{x}" y="{y}" width="8" height="8" fill="#7fb4ee" stroke="#33588f" stroke-width="1.8"/><path d="M{x + 12} {y + 4}H{x + 23}" stroke="#6b7a94" stroke-width="3"/>' for x in (6, 35) for y in (8, 21, 34, 47))),
    "view-details": cmd("".join(f'<rect x="6" y="{y}" width="8" height="8" fill="#7fb4ee" stroke="#33588f" stroke-width="1.8"/><path d="M19 {y + 4}H34M39 {y + 4}H47M51 {y + 4}H58" stroke="#6b7a94" stroke-width="3"/>' for y in (8, 21, 34, 47))),
    "view-tiles": cmd("".join(f'<rect x="{x}" y="{y}" width="14" height="14" fill="#7fb4ee" stroke="#33588f" stroke-width="2"/><path d="M{x + 18} {y + 4}H{x + 27}M{x + 18} {y + 10}H{x + 25}" stroke="#6b7a94" stroke-width="2.6"/>' for x in (4, 35) for y in (11, 37))),
    "sort": cmd('<path d="M18 8V52M8 42L18 53L28 42" fill="none" stroke="#2f7fe0" stroke-width="5"/><path d="M35 14H59M35 26H53M35 38H47M35 50H42" stroke="#6b7a94" stroke-width="5"/>'),
    "hidden": cmd('<path d="M5 32Q32 4 59 32Q32 60 5 32Z" fill="#fff" stroke="#5b6f93" stroke-width="3"/><circle cx="32" cy="32" r="10" fill="#2f7fe0"/><circle cx="32" cy="32" r="4" fill="#12305e"/>'),
    "options": cmd('<rect x="7" y="7" width="50" height="50" fill="#fff" stroke="#5b6f93" stroke-width="2.4"/><path d="M14 20L18 24L25 15M14 34L18 38L25 29M14 48L18 52L25 43" fill="none" stroke="#2f9e4a" stroke-width="3.4"/><path d="M31 21H50M31 35H50M31 49H50" stroke="#6b7a94" stroke-width="3"/>'),
    "pin": cmd('<path d="M38 6L58 26L50 29L41 38L40 50L14 24L26 23L35 14Z" fill="#4a8ee6" stroke="#1f4f9c" stroke-width="2.4" stroke-linejoin="round"/><path d="M26 38L8 56" stroke="#5c687d" stroke-width="4" stroke-linecap="round"/>'),
    "eject": cmd('<path d="M32 10L55 38H9Z" fill="#6fae5c" stroke="#2f6b22" stroke-width="2.4" stroke-linejoin="round"/><rect x="9" y="44" width="46" height="9" fill="#6fae5c" stroke="#2f6b22" stroke-width="2.4"/>'),
    "connect": cmd('<rect x="6" y="20" width="40" height="22" rx="3" fill="#e6eaf2" stroke="#59657b" stroke-width="2.4"/><circle cx="38" cy="31" r="3" fill="#4fb548"/><path d="M26 42V54M10 54H42" stroke="#59657b" stroke-width="4"/><path d="M52 6V26M42 16H62" stroke="#2f9e4a" stroke-width="6"/>'),
    "nav-back": disc("g", ARROW.format(47, 18, 30, 17, 30)),
    "nav-forward": disc("g", ARROW.format(17, 46, 34, 47, 34)),
    "nav-up": cmd(FOLDER + '<path d="M32 62V34M19 45L32 31L45 45" fill="none" stroke="#fff" stroke-width="13" stroke-linejoin="round"/><path d="M32 60V35M20 45L32 32L44 45" fill="none" stroke="#2f9e36" stroke-width="7" stroke-linejoin="round"/>'),
    "folders": cmd(FOLDER.replace("#c78a1b", "#9c6a10") + '<path d="M16 34H48M16 42H40" stroke="#b57d15" stroke-width="3"/>'),
    "go": cmd('<rect x="4" y="4" width="56" height="56" rx="9" fill="url(#g)" stroke="#14561b" stroke-width="2.4"/>' + ARROW.format(16, 46, 33, 47, 33)),
    "refresh-luna": cmd('<path d="M50 24A21 21 0 1 0 53 36" fill="none" stroke="#2f9e36" stroke-width="8"/><path d="M53 8V28H33Z" fill="#2f9e36"/>'),
    "share": cmd('<path d="M8 30V54H48V38" fill="none" stroke="#5b6f93" stroke-width="4"/><path d="M20 42Q22 22 44 22V10L60 27L44 43V32Q30 31 20 42Z" fill="#2f7fe0"/>'),
    "mail": cmd('<rect x="5" y="14" width="54" height="37" fill="#fff" stroke="#5b6f93" stroke-width="2.6"/><path d="M6 15L32 37L58 15" fill="none" stroke="#5b6f93" stroke-width="2.6"/>'),
    "info": disc("g", "").replace("url(#g)", "#2f7fe0").replace("#14561b", "#1b4a90").replace("</svg>", '<circle cx="32" cy="19" r="4" fill="#fff"/><path d="M32 28V47" stroke="#fff" stroke-width="7"/></svg>'),
}

# --- One-colour line glyphs: white on transparent, tinted at run time ---
G = {
    "arrow-left": "M20 12H4.5M11 5L4 12L11 19",
    "arrow-right": "M4 12H19.5M13 5L20 12L13 19",
    "arrow-up": "M12 20V4.5M5 11L12 4L19 11",
    "chevron-left": "M15 4.5L7.5 12L15 19.5",
    "chevron-right": "M9 4.5L16.5 12L9 19.5",
    "chevron-down": "M4.5 8.5L12 16L19.5 8.5",
    "chevron-up": "M4.5 15.5L12 8L19.5 15.5",
    "refresh": "M19.5 12A7.5 7.5 0 1 1 17 6.4M17.6 2.5V7H13",
    "search": "M15.2 15.2L21 21M17 10A7 7 0 1 1 3 10A7 7 0 0 1 17 10Z",
    "close": "M5 5L19 19M19 5L5 19",
    "check": "M4.5 12.5L9.5 17.5L19.5 6.5",
    "grid": "M4 4H10V10H4ZM14 4H20V10H14ZM4 14H10V20H4ZM14 14H20V20H14Z",
    "list": "M4 6H20M4 12H20M4 18H20",
    "compact": "M4 5H10M14 5H20M4 10H10M14 10H20M4 15H10M14 15H20M4 20H10M14 20H20",
    "sidebar": "M3 5.5H21V18.5H3ZM9 5.5V18.5",
    "share": "M8.5 10H6V21H18V10H15.5M12 15V3M8 6.5L12 2.5L16 6.5",
    "tag": "M3.5 11V4.5A1 1 0 0 1 4.5 3.5H11L20.5 13L13 20.5ZM7.6 7.7V7.6",
    "more": "M21 12A9 9 0 1 1 3 12A9 9 0 0 1 21 12ZM8 12V12.01M12 12V12.01M16 12V12.01",
    "sort": "M4 6H20M7 12H17M10 18H14",
    "clock": "M21 12A9 9 0 1 1 3 12A9 9 0 0 1 21 12ZM12 6.5V12L15.5 14",
    "home": "M3.5 11.5L12 3.8L20.5 11.5M5.5 10V20.2H18.5V10M10 20V14.5H14V20",
    "desktop": "M3 4.5H21V16.5H3ZM3 8H21M8.5 20H15.5",
    "documents": "M6 3H14L19 8V21H6ZM14 3V8H19M9 13H16M9 17H16",
    "downloads": "M21 12A9 9 0 1 1 3 12A9 9 0 0 1 21 12ZM12 7V16M8 12.5L12 16.5L16 12.5",
    "pictures": "M3 5H21V19H3ZM3 16L8.5 11L13 15.5L16 13L21 17M16 9V9.01",
    "music": "M9 18V6L19 4V16M9 18A2.8 2.4 0 1 1 8.9 17.2M19 16A2.8 2.4 0 1 1 18.9 15.2",
    "video": "M3 5H21V19H3ZM7 5V19M17 5V19M3 9.7H7M3 14.3H7M17 9.7H21M17 14.3H21",
    "folder": "M3 18.5V6.5A1.5 1.5 0 0 1 4.5 5H9.5L11.5 7H19.5A1.5 1.5 0 0 1 21 8.5V18.5A1 1 0 0 1 20 19.5H4A1 1 0 0 1 3 18.5ZM3 10.5H21",
    "drive": "M5.5 5H18.5L21 14V19H3V14ZM3 14H21M17.5 16.6V16.61",
    "external": "M4 7H20V17H4ZM16.5 14V14.01M7 14H11",
    "network": "M21 12A9 9 0 1 1 3 12A9 9 0 0 1 21 12ZM3 12H21M12 3Q17 7.5 17 12T12 21Q7 16.5 7 12T12 3Z",
    "server": "M4 4H20V10H4ZM4 14H20V20H4ZM16.5 7V7.01M16.5 17V17.01",
    "computer": "M3 4.5H21V16H3ZM9 20.2H15M12 16V20",
    "trash": "M4.5 6.5H19.5M9 6.5V4H15V6.5M6.3 6.5L7.2 20.5H16.8L17.7 6.5M10 10V17M14 10V17",
    "eject": "M12 5L20 14.5H4ZM4 19H20",
    "eye": "M2.5 12Q12 2 21.5 12Q12 22 2.5 12ZM15 12A3 3 0 1 1 9 12A3 3 0 0 1 15 12Z",
    "new-folder": "M3 18.5V6.5A1.5 1.5 0 0 1 4.5 5H9.5L11.5 7H19.5A1.5 1.5 0 0 1 21 8.5V18.5A1 1 0 0 1 20 19.5H4A1 1 0 0 1 3 18.5ZM12 10V16.5M8.7 13.2H15.3",
    "star": "M12 3.5L14.6 9.2L20.8 9.9L16.2 14.1L17.4 20.2L12 17.1L6.6 20.2L7.8 14.1L3.2 9.9L9.4 9.2Z",
    "pin": "M14 3L21 10L18 11L14.5 14.5L14 19L5 10L9.5 9.5L13 6ZM9 15L4 20",
    "link": "M6 18Q6 9 15 9M11 4.5L16 9L11 13.5",
}


def glyph(path, width=1.6):
    return svg(f'<path d="{path}" fill="none" stroke="#fff" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"/>', 24)


def render(source, target, size=SIZE):
    data = source.encode() if isinstance(source, str) else source
    stream = Gio.MemoryInputStream.new_from_bytes(GLib.Bytes.new(data))
    picture = GdkPixbuf.Pixbuf.new_from_stream_at_scale(stream, size, size, True, None)
    target.parent.mkdir(parents=True, exist_ok=True)
    picture.savev(str(target), "png", [], [])


def main():
    packs = pathlib.Path(sys.argv[1])
    for pack, folder in (("RiceBowl-Ten-Desktop", "ten"), ("RiceBowl-Meridian-Desktop", "mac")):
        for name in PACK:
            render((packs / pack / f"{name}.svg").read_bytes(), OUT / folder / f"{name}.png")
        music = (packs / pack / "music.svg").read_text()
        ink = re.search(r'stroke="(#[0-9a-f]+)" stroke-width="2"', music).group(1)
        for name, mark in MARKS.items():
            folder_svg = re.sub(r"(<g transform=[^>]*>).*</g>", lambda m, mark=mark: m.group(1) + mark.format(ink) + "</g>", music)
            render(folder_svg, OUT / folder / f"{name}.png")
    for name in ("bin", "bin-full", "drive"):
        render((packs / "RiceBowl-Ten-Desktop" / f"{name}.svg").read_bytes(), OUT / "luna" / f"{name}.png")
    for name, source in LUNA.items():
        render((packs / "RiceHub-Luna-Icons/scalable" / f"{source}.svg").read_bytes(), OUT / "luna" / f"{name}.png")
    for name, source in LUNA_DOCS.items():
        render(source, OUT / "luna" / f"{name}.png")
    for name, source in COMMANDS.items():
        render(source, OUT / "cmd" / f"{name}.png", 96)
    for name, path in G.items():
        render(glyph(path), OUT / "glyph" / f"{name}.png", 96)


if __name__ == "__main__":
    main()
