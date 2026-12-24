# RiceField Optimization Plan

Created: 2026-12-24  
Repository: `/home/simon/Ricefield` (`CopyPasteUser/Ricefield`, branch `main`, HEAD `2de5724`)  
Live binary: `/usr/local/bin/ricefield` (`~/.local/bin/ricefield` symlinked to it)

---

## Baseline Metrics (2026-12-24)

| Metric | Value |
| :--- | :--- |
| Total Rust LOC | `75,397` |
| Largest files | `src/app.rs` (`17,680` LOC, 787 KB), `src/filesystem.rs` (`10,137` LOC, 376 KB), `src/journal.rs` (`3,846` LOC), `src/app/native.rs` (`3,176` LOC) |
| Release binary size | `23 MB` (`lto = "thin"`, `codegen-units = 1`, `strip = true`) |
| Release build time | `4m 42s` |
| Live memory (PID `315315`) | `53.7 MB PSS` / `104.7 MB RSS` (`29.9 MB Private_Dirty`, `16.7 MB Private_Clean`, `0 kB Swap`) |
| Live thread count | `15` |
| Thumbnail disk cache | `~/.cache/ricefield` = `6.1 MB` (unbounded) |
| Untracked clutter | `/home/simon/Ricefield/Ricefield/` (`19 MB` nested clone from Dec 6), `scripts/__pycache__/` |

---

## Phase 1 — Quick Wins (Lightness, Repo Hygiene & Build Speed)

Goal: Zero idle wakeups on local folders, no wasted background-tab NAS scans, faster local builds, smaller release binary, clean repo.

### 1.1 Lazy background-tab refresh (`src/app.rs`)
- Currently `refresh_all()` (`src/app.rs:3767`) calls `self.scan(index)` for **every** open tab, even hidden tabs pointing at slow CIFS/NAS shares.
- **Changes:**
  - Add `needs_refresh: bool` (default `false`) to `struct Tab`.
  - In `refresh_all()`: determine visible tab indices (`self.active` plus the split partner from `self.split_indices()` if split view is active).
    - Visible tabs: call `self.scan(index)` immediately and set `needs_refresh = false`.
    - Hidden tabs: set `self.tabs[index].needs_refresh = true` without starting a scan.
  - When activating a tab (in `tab_command(TabCommand::Activate(_))` and when activating/enabling a split pane): if `self.tabs[index].needs_refresh`, clear it and call `self.scan(index)`.
- **Test:** Unit test verifying that `refresh_all()` marks hidden tabs dirty without triggering a scan until activated.

### 1.2 Zero-wakeup local `DirWatcher` via `eventfd` (`src/dir_watch.rs`)
- Currently `DirWatcher::start` (`src/dir_watch.rs:68-74`) wakes every `250 ms` via `libc::poll` timeout just to check `thread_stop`.
- **Changes:**
  - Create a non-blocking `libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK)` (`stop_fd`).
  - Store a duplicated/shared `stop_fd` handle (or `Arc<OwnedFd>`) on `DirWatcher`; in `Drop`, set `stop = true` and write `1u64.to_ne_bytes()` to `stop_fd`.
  - In the watcher loop, `poll` on **both** `inotify_fd` and `stop_fd`:
    - On local filesystems (`!network`): timeout is **`-1`** (wait forever, **0 idle wakeups**; wakes only on real kernel events or `Drop`).
    - On network mounts (`network == true`): timeout is `2000 ms` (or `50 ms` while debouncing `pending_since`).
- **Test:** Unit test verifying `DirWatcher::drop` exits cleanly within `< 100 ms` on a local temp dir, and existing `detects_external_file_creation_in_watched_directory` still passes.

### 1.3 Cargo release & fast-release profiles (`Cargo.toml`)
- First confirm there is no `std::panic::catch_unwind` anywhere in `src/`.
- Add `panic = "abort"` to `[profile.release]` (drops unwind tables, ~1–2 MB smaller binary).
- Add a fast local iteration profile:
  ```toml
  [profile.fast-release]
  inherits = "release"
  lto = false
  codegen-units = 16
  ```
- Note: Keep `[profile.release]` fully optimized for final installs.

### 1.4 Repo hygiene
- Verify `/home/simon/Ricefield/Ricefield/` is an obsolete nested clone from Dec 6 (`git -C /home/simon/Ricefield/Ricefield status` and date check) and remove it (`rm -rf /home/simon/Ricefield/Ricefield`).
- Remove `scripts/__pycache__/` and add `scripts/__pycache__/` (or `__pycache__/`) to `.gitignore` if not already present.

---

## Phase 2 — NAS / CIFS Performance & Cache Hygiene

Goal: Fast large NAS folder browsing (`/mnt/medien`), avoid unnecessary SMB video reads, bound disk cache growth.

### 2.1 Parallel `metadata_for` on network mounts (`src/filesystem.rs`)
- Currently `scan_directory` (`src/filesystem.rs:414-459`) calls `metadata_for(&entry_path)` sequentially for every entry. On CIFS/SMB each file incurs a separate network roundtrip.
- **Changes:**
  - Make `dir_watch::is_network_mount(path: &Path) -> bool` `pub(crate)` so `filesystem.rs` and `thumbnail.rs` reuse it (single source of truth).
  - In `scan_directory`: collect `read_dir` paths first (checking `cancelled`). If `is_network_mount(path)` and entry count `> 32`, fan out `metadata_for` across a bounded **6-thread** `std::thread::scope` pool (atomic index counter + early exit on `cancelled`), keeping local folders on the zero-overhead sequential path.
  - Benchmark read-only scan time on `/mnt/medien` before and after.
