#!/usr/bin/env bash
# scripts/ui-shots.sh <out-dir> [scan-path]
# Run against a private Linux display. Never select a window on the user's desktop.
set -euo pipefail
exec xvfb-run -a -s '-screen 0 1600x1000x24 -nolisten tcp' bash -s -- "$@" <<'WALKTHROUGH'
set -euo pipefail
OUT=${1:?out dir}
SCAN=${2:-/usr/share}
BIN=${SPACE_BIN:-./target/release/space-scanner}
test -x "$BIN"
mkdir -p "$OUT"
work=$(mktemp -d)
app_pid=
stop_app() {
    if [[ -n $app_pid ]]; then
        kill "$app_pid" 2>/dev/null || true
        wait "$app_pid" 2>/dev/null || true
        app_pid=
    fi
}
cleanup() {
    stop_app
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
unset WAYLAND_DISPLAY SPACE_UI_SHOT SPACE_UI_SIZE SPACE_UI_STATIC
export HOME=${SPACE_FAKE_HOME:-$work/home}
export XDG_RUNTIME_DIR="$work/run" XDG_CONFIG_HOME="$work/config"
export XDG_DATA_HOME="$work/share" XDG_CACHE_HOME="$HOME/.cache" SPACE_CACHE_DIR="$work/index"
export SPACE_RENDERER=${SPACE_RENDERER:-glow} LIBGL_ALWAYS_SOFTWARE=1
mkdir -p "$HOME" "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/spacescanner"
chmod 700 "$XDG_RUNTIME_DIR"
printf '{}\n' > "$XDG_CONFIG_HOME/spacescanner/settings.json"

W=1280 H=800
shot() {
    kill -0 "$app_pid"
    python3 - "$W" "$H" "$OUT/$1.png" <<'PY'
import os, sys
from PIL import ImageGrab
w, h, path = sys.argv[1:]
ImageGrab.grab(bbox=(0, 0, int(w), int(h)), xdisplay=os.environ['DISPLAY']).save(path)
PY
}
click() { xdotool mousemove "$1" "$2" click 1; sleep "${3:-0.6}"; }
key() { xdotool key --clearmodifiers "$1"; sleep 0.6; }
resize() {
    W=$1 H=$2
    xdotool windowsize "$WIN" "$W" "$H"
    xdotool windowmove "$WIN" 0 0
    sleep 0.7
}
launch() {
    stop_app
    xdotool mousemove 1500 950
    "$BIN" "$@" >>"$OUT/app.log" 2>&1 &
    app_pid=$!
    WIN=$(timeout 30 xdotool search --sync --onlyvisible --all --limit 1 --pid "$app_pid" --name 'Space Scanner')
    xdotool windowfocus "$WIN"
    resize "$W" "$H"
    sleep "${LAUNCH_WAIT:-2}"
}

launch;                shot 01-scan
launch "$SCAN";        shot 02-usage
click 155 220;         shot 03-usage-selected
click 17 220;          shot 04-usage-queued
resize 1000 700;       shot 05-usage-medium
resize 760 560;        shot 06-usage-narrow-list
click 716 144          # Close the inspector before switching to the map.
click 79 84;           shot 07-usage-narrow-map
click 91 525;          shot 08-review
key Escape
click 680 531;         shot 09-confirm
key Escape

W=1280 H=800
launch;                sleep "${CLEANUP_WAIT:-3}"; shot 10-cleanup
click 212 318;         shot 11-cleanup-selected
click 90 766;          shot 12-review-wide
key Escape
click 1200 772;        shot 13-confirm-wide
key Escape

launch;                key shift+slash; shot 14-shortcuts
key Escape
click 1234 27;         shot 15-more-menu
xdotool mousemove 1100 287; sleep 0.8; shot 16-language-menu
WALKTHROUGH
