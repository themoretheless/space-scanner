#!/bin/bash
# Offline macOS integration tests. Only use the production signature check for
# --dry-run. All submission paths replace both preflight and Apple tools.
set -euo pipefail
unset CDPATH
cd "$(dirname "$0")/.."
# shellcheck source=scripts/notarize.sh
source scripts/notarize.sh

if [[ "${1:-}" == --fixture ]]; then
    scenario=$2
    log=$3
    shift 3
    preflight() {
        echo check >> "$log"
        [[ "$scenario" != blocked ]]
    }
    apple_tool() {
        echo "$1 $2" >> "$log"
        case "$1 $2" in
            'notarytool submit')
                [[ -f "$3" && "$4 $5 $6 $7 $8" == '--keychain-profile Fixture --wait --output-format json' ]] || exit 5
                case "$scenario" in
                    invalid) echo '{"status":"Invalid"}' ;;
                    missing) echo '{}' ;;
                    malformed) echo 'not json' ;;
                    error) echo '{"status":"Accepted"}'; return 1 ;;
                    *) echo '{"status":"Accepted"}' ;;
                esac
                ;;
            'stapler staple') [[ "$scenario" != staple-failed ]] ;;
            'stapler validate') [[ "$3" == */recheck/SpaceScanner.app && "$scenario" != validate-failed ]] ;;
            *) exit 6 ;;
        esac
    }
    notarize "$@"
    exit
fi

app=${1:-target/dist/SpaceScanner.app}
test_dir=$(mktemp -d "${TMPDIR:-/tmp}/notary-tests.XXXXXXXX")
trap 'rm -rf -- "$test_dir"' EXIT
out="$test_dir/Archive with spaces.zip"
log="$test_dir/log"
scripts/notarize.sh "$app" --dry-run
run_case() {
    : > "$log"
    /bin/bash scripts/test-notarize.sh --fixture "$1" "$log" "$app" --submit \
        --keychain-profile "${2-Fixture}" --output "$out" > "$test_dir/output" 2>&1
}

for item in blocked invalid missing malformed error staple-failed validate-failed; do
    if run_case "$item"; then echo "Unexpected success for $item" >&2; exit 1; fi
    [[ ! -e "$out" ]]
    case "$item" in
        blocked) [[ $(cat "$log") == check ]] ;;
        staple-failed) [[ $(tail -1 "$log") == 'stapler staple' ]] ;;
        validate-failed) [[ $(tail -1 "$log") == 'stapler validate' ]] ;;
        *) [[ $(tail -1 "$log") == 'notarytool submit' ]] ;;
    esac
done
if run_case accepted ''; then exit 1; fi
[[ ! -s "$log" ]]
run_case accepted
[[ -s "$out" && $(tail -1 "$log") == 'stapler validate' ]]
if run_case accepted; then exit 1; fi
[[ ! -s "$log" ]]
/usr/bin/codesign --verify --deep --strict "$app"
echo 'Local notarization tests passed. No network submission.'
