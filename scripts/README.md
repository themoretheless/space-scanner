# Repository tools

Build, packaging and catalog commands live in `crates/space-tools`.

```sh
cargo run -p space-tools -- --help
cargo run -p space-tools -- protections
cargo run -p space-tools -- split
cargo run -p space-tools -- deduplicate
cargo run -p space-tools -- deduplicate --apply
cargo run -p space-tools -- catalog names.txt catalog-wave 15000
cargo run -p space-tools -- pypi
cargo run -p space-tools -- run-app
cargo run -p space-tools --release -- dist-app
cargo run -p space-tools --release -- dist --no-generated
cargo test -p space-mcp --test stdio
```

`catalog` reads a plain UTF-8 package-name list (first whitespace-delimited column),
skips invalid names and existing IDs, and generates disabled cache/log rules for
macOS, Linux and Windows in packs of 800. Prefixes must be lowercase alphanumeric
words separated by hyphens. It requires the requested number of rules before
writing and refuses to overwrite any destination pack. Review inferred paths
before enabling rules. `--root <directory>` selects a separate rules directory
for catalog, split, protections, PyPI generation and duplicate maintenance.

`pypi` reproduces the 100,000 disabled, report-only probes from the checked-in
snapshot in `scripts/catalogs`; existing PyPI output packs cause an error.
For another snapshot batch, use `pypi <names.txt> <source.json> <prefix> <target>`:

```sh
cargo run -p space-tools --release -- pypi scripts/catalogs/pypi-500k-names.txt scripts/catalogs/pypi-500k-source.json pypi500k 500000
```

