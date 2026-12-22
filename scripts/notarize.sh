#!/bin/bash
# A dry run never contacts the notary service. The release path only uses a
# pre-existing Keychain profile and staples a private copy of the bundle.
set -euo pipefail

usage() {
    echo "Usage: $0 SpaceScanner.app [--dry-run]" >&2
    echo "       $0 SpaceScanner.app --submit --keychain-profile NAME --output NEW.zip" >&2
    exit 2
}

preflight() {
    (cd "$(dirname "${BASH_SOURCE[0]}")/.." &&
        cargo run --quiet --locked -p space-tools -- notary-check "$@")
}

apple_tool() {
    /usr/bin/xcrun "$@"
}

archive() {
    /usr/bin/ditto -c -k --sequesterRsrc --keepParent "$1" "$2"
    /usr/bin/ditto -x -k "$2" "$3"
    /usr/bin/codesign --verify --deep --strict "$3/SpaceScanner.app"
}

notarize() (
    umask 077
    unset CDPATH
    [[ -d "${1:-}" && "$1" == *.app ]] || usage
    local source_app dir='' profile='' output='' stage status
    source_app=$(cd -- "$1" && pwd -P)
    shift
    case "$#" in
        0) ;;
        1) [[ "$1" == --dry-run ]] || usage ;;
        5)
            [[ "$1" == --submit && "$2" == --keychain-profile && "$3" != -* &&
                "$3" =~ [^[:space:]] && "$4" == --output && "$5" == *.zip ]] || usage
            profile=$3
            dir=$(cd -- "$(dirname -- "$5")" && pwd -P)
            output="$dir/${5##*/}"
            [[ "$dir/" != "$source_app/"* && ! -e "$output" && ! -L "$output" ]] ||
                { echo 'Choose a new output path outside the bundle.' >&2; exit 2; }
            ;;
        *) usage ;;
    esac
    dir=${dir:-$(cd -- "${TMPDIR:-/tmp}" && pwd -P)}
    [[ "$dir/" != "$source_app/"* ]] || usage
    stage=$(mktemp -d "$dir/.space-notary.XXXXXXXX")
    trap 'rm -rf -- "$stage"' EXIT
    local app="$stage/SpaceScanner.app"
    /usr/bin/ditto "$source_app" "$app"
    if [[ -z "$profile" ]]; then
        preflight "$app" --inspect
        archive "$app" "$stage/upload.zip" "$stage/check"
        echo 'Verified the local ZIP. No submission made.'
        exit 0
    fi
    preflight "$app"
    archive "$app" "$stage/upload.zip" "$stage/check"
    apple_tool notarytool submit "$stage/upload.zip" --keychain-profile "$profile" \
        --wait --output-format json > "$stage/result.json"
    cat "$stage/result.json"
    status=$(/usr/bin/plutil -extract status raw -o - "$stage/result.json")
    [[ "$status" == Accepted ]] ||
        { echo 'Missing or unsuccessful notarization status.' >&2; exit 1; }
    apple_tool stapler staple "$app"
    archive "$app" "$stage/release.zip" "$stage/recheck"
    apple_tool stapler validate "$stage/recheck/SpaceScanner.app"
    [[ ! -d "$output" ]] || exit 1
    /bin/ln -h "$stage/release.zip" "$output"
    echo "Validated stapled archive at $output"
)

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    notarize "$@"
fi
