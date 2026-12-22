#!/usr/bin/env bash
set -euo pipefail

project_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
usage() {
  cat <<'HELP'
Usage: bash install.sh [--default-file-manager | --default-file-picker | --full]
       bash install.sh --default-file-manager-status
       bash install.sh --restore-default-file-manager
       bash install.sh --default-file-picker-status
       bash install.sh --restore-default-file-picker

  (no args)                      Install/update RiceField without changing defaults
  --default-file-manager         Install/update and opt in as this user's default file manager
  --default-file-picker          Install/update and enable the XDG FileChooser portal (uses sudo for /usr/share)
  --full                         Install/update, set default file manager AND enable XDG FileChooser portal
  --default-file-manager-status  Inspect managed file-manager registration (read-only)
  --restore-default-file-manager Restore the previous default file manager (no reinstall)
  --default-file-picker-status   Inspect managed FileChooser portal registration (read-only)
  --restore-default-file-picker  Restore previous FileChooser portal config (no reinstall)
HELP
}

mode=install
if (( $# > 1 )); then
  usage >&2
  exit 2
fi
if (( $# == 1 )); then
  case "$1" in
    --default-file-manager) mode=install-default ;;
    --default-file-picker) mode=install-picker ;;
    --full) mode=install-full ;;
    --default-file-manager-status) mode=status ;;
    --restore-default-file-manager) mode=restore ;;
    --default-file-picker-status) mode=picker-status ;;
    --restore-default-file-picker) mode=picker-restore ;;
    --help|-h) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
fi

if [[ "$mode" == status || "$mode" == restore ]]; then
  python3 "$project_dir/scripts/default_file_manager.py" \
    "$( [[ "$mode" == status ]] && printf status || printf restore )"
  exit
fi

if [[ "$mode" == picker-status ]]; then
  python3 "$project_dir/scripts/default_file_picker.py" status --scope user
  python3 "$project_dir/scripts/default_file_picker.py" status --scope system || true
  exit
fi

if [[ "$mode" == picker-restore ]]; then
  python3 "$project_dir/scripts/default_file_picker.py" restore --scope user || true
  if [[ -d /var/lib/ricefield/default-file-picker ]]; then
    sudo python3 "$project_dir/scripts/default_file_picker.py" restore --scope system
  fi
  exit
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo 'Rust/Cargo is required: https://rustup.rs' >&2
  exit 1
fi

cargo build --manifest-path "$project_dir/Cargo.toml" --locked --release
bash "$project_dir/scripts/install_transaction.sh" \
  "$project_dir/target/release/ricefield" "$project_dir"

if [[ "$mode" == install-default ]]; then
  # Never silently sudo or overwrite other users' settings. The defaults
  # transaction records backups and will refuse conflicts on restoration.
  python3 "$project_dir/scripts/default_file_manager.py" enable
fi

if [[ "$mode" == install-full ]]; then
  if ! python3 "$project_dir/scripts/default_file_manager.py" enable; then
    echo 'Note: default file manager receipt already existed with local changes (continuing with portal setup).' >&2
  fi
fi

# The file dialog runs from its own copy of the program. An update that leaves
# the old copy behind would open every dialog in an outdated look.
dialog_copy="${RICEFIELD_DIALOG_COPY:-/usr/local/libexec/ricefield/ricefield-picker}"
if [[ "$mode" != install-picker && "$mode" != install-full && -f "$dialog_copy" ]] \
  && ! cmp -s -- "$project_dir/target/release/ricefield" "$dialog_copy"; then
  echo 'Updating the copy of RiceField that opens the file dialogs (asks for sudo).'
  if ! sudo python3 "$project_dir/scripts/default_file_picker.py" update \
    --scope system --binary "$project_dir/target/release/ricefield"; then
    echo 'The file dialogs still use the previous version. Run: bash install.sh --default-file-picker' >&2
  fi
fi

if [[ "$mode" == install-picker || "$mode" == install-full ]]; then
  # An existing installation gets the new picker program and
  # filechooser_backend.py; its restore data is kept.
  sudo python3 "$project_dir/scripts/default_file_picker.py" enable \
    --scope system --binary "$project_dir/target/release/ricefield"
  python3 "$project_dir/scripts/default_file_picker.py" enable --scope user || true
  echo 'RiceField XDG FileChooser portal updated and xdg-desktop-portal reloaded.'
fi