- **Test:** Verify `scan_directory` produces identical `Vec<Entry>` (ignoring order before sort) and respects `cancelled: &AtomicBool`.

### 2.2 Network-aware thumbnails & bounded disk cache (`src/thumbnail.rs`)
- Currently `Key::from_entry` (`src/thumbnail.rs:41-61`) schedules automatic video/image thumbnails identically for local drives and CIFS/NAS mounts, and `~/.cache/ricefield/thumbnails` has no size/count cap.
- **Changes:**
  - For paths where `dir_watch::is_network_mount(&entry.path)` is `true`: skip automatic video thumbnails (`preview::video_thumbnail_extension(&ext)`) and skip image thumbnails larger than `50 MiB` (unless explicitly opened in Preview).
  - Add a bounded disk-cache pruning helper (`prune_disk_cache(dir, max_bytes, max_files)`) with defaults `MAX_DISK_CACHE_BYTES = 64 * 1024 * 1024` and `MAX_DISK_CACHE_FILES = 1500`. Evict oldest `mtime` `.png` files once on startup (or when exceeding budget) on a low-priority background thread (no UI blocking).
- **Test:** Unit test creating synthetic `.png` files with staggered `mtime`s in a temp dir and asserting `prune_disk_cache` enforces both `max_files` and `max_bytes`, keeping newest entries.

---

## Phase 3 — Incremental Modularization (`src/app.rs` & `src/filesystem.rs`)

Goal: Cut incremental build times and make reviews/maintenance easier — strictly zero behavior changes, one commit per extraction.

### 3.1 Extract cohesive submodules from `src/app.rs` (`17,680` LOC)
1. `src/app/transfers.rs` — `prune_vanished_transfer_sources`, `drop_moves`, `drop_action`, `finish_drag`, `drop_files_at`, clipboard/paste helpers.
2. `src/app/dialogs.rs` — modal dialogs (paste options, conflict resolution, properties, archive dialog).
3. `src/app/views.rs` — file list/grid/tiles rendering, marquee selection, inline rename.

### 3.2 Optional follow-up: `regex` feature trim & `src/filesystem.rs` split
- Check if `regex` needs full `unicode` or only `unicode-case` + `std` + `perf` (measure binary size delta before keeping).
- Split `src/filesystem.rs` tests into `src/filesystem/tests.rs` only if build times still benefit noticeably after Phase 3.1.

---

## Verification & Deployment Checklist (Every Phase)

1. Format & lint:
   ```bash
   cargo fmt --manifest-path /home/simon/Ricefield/Cargo.toml --check
   cargo clippy --manifest-path /home/simon/Ricefield/Cargo.toml --all-targets -- -D warnings
   ```
2. Tests:
   ```bash
   cargo test --manifest-path /home/simon/Ricefield/Cargo.toml
   ```
3. Build & measure:
   ```bash
   cargo build --release --manifest-path /home/simon/Ricefield/Cargo.toml
   ls -lh /home/simon/Ricefield/target/release/ricefield
   ```
4. Atomic local install (never `cp`):
   ```bash
   sudo -n install -m 755 /home/simon/Ricefield/target/release/ricefield /usr/local/bin/ricefield
   ```
5. Measure live memory & threads after launching:
   ```bash
   grep -E "^(Rss|Pss|Private_Dirty|Private_Clean|Swap):" /proc/$(pgrep -x ricefield | head -n1)/smaps_rollup
   ls /proc/$(pgrep -x ricefield | head -n1)/task | wc -l
   ```
6. Commit & push (every commit message ends with `[skip ci]`):
   ```bash
   git -C /home/simon/Ricefield commit -m "<scope>: <summary> [skip ci]"
   git -C /home/simon/Ricefield push origin main
   ```

---

## Completed Results (2026-12-24)

- **Phase 1 & 2 (`07a0563`):** `eventfd` `DirWatcher` (0 local idle wakeups), lazy background-tab refresh (`needs_refresh`), `[profile.fast-release]` (kept unwinding because `catch_unwind` guards image/video decoders), obsolete nested `Ricefield/` clone (19 MB) and `scripts/__pycache__/` removed, parallel 6-thread `metadata_for` on network mounts (> 32 entries), skipped automatic video thumbnails / > 50 MiB images on network mounts, bounded disk thumbnail cache (`64 MiB` / `1,500 PNGs`).
- **Phase 3:** Extracted `src/app/transfers.rs` (269 LOC) and `src/app/tests.rs` (1,503 LOC), shrinking `src/app.rs` from `17,692` to `15,932` LOC. Full `unicode` feature kept for `regex` because `file_view::tests::filename_regex_handles_unicode_errors_and_pathological_input` requires `\p{Greek}`.
- **Verification:** `cargo fmt`, `cargo clippy --all-targets -- -D warnings` (0 warnings), full `cargo test` (`588/588` passed after restoring `regex` `unicode`).

---

## Ready-to-Paste Prompt for Next Session

> Setze Phase 1 (und danach Phase 2) aus `/home/simon/Ricefield/docs/optimization-plan.md` um. Prüfe vorher `git status`, führe nach jeder Phase `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` und `cargo test` aus, baue im Release-Modus, installiere atomar nach `/usr/local/bin/ricefield`, committe mit `[skip ci]` und pushe nach `origin/main`. Vergleiche Binary-Größe, Build-Zeit und Live-PSS/Thread-Anzahl mit der Baseline im Plan.
