<div align="center">

<img src="assets/ricefield.png" alt="RiceField application icon" width="88">

# RiceField

**One Rust file manager, four desktop personalities.**

A standalone Linux file manager (Rust + egui) with careful file safety. It works on its own and
follows the rice of [RiceBowl](https://github.com/CopyPasteUser/Ricebowl) live.

[Get started](#get-started) · [File chooser](#the-open-and-save-dialog) ·
[Gallery](docs/screenshots/README.md) · [Documentation](#documentation)

**Linux x86_64** · **X11 and Wayland** · **MIT licensed**

</div>

| Cobalt | Luna |
| :---: | :---: |
| [![RiceField in the Cobalt look](docs/screenshots/ricebowl/windows10.png)](docs/screenshots/ricebowl/windows10.png) | [![RiceField in the Luna look](docs/screenshots/ricebowl/luna.png)](docs/screenshots/ricebowl/luna.png) |
| **Meridian (macOS-like)** | **Phantom** |
| [![RiceField in the Meridian look](docs/screenshots/ricebowl/macos.png)](docs/screenshots/ricebowl/macos.png) | [![RiceField in the Phantom look](docs/screenshots/ricebowl/phantom.png)](docs/screenshots/ricebowl/phantom.png) |

<sub>Captures of the running app under RiceBowl, 22 December 2026, with example files.</sub>

Each look has its own navigation, layout, title bar and controls, not just colours. Four older
looks (Windows 7, Windows 98, Frutiger Aero and ChromeOS) are no longer offered in the picker but
still start with `ricefield --theme win7`, `win98`, `frutiger-aero` or `chromeos`; see the
[gallery](docs/screenshots/README.md).

## What it does

- **Navigate:** tabs, separate windows, split view (`F3`) with pane comparison,
  breadcrumbs, history, type-ahead, Places, bookmarks and a Trash browser with restore.
- **Organize:** copy, move, batch rename, duplicate, links, tags, multi-selection
  and per-transfer conflict choices that never overwrite silently.
- **Work faster:** live refresh, list/compact/icon views, zoom, search and filters,
  previews and thumbnails, templates, custom actions, Open With and a terminal (`F4`).
- **Archives:** browse, verify, extract and create ZIP, TAR, 7z and RAR (libarchive).
- **Storage:** SMB, SFTP, WebDAV and MTP browsing with guarded single-file uploads,
  plus UDisks2 device actions.
- **Undo** for eligible session operations, and recovery evidence after an interruption.
- **English and German**, chosen from your session language.

## The Open and Save dialog

| Cobalt | Luna | macOS | Phantom |
| :---: | :---: | :---: | :---: |
| [![File chooser in the Cobalt look](docs/screenshots/picker-win10.png)](docs/screenshots/picker-win10.png) | [![File chooser in the Luna look](docs/screenshots/picker-xp-luna.png)](docs/screenshots/picker-xp-luna.png) | [![File chooser in the macOS look](docs/screenshots/picker-macos.png)](docs/screenshots/picker-macos.png) | [![File chooser in the Phantom look](docs/screenshots/picker-phantom.png)](docs/screenshots/picker-phantom.png) |

RiceField ships a slim XDG FileChooser portal backend: apps that use the portal get
RiceField's own Open and Save window instead of the full file manager. Inside a
RiceBowl session it opens in the look of the running rice. It is opt-in elsewhere;
see [FileChooser integration](docs/DEFAULT_FILE_PICKER.md). Apps that draw their own
GTK dialog without the portal keep it.

## Get started

Target: Linux x86_64, documented on Ubuntu 24.04 / Linux Mint 22. Building needs a
current [Rust toolchain](https://rustup.rs/).

```bash
sudo apt install build-essential pkg-config libxcb-render0-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libxkbcommon-x11-0 \
  libssl-dev libgl1-mesa-dev libarchive13t64 xdg-utils curl
git clone https://github.com/CopyPasteUser/Ricefield.git
cd Ricefield
bash install.sh
ricefield
```

`install.sh` installs for your user only. It does not change your default file
manager. To make RiceField the default (reversible):

```bash
bash install.sh --default-file-manager
```

Restore with `bash install.sh --restore-default-file-manager`. Details:
[default file manager](docs/DEFAULT_FILE_MANAGER.md).

## Status and limits

- **1.1.0** is the current stable release (22 December 2026) for the documented daily-use
  scope. It adds the Phantom look, native drag-out on Wayland and the rebuilt looks.
- Remote rename, delete and folder creation are not supported; MTP is read-only.
  Remote uploads run only on validated server setups and fail closed otherwise.
- Undo does not reverse every copy, delete or cross-volume move.
- Keep backups and a second file manager for irreplaceable data.

Read the [remote scope](docs/REMOTE-1.0-SCOPE.md) and the
[1.0 status](docs/1.0-STATUS.md) before relying on less common workflows.

## Documentation

[User guide](docs/USAGE.md) · [Screenshot gallery](docs/screenshots/README.md) ·
[Default file manager](docs/DEFAULT_FILE_MANAGER.md) ·
[FileChooser integration](docs/DEFAULT_FILE_PICKER.md) ·
[Recovery runbook](docs/REMOTE-RECOVERY-RUNBOOK.md) ·
[Troubleshooting](docs/TROUBLESHOOTING.md) · [Roadmap](ROADMAP.md) ·
[Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

## Riceware

RiceField is part of the Riceware suite for [RiceBowl](https://github.com/CopyPasteUser/Ricebowl):
[Taskotto](https://github.com/CopyPasteUser/Taskotto) · [Ricepaper](https://github.com/CopyPasteUser/Ricepaper) · [RiceView](https://github.com/CopyPasteUser/Riceview) ·
[RiceCalc](https://github.com/CopyPasteUser/Ricecalc) · [RiceBale](https://github.com/CopyPasteUser/Ricebale) · [RiceSack](https://github.com/CopyPasteUser/Ricesack)

RiceField is independent of Microsoft, Apple and Google. The looks are inspired by
familiar desktops; all bundled graphics are original.
