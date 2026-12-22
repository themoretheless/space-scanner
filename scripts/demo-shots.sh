#!/bin/bash
# Generate screenshots from a private, disposable set of sample files.
set -euo pipefail
cd "$(dirname "$0")/.."
case "$(uname -s)" in
    Darwin) default_bin=target/dist/SpaceScanner.app/Contents/MacOS/SpaceScanner ;;
    Linux) default_bin=target/release/space-scanner ;;
    *) echo 'Screenshots require macOS or Linux.' >&2; exit 1 ;;
esac
exe=${SPACE_APP_BIN:-$default_bin}
[[ "$exe" = /* ]] || exe="$PWD/$exe"
test -x "$exe" || { echo "Build the application first ($exe)." >&2; exit 1; }
out=${SPACE_SHOTS_DIR:-target/screenshots}
mkdir -p "$out"
tmp=$(mktemp -d /tmp/space-preview.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
export HOME="$tmp/home" TMPDIR="$tmp/tmp" DARWIN_USER_CACHE_DIR="$tmp/cache"
if [[ "$(uname -s)" == Darwin ]]; then
    cfg="$HOME/Library/Application Support/com.themoretheless.SpaceScanner"
else
    export XDG_CONFIG_HOME="$HOME/.config" XDG_CACHE_HOME="$HOME/.cache" XDG_DATA_HOME="$HOME/.local/share"
    cfg="$XDG_CONFIG_HOME/spacescanner"
fi
mkdir -p "$cfg" "$TMPDIR" "$DARWIN_USER_CACHE_DIR" "$tmp/Studio"
sample() {
    mkdir -p "$tmp/Studio/$(dirname "$1")"
    dd if=/dev/zero of="$tmp/Studio/$1" bs=1048576 count="$2" 2>/dev/null
}
sample "Footage/Field notes.mov" 15
sample "Footage/Intro.mp4" 7
sample "Footage/Drafts/Cut 01.mov" 4
sample "Footage/Drafts/Cut 02.mov" 6
sample "Audio/Interview.wav" 10
sample "Audio/Intro.wav" 5
sample "Audio/Theme.mp3" 3
sample "Artwork/Poster.psd" 7
sample "Artwork/Background.png" 4
sample "Artwork/Proofs.zip" 2
sample "Exports/Preview.mp4" 9
sample "Storyboard.pdf" 5
sample "Notes.txt" 1
shot() {
    export SPACE_UI_STATIC=1 SPACE_UI_SHOT="$tmp/$1.png" SPACE_UI_SIZE="$2" SPACE_UI_SHOT_DELAY="${SPACE_UI_SHOT_DELAY:-2}"
    export SPACE_CACHE_DIR="$tmp/$1-index"
    cat > "$cfg/settings.json" <<JSON
{"default_view":"$3","default_size_mode":"OnDisk","flags":{"show_percent_parent":true,"debounce_filter_ms":150},"window_width":1280,"window_height":800,"language":"$4","skin":"$5","reduce_motion":true}
JSON
    (cd "$tmp" && "$exe" Studio)
    test -s "$SPACE_UI_SHOT"
    mv "$SPACE_UI_SHOT" "$out/$1.png"
    if command -v sips >/dev/null; then
        sips -g pixelWidth -g pixelHeight "$out/$1.png"
    else
        printf '%s\n' "$out/$1.png"
    fi
}
shot rings 1280x800 sunburst En Map
shot rectangles 1024x700 container Ru Columns
shot compact 640x480 sunburst Ru Map