The names file must contain exactly `ceil(target / 3)` unique safe project names.
Each batch refuses ID collisions and existing output packs, and always generates
disabled report-only probes. Snapshot paths are hypotheses, not verified layouts.
The project UX plan, Top-200 roadmap and feature catalog are maintained directly in `docs/PLAN.md`.
`run-app` builds, bundles and opens the release application on macOS.
The [Handoff](https://developer.apple.com/library/archive/documentation/UserExperience/Conceptual/Handoff/HandoffFundamentals/HandoffFundamentals.html) scaffold declares two screen identifiers. It prepares and reads local `NSUserActivity` objects, with advertisement, search, indexing, prediction and continuation streams disabled. The preview carries no paths, filters, findings or selections. The application does not publish or receive activities across devices. A release integration would need continuation routing through the application delegate and paired apps signed for the same development team.

On an interactive Mac, `cargo run -p space-app --example appkit_smoke --locked` exercises the actual menu targets on the AppKit main thread and removes the temporary menu item on exit.

On macOS, build the app with `dist`, then run `cargo run -p space-tools -- dmg target/dist/SpaceScanner.app target/dist/SpaceScanner-0.1.0-arm64.dmg`. Use a new filename in an existing directory. The command stages the signed bundle alongside an Applications link, verifies the staged signature and checks the compressed disk image before making it available. It does not sign or notarize the image.

Create a local [Homebrew Cask](https://docs.brew.sh/Cask-Cookbook) template with `cargo run -p space-tools -- cask target/dist/SpaceScanner-0.1.0-arm64.dmg target/dist/space-scanner.rb`. Use the final disk image, with its workspace version and actual architecture in the filename (`arm64`, `x86_64` or `universal`). Verify that architecture with `lipo -archs` on the bundled executable. The template computes SHA-256 from the image bytes and assumes a GitHub release tag of `v<version>`. It does not publish that release, submit a tap or install anything. Regenerate after any change to the image.

Generate a local [Sparkle appcast](https://sparkle-project.org/documentation/publishing/) draft with `cargo run -p space-tools -- appcast target/dist/SpaceScanner-0.1.0-arm64.dmg target/dist/appcast.xml`. The draft uses the bundle version, minimum system version, image size and modification time. Keep feeds separate by architecture. Before distribution, sign the final enclosure with the release tooling, set the publication date and verify the hosted asset. The app never downloads this unsigned feed.

Run `cargo run -p space-tools -- notary-check target/dist/SpaceScanner.app` for a local [Apple notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) preflight. It verifies bundle integrity and the main signature, checks the Developer ID, timestamp, Hardened Runtime and debug entitlement, and locates both Apple tools. It requires no credentials and never uploads. The default ad-hoc build fails the release check by design. Append `--inspect` to read its JSON blockers without failing on a development signature. A damaged bundle fails in either mode.

Run `scripts/notarize.sh target/dist/SpaceScanner.app` on macOS for a local ZIP round trip and the same inspection. Both the default and `--dry-run` leave the input intact, require no profile and discard the temporary files. `scripts/test-notarize.sh` exercises refusal, service errors and successful responses with offline test doubles.

For an authorized release only, prepare an app signed with Developer ID and a named Keychain profile following [Apple’s notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow). The following command **sends the ZIP to Apple** after strict local checks.

```sh
scripts/notarize.sh /path/to/SpaceScanner.app --submit --keychain-profile NAME --output /path/to/new.zip
```

The script requires an explicit `Accepted` response, staples a private copy and verifies the signature and ticket after extracting the final archive. Existing outputs are refused. Keep the submission ID from the JSON and review the Apple log even after acceptance. The command does not sign, publish or replace the original app.

`dist-app` packages `target/dist/SpaceScanner.app` (ad-hoc signed) and `target/dist/SpaceScanner-macos.zip`.
`dist [--no-generated] [--zip] [--no-build]` is the bundle step CI runs on macOS:
it builds the release app, assembles `target/dist/SpaceScanner.app` with the rule packs,
and optionally zips it. `--no-generated` leaves generated packs out, `--no-build` reuses
an existing release binary.
On other platforms run `cargo run -p space-app --release`.

The historical expansion-wave generators are retired. Their checked-in YAML
outputs remain the source of truth, including curated browser, community,
platform and language-project rules. Maintain those declarative packs directly;
new name-based waves use the general `catalog` command. No interpreter is needed
for the Rust commands above.

## App icon

The macOS bundle uses [AppIcon.icns](../crates/space-app/assets/AppIcon.icns). To rebuild its ten Finder resolutions from the ring in the app bar, run `swift scripts/app-icon.swift` from the repository root on macOS. The build uses the checked-in asset and does not require Swift.

## Demo gallery

Run `scripts/demo-shots.sh` after building the macOS app bundle or the Linux release executable. It creates 78 MiB of synthetic files in a temporary directory and writes three fresh captures to `target/screenshots/`. It isolates the home directory and index, and ignores pointer movement during these captures. Inspect the result before replacing the [checked-in screenshots](../docs/screenshots/).

### Linux window check

For a local Linux desktop, run `scripts/demo-shots.sh` directly after building. For a headless Debian or Ubuntu machine with the build dependencies, add `libxkbcommon-x11-0`, `libgl1-mesa-dri`, `xauth` and `xvfb`. The command below exercises the real window through X11 and software OpenGL. It cannot measure hardware acceleration.

```bash
cargo build --locked -p space-app
SPACE_APP_BIN=target/debug/space-scanner SPACE_RENDERER=glow LIBGL_ALWAYS_SOFTWARE=1 \
  xvfb-run -a -s '-screen 0 1500x960x24 -nolisten tcp' scripts/demo-shots.sh
```

`SPACE_APP_BIN` selects the exact executable. `SPACE_SHOTS_DIR` sets an alternate output directory. Check that all three pictures show the 78 MiB Studio folder. The wider layouts should use Ctrl for search on Linux and Command on macOS.

## Single-frame UI review

The app can save one frame through its PNG export writer and close. For example, after the macOS `dist` command above, run this from the repository root.

```sh
out=$(mktemp -d)
SPACE_UI_SHOT="$out/narrow.png" SPACE_UI_SIZE=760x560 SPACE_UI_SHOT_DELAY=2 \
  ./target/dist/SpaceScanner.app/Contents/MacOS/SpaceScanner
```

Use an existing output directory and a fresh filename. `SPACE_UI_SIZE` sets the requested window size in points for this run only. At 2× scale, 760 × 560 points produce a 1520 × 1120 PNG. The capture leaves the saved interactive window dimensions intact. `SPACE_UI_SHOT_DELAY` sets a time threshold in seconds (default 2). A scan can still be running when the frame is captured.

The Linux [interactive walkthrough](ui-shots.sh) also needs xdotool and Python with Pillow. It runs each session on a private Xvfb display and stops only the app process it launched. Use disposable input for this coordinate-based review. Set `SPACE_BIN` for another executable, `SPACE_FAKE_HOME` for a populated test home, or `SPACE_RULES_DIR` for a small rule pack. Check the frames before relying on the result. The script opens the removal dialog and cancels it.

```sh
scripts/ui-shots.sh target/walkthrough /path/to/test-folder
```
