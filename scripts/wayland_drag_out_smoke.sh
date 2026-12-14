#!/usr/bin/env bash
# Outgoing Wayland drag-and-drop smoke test for RiceField.
#
# Starts a disposable headless labwc (private HOME, XDG_RUNTIME_DIR and D-Bus,
# no X11), a real GTK3 drop target (scripts/gtk_drop_target.py) and RiceField,
# then drives a virtual pointer (RiceBowl's wayland_pointer_click example) and a
# virtual keyboard (wtype) to check that:
#   1. one file dragged out of RiceField arrives in GTK as a file:// URI,
#      with spaces and umlauts intact,
#   2. a multi-selection (Ctrl+A) arrives as several URIs,
#   3. dropping on empty space or a target that refuses the types cancels,
#      without a crash and without touching the files,
#   4. after all that, an internal drag onto a folder still copies the file.
# Never touches the developer's ~/.config, ~/.local or running session.
#
# Usage: scripts/wayland_drag_out_smoke.sh
#   RICEFIELD_BIN        (default target/release/ricefield)
#   WAYLAND_POINTER_CLICK (default ../Ricebowl/components/riceplate-wayland/target/release/examples/wayland_pointer_click)
set -euo pipefail
ROOT=$(cd -- "$(dirname -- "$0")/.." && pwd)
BIN=${RICEFIELD_BIN:-"$ROOT/target/release/ricefield"}
CLICK=${WAYLAND_POINTER_CLICK:-"$ROOT/../Ricebowl/components/riceplate-wayland/target/release/examples/wayland_pointer_click"}
for exe in "$BIN" "$CLICK"; do
    [[ -x "$exe" ]] || { echo "missing executable: $exe" >&2; exit 1; }
done
for cmd in labwc wlr-randr wtype dbus-daemon python3 grim swaybg; do
    command -v "$cmd" >/dev/null || { echo "missing tool: $cmd" >&2; exit 1; }
done

