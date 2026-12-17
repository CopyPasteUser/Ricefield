<div align="center">

<img src="assets/ricefield.png" alt="RiceField application icon" width="88">

# RiceField

**One Rust file manager, seven desktop personalities.**

A standalone Linux file manager (Rust + egui) with careful file safety and seven
genuinely different interfaces. It works on its own and follows the rice of
[RiceBowl](https://github.com/CopyPasteUser/Ricebowl) live.

[Get started](#get-started) · [File chooser](#the-open-and-save-dialog) ·
[Gallery](docs/screenshots/README.md) · [Documentation](#documentation)

**Linux x86_64** · **X11 and Wayland** · **MIT licensed**

</div>

| Windows 10 | XP Luna | macOS (Big Sur) |
| :---: | :---: | :---: |
| [![Windows 10 interface](docs/screenshots/win10.png)](docs/screenshots/win10.png) | [![XP Luna interface](docs/screenshots/xp-luna.png)](docs/screenshots/xp-luna.png) | [![macOS interface](docs/screenshots/macos.png)](docs/screenshots/macos.png) |

| Windows 7 Aero | Frutiger Aero | Windows 98 | ChromeOS |
| :---: | :---: | :---: | :---: |
| [![Windows 7 interface](docs/screenshots/win7.png)](docs/screenshots/win7.png) | [![Frutiger Aero interface](docs/screenshots/frutiger-aero.png)](docs/screenshots/frutiger-aero.png) | [![Windows 98 interface](docs/screenshots/win98.png)](docs/screenshots/win98.png) | [![ChromeOS interface](docs/screenshots/chromeos.png)](docs/screenshots/chromeos.png) |

Every picture is an unedited capture of the running app. Each look has its own
navigation, layout and controls, not just colours. Windows 10, XP Luna and macOS also
draw their own title bar, menus and drive overview.

## What it does

- **Navigate:** tabs, separate windows, split view (`F3`) with pane comparison,
  breadcrumbs, history, type-ahead, Places, bookmarks and the Trash.
- **Organize:** copy, move, batch rename, duplicate, links, tags, multi-selection
  and per-transfer conflict choices that never overwrite silently.
- **Work faster:** live refresh, list/compact/icon views, zoom, search and filters,
  previews and thumbnails, templates, custom actions, Open With and a terminal (`F4`).
- **Archives:** browse, verify, extract and create ZIP, TAR, 7z and RAR (libarchive).
- **Storage:** SMB, SFTP, WebDAV and MTP browsing with guarded single-file uploads,
  plus UDisks2 device actions.
- **Undo** for eligible session operations, and recovery evidence after an interruption.

## The Open and Save dialog

| Windows 10 | XP Luna | macOS |
| :---: | :---: | :---: |
| [![File chooser in the Windows 10 look](docs/screenshots/picker-win10.png)](docs/screenshots/picker-win10.png) | [![File chooser in the XP Luna look](docs/screenshots/picker-xp-luna.png)](docs/screenshots/picker-xp-luna.png) | [![File chooser in the macOS look](docs/screenshots/picker-macos.png)](docs/screenshots/picker-macos.png) |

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

- **1.0.0** is the stable release for the documented daily-use scope; `main` carries
  fixes and 1.1 work.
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

RiceField is independent of Microsoft, Apple and Google. The looks are inspired by
familiar desktops; all bundled graphics are original.