WORK=$(mktemp -d "${TMPDIR:-/tmp}/ricefield-wl-drag.XXXXXX")
PIDS=()
cleanup() {
    local pid
    for ((i = ${#PIDS[@]} - 1; i >= 0; i--)); do
        pid=${PIDS[$i]}
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
    if [[ -n "${KEEP_WORK:-}" ]]; then echo "kept $WORK" >&2; else rm -rf -- "$WORK"; fi
}
trap cleanup EXIT INT TERM

W=1800 H=800
mkdir -p "$WORK/runtime" "$WORK/home" "$WORK/labwc" "$WORK/config" "$WORK/state" "$WORK/cache"
chmod 0700 "$WORK/runtime" "$WORK/home"
FIX="$WORK/home/Drag Test"
mkdir -p "$FIX/Ziel Ordner"
printf 'one\n' > "$FIX/a b.txt"
printf 'two\n' > "$FIX/Müller Ä.txt"
printf 'three\n' > "$FIX/plain.txt"
cat > "$WORK/labwc/rc.xml" <<'XML'
<?xml version="1.0"?>
<labwc_config>
  <core><gap>0</gap></core>
  <placement><policy>automatic</policy></placement>
  <windowRules>
    <windowRule identifier="ricefield-drop-target" serverDecoration="no">
      <action name="MoveTo" x="1200" y="0"/>
      <action name="ResizeTo" width="600" height="500"/>
    </windowRule>
    <windowRule identifier="RiceField" serverDecoration="no">
      <action name="MoveTo" x="0" y="0"/>
    </windowRule>
  </windowRules>
</labwc_config>
XML
: > "$WORK/labwc/autostart"

BASE=(env -i "PATH=$PATH" "HOME=$WORK/home" "XDG_RUNTIME_DIR=$WORK/runtime"
    "XDG_CONFIG_HOME=$WORK/config" "XDG_STATE_HOME=$WORK/state" "XDG_CACHE_HOME=$WORK/cache"
    "XDG_DATA_DIRS=/usr/local/share:/usr/share" "LANG=C.UTF-8"
    "DBUS_SESSION_BUS_ADDRESS=unix:path=$WORK/runtime/bus" "GSETTINGS_BACKEND=memory")
dbus-daemon --session --nofork --address="unix:path=$WORK/runtime/bus" >"$WORK/dbus.log" 2>&1 &
PIDS+=($!)
"${BASE[@]}" WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
    labwc --config-dir "$WORK/labwc" >"$WORK/labwc.log" 2>&1 &
PIDS+=($!)
for _ in $(seq 100); do [[ -S "$WORK/runtime/wayland-0" ]] && break; sleep 0.1; done
[[ -S "$WORK/runtime/wayland-0" ]] || { echo "labwc did not start" >&2; cat "$WORK/labwc.log" >&2; exit 1; }
WL=("${BASE[@]}" WAYLAND_DISPLAY=wayland-0)
OUT=$("${WL[@]}" wlr-randr | awk 'NR==1{print $1}')
"${WL[@]}" wlr-randr --output "$OUT" --custom-mode "${W}x${H}@60Hz" --scale 1 >/dev/null
# A desktop background client, as in a real session.
"${WL[@]}" swaybg -c '#303030' >"$WORK/swaybg.log" 2>&1 &
PIDS+=($!)

# Headless labwc only has a keyboard while a virtual one exists. Without it
# RiceField never has keyboard focus, and every new wtype keyboard races the
# clients' fresh wl_keyboard. Keep one virtual keyboard for the whole run.
"${WL[@]}" wtype -s 900000 &
PIDS+=($!)

start_target() {
    "${WL[@]}" GDK_BACKEND=wayland python3 "$ROOT/scripts/gtk_drop_target.py" "$@" >"$WORK/target.out" 2>"$WORK/target.err" &
    TARGET_PID=$!
    PIDS+=("$TARGET_PID")
    for _ in $(seq 100); do grep -q '^ready' "$WORK/target.out" && return 0; sleep 0.1; done
    echo "GTK drop target did not map" >&2; cat "$WORK/target.err" >&2; exit 1
}
stop_target() { kill "$TARGET_PID" 2>/dev/null || true; wait "$TARGET_PID" 2>/dev/null || true; }
start_target

"${WL[@]}" LIBGL_ALWAYS_SOFTWARE=1 RUST_BACKTRACE=1 "$BIN" --theme macos "$FIX" >"$WORK/ricefield.log" 2>&1 &
RF_PID=$!
PIDS+=("$RF_PID")
sleep 3
kill -0 "$RF_PID" 2>/dev/null || { echo "RiceField exited" >&2; cat "$WORK/ricefield.log" >&2; exit 1; }

click() { "${WL[@]}" "$CLICK" "$1" "$2" "$W" "$H" >/dev/null; sleep 0.6; }
drag() { "${WL[@]}" WAYLAND_CLICK_DRAG_HOLD_MS="${HOLD:-900}" "$CLICK" --drag-to "$3" "$4" "$1" "$2" "$W" "$H" >/dev/null; sleep 1.2; }
alive() { kill -0 "$RF_PID" 2>/dev/null || { echo "RiceField crashed" >&2; cat "$WORK/ricefield.log" >&2; exit 1; }; }
shot() { "${WL[@]}" grim "$WORK/$1.png"; }
received() { grep -c '^{' "$WORK/target.out" || true; }

# Rows of the list view (macos profile, window at 0,0, 1120x720 by default):
# Ziel Ordner, a b.txt, Müller Ä.txt, plain.txt. The GTK target covers x 1200-1800, y 0-500.
NAME_X=300 R_DIR=171 R_AB=203 R_MU=235 R_PLAIN=267
TX=1500 TY=250
if [[ -n "${EXPLORE:-}" ]]; then shot explore; KEEP_WORK=1; exit 0; fi
fail() { shot failure; echo "FAIL: $*" >&2; echo "--- target" >&2; cat "$WORK/target.out" "$WORK/target.err" >&2
    echo "--- ricefield" >&2; tail -n 30 "$WORK/ricefield.log" >&2; KEEP_WORK=1; exit 1; }
expect_drop() { # COUNT_BEFORE PYTHON_ASSERTION_ON_LAST_DROP
    local before=$1 now
    now=$(received)
    [[ "$now" -eq $((before + 1)) ]] || fail "expected one new drop, got $((now - before))"
    tail -n 1 "$WORK/target.out" | FIX="$FIX" python3 -c "$2" || fail "drop content: $(tail -n 1 "$WORK/target.out")"
}

# 1. One file with a space in its name and in its folder.
n=$(received); drag $NAME_X $R_AB $TX $TY; alive
expect_drop "$n" 'import json,os,sys; d=json.loads(sys.stdin.read()); fix=os.environ["FIX"]
assert d["paths"] == [fix + "/a b.txt"], d
assert d["uris"][0].endswith("/Drag%20Test/a%20b.txt"), d
print("OK single file with spaces:", d["uris"][0])'

# 2. Umlauts.
n=$(received); drag $NAME_X $R_MU $TX $TY; alive
expect_drop "$n" 'import json,os,sys; d=json.loads(sys.stdin.read())
assert d["paths"] == [os.environ["FIX"] + "/Müller Ä.txt"], d
assert d["uris"][0].endswith("/M%C3%BCller%20%C3%84.txt"), d
print("OK umlauts:", d["uris"][0])'

# 3. Multi-selection: Ctrl+A in the list, then drag one selected row.
click 600 500
"${WL[@]}" wtype -M ctrl a -m ctrl; sleep 0.6
shot selected
n=$(received); drag $NAME_X $R_PLAIN $TX $TY; alive
expect_drop "$n" 'import json,os,sys; d=json.loads(sys.stdin.read()); fix=os.environ["FIX"]
want = {fix + "/" + n for n in ("Ziel Ordner", "a b.txt", "Müller Ä.txt", "plain.txt")}
assert set(d["paths"]) == want and len(d["paths"]) == 4, d
print("OK multi-select:", len(d["paths"]), "URIs")'

# 4. Cancel: drop on the bare desktop background (no client accepts it).
click 600 500
n=$(received); drag $NAME_X $R_AB 1500 700; alive
[[ "$(received)" -eq "$n" ]] || fail "drop on empty space delivered data"
# labwc 0.7.1 does not end a drag released over the background (labwc #1673,
# fixed in 0.7.2): the grab lasts until the next release over a client. Finish
# it on RiceField's own empty list area, which must be a no-op, so that test 5
# starts a fresh drag.
click 600 500; alive
for f in "a b.txt" "Müller Ä.txt" "plain.txt"; do [[ -f "$FIX/$f" ]] || fail "$f vanished after the cancel"; done
[[ -z "$(ls -A "$FIX/Ziel Ordner")" ]] || fail "cancelled drag changed Ziel Ordner"
echo "OK cancel on empty space: nothing delivered, RiceField alive"

# 5. Refused: a GTK window that only accepts image/png.
stop_target; : > "$WORK/target.out"; start_target --accept image/png
drag $NAME_X $R_AB $TX $TY; alive
[[ "$(received)" -eq 0 ]] || fail "target accepting only image/png received data"
echo "OK refused by target: nothing delivered, RiceField alive"

# 6. Internal drag still copies (no regression, no stuck button after the drags above).
drag $NAME_X $R_PLAIN $NAME_X $R_DIR; alive
[[ -f "$FIX/Ziel Ordner/plain.txt" && -f "$FIX/plain.txt" ]] || fail "internal drag did not copy plain.txt into Ziel Ordner"
echo "OK internal drag copies into a folder"

# 7. A drag that leaves the window and comes back is still an internal drop.
"${WL[@]}" WAYLAND_CLICK_DRAG_HOLD_MS=600 WAYLAND_CLICK_DRAG_VIA="1160,400" \
    "$CLICK" --drag-to $NAME_X $R_DIR $NAME_X $R_MU "$W" "$H" >/dev/null; sleep 1.5; alive
[[ -f "$FIX/Ziel Ordner/Müller Ä.txt" && -f "$FIX/Müller Ä.txt" ]] || fail "drag out and back did not copy into Ziel Ordner"
echo "OK drag out and back into the window copies into the folder"

for f in "a b.txt" "Müller Ä.txt" "plain.txt"; do [[ -f "$FIX/$f" ]] || fail "source file $f vanished"; done
echo "PASS wayland drag-out smoke"
