# Space Scanner

Fast native disk-space explorer (Duc-style index + Scanner/WinDirStat/DaisyDisk UX).

## Views

| View | Idea |
|------|------|
| **Sunburst** | Classic Scanner map — recursive rings, arc ∝ size (default) |
| **Container** | Nested treemap — area ∝ size, color by extension |
| **Radial** | Focus center; children as orbital nodes |
| **Cascade** | Icicle bands by depth |

[Rings, 1280 × 800](docs/screenshots/rings.png) · [Rectangles, 1024 × 700](docs/screenshots/rectangles.png) · [Compact list, 640 × 480](docs/screenshots/compact.png)

## Features

- Parallel scan: work-stealing across all cores, stay on the same volume, skip Spotlight/Trash/other mounts
- Small files (&lt;512KB) rolled into one node per folder (faster index, less RAM)
- Hardlink dedup, **On disk / Apparent** sizes
- Pre-sorted tree + `Arc` UI (no per-frame clone)
- Volume-aware Zstandard indexes (`CACHE_VERSION = 8`) with a **stale** badge and BLAKE3 checksums. Legacy v7 indexes remain readable when the path identifies an unambiguous snapshot.
- Volumes list, Back/Forward, search with debounce, folders-only and extension filters, min/max size in MB, largest files, Reveal in Finder
- Map tooltips show name, size and share of the parent folder. Selection opens details.
- Keyboard nav (arrows, Enter, Esc, ⌘1–4 views, ⌘⇧C copy path) — press **?**
- Review queue + **Move to Trash** / **Delete permanently** (right-click to queue)
- **Junk cleaner** (ppduster rule packs): caches / logs / temp → Trash (`space junk`)
- Local Time Machine snapshots list + delete old
- Cancelable scan with running file and byte counts
- **Rescan folder** updates a subtree. A full scan preserves hardlink accounting when needed.
- Persisted settings (`~/Library/Application Support/…/settings.json`)
- CLI: `space scan|ls|du|largest|oldest|dupes|exts|find|export|cache|junk|rm|rules|categories|scenario`

## Scenario: disk full, Docker volumes need review

Run `cargo run -p space-cli -- scenario docker-volumes` (or
`space scenario docker-volumes` with the CLI installed). Use `--json` for the
complete machine-readable volume inventory. This read-only scenario queries the
current Docker context and lists sizes, labels, drivers and container reference
counts, including references from stopped containers.

Volumes without references are candidates for **review**, not automatic deletion.
Check ownership using `docker volume inspect VOLUME`, inspect or back up contents
through a read-only mount, and recheck references before explicitly removing any
selected volume. Named database volumes and anonymous volumes can both contain
valuable data. The scenario never runs prune or removes Docker.raw. Docker's
reclaimable bytes do not promise immediate recovery of the same host disk space.

Additional read-only diagnostic scenarios (all support `--json`):
- `space scenario ai-bloat` — inventory AI coding assistants (`.codex/tmp`, `.codex/worktrees`, `.claude/target-*`, `.claude/worktrees`, `.grok`, Claude/Codex/Cursor/Kimi/Perplexity caches)
- `space scenario vm-disks` — inventory Colima, Lima, Docker, OrbStack, Podman, CoreSimulator, Android AVDs, Claude VM bundles, UTM, Parallels, Tart, Vagrant (allocated vs apparent sparse sizes)
- `space scenario heavy-caches` — inspect top consumers in `~/.cache`, `~/.local/share`, `$TMPDIR`, `$DARWIN_USER_CACHE_DIR`, `~/.pcloud`, `~/.rustup`, `~/.cargo`, `~/.nuget`, `~/Library/Caches`, `~/Library/Application Support`, `/opt/homebrew/var/homebrew` while flagging DuckDB/SQLite stores as `preserve-db`
- `space scenario browsers-electron` — inventory Chrome/Edge/Brave/Arc/Vivaldi/Firefox/Safari caches, Service Worker CacheStorage, Crashpad dumps, OptGuideOnDeviceModel stores, `.bak` profile snapshots, updaters, and Electron/CEF app caches
- `space scenario dev-toolchains` — inventory Rust toolchains, Cargo, Homebrew, .NET/NuGet, npm/yarn/pnpm/bun, uv/pip/conda, Playwright/Puppeteer/Cypress, Gradle/Maven, JetBrains IDEs, CoreSimulator, and Android SDKs

These five filesystem reports warn when a directory or file cannot be inspected. JSON includes `incomplete`, the I/O error count `errors` and up to eight `warnings` with the affected paths. Treat incomplete totals as lower bounds, even if the list is empty. Missing optional applications are expected.

## Roadmap

- Unified plan (UX, Top-200 roadmap, feature backlog): [docs/PLAN.md](docs/PLAN.md)
- Perf notes: [docs/PERF.md](docs/PERF.md)
- [Verification report for the 2026-12-22 working tree](docs/GOALS-2026-12-22.md)

## Run

```bash
# Recommended on macOS (wgpu Metal + Dock .app)
cargo run -p space-tools -- run-app
# Distributable bundle in target/dist/SpaceScanner.app (any OS; --zip on macOS)
cargo run -p space-tools --release -- dist --no-generated

# or
cargo run -p space-app --release

cargo run -p space-cli --release -- scan ~/Downloads
cargo run -p space-cli --release -- ls ~/Downloads
cargo run -p space-cli --release -- du ~/Downloads
cargo run -p space-cli --release -- oldest ~/Downloads --min-size 100M --limit 20
cargo run -p space-cli --release -- dupes ~/Downloads --min-size 10M
cargo run -p space-cli --release -- exts ~/Downloads --limit 15
```

On Debian or Ubuntu with X11, install `libxkbcommon-x11-0` alongside the GUI build dependencies. The app loads the X11 keyboard library when the window opens. A working OpenGL driver is required for the `SPACE_RENDERER=glow` fallback. See the [Linux window check](scripts/README.md#linux-window-check) for a headless run.

Choose a scan profile in Settings or pass `--profile` to index commands.

| Profile | Hidden entries | Small files grouped per folder | Example |
| --- | --- | --- | --- |
| Quick | Skipped | Below 4 MiB | `space ls . --profile quick` |
| Full (default) | Included | Below 512 KiB | `space scan . --profile full` |
| Deep | Included | None | `space find . --profile deep --ext txt` |

An explicit `--small-file-threshold` overrides the profile threshold. Index commands keep existing mount boundaries and exclusions. Quick and Deep bypass the shared index unless the effective options exactly match Full.

Use `space du . --depth 2` for a partial total. The root is level 0. Entries on the last level are visible, but folders there are not opened. Depth-limited results bypass the full index. In the app, **Limit scan depth** keeps all folders in the resulting tree out of the deletion queue.

Use `space scan . --checkpoint` or enable **Save folder listings during scans** in Settings to continue after interruption. Retry with the same root and index directory. The portable reader reuses complete listings of unchanged folders and checks permissions, file metadata and exclusions again. Recently modified folders also require a matching list of names. Large or unstable listings fall back to a fresh scan. This bypasses the shared index. The local journal can contain hidden or excluded names, is limited to 128 MiB per root and is removed on success. After stopping the scan you can discard it by removing its journal under the cache’s `checkpoints-v1` directory.

For a one-off listing, repeat `--exclude` for exact names at any depth or paths relative to the scan root. `--exclude web/node_modules` leaves other copies alone. Absolute paths under the root work too. Use `./cache` to exclude only the top-level cache.

For masks, use `--exclude-glob '*.tmp' --exclude-glob 'src/**/build'` or enter one pattern per line in Settings. A bare glob matches at any depth. A slash anchors the pattern to the scan root. `*` stays within one component, `**` spans directories. Invalid masks stop the scan. Both exclusion modes bypass the shared index.

Index commands default to allocated bytes (`--on-disk`). Use `--apparent` to count logical file sizes. Interactive scan progress goes to terminal stderr. Piping stderr suppresses progress and keeps diagnostics. Human-readable size columns use color only on a terminal. Set `NO_COLOR=1` or `TERM=dumb` to disable it. Exports never add color.

**More → Export → HTML report** saves an offline summary of the current folder, including its path and up to 200 direct children. Review names before sharing. Use `space export . --format html --limit 50 -o report.html` for a CLI report. A zero limit includes all direct children. **Copy email summary** copies aggregate sizes, file count, scan time and any partial-scan warning to the clipboard. It omits names and paths.

JSON reports declare `schema_version` (currently 1) and `report_kind` (`summary` or `tree`) at the top level. Older unversioned reports retain the same top-level `children` or `nodes` fields. The JSON version is independent of the binary cache. Reports preserve `include_hidden` from the scan. The value is `false` when dot-prefixed names were skipped and `null` for legacy or mixed scans. Other exclusions, permissions and grouping still apply. Summary rows expose `hidden` for individual names, with `null` for an aggregate.

Use **Export → Compressed JSON** or `space export . --format json-full --gzip -o tree.json.gz`. Both summaries and full trees support gzip. JSON files are streamed to a temporary file beside the destination and replaced after a successful write. The app captures the selected scan before opening the save dialog.

The macOS bundle declares a [Finder service](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/SysServices/Articles/providing.html) called **Open Folder in Space Scanner**. It accepts one local file URL, then shows the path in **Go to folder** for confirmation. Esc cancels the request.

The optional [Touch Bar](https://developer.apple.com/documentation/appkit/nstouchbar) controls offer **Choose a folder** and **Refresh disks**. Turn them on in Settings on a Mac with Touch Bar. They follow the same dialog checks as the menu item.

**Settings → Show Space Scanner in the menu bar** adds a [macOS menu item](https://developer.apple.com/documentation/appkit/nsstatusitem) while the app is running. It can show the window, open the folder picker or refresh disks. It is off by default and independent of launch at login.

On macOS, folder scans and pins use paths by default. **Settings → Remember access** saves one [security-scoped bookmark](https://developer.apple.com/documentation/security/accessing-files-from-the-macos-app-sandbox) with the read-only option in a private local file beside the preferences. **Open saved folder** starts a fresh scan and holds the scope until switching away, forgetting the bookmark or exiting. **Forget access** removes the file. A stale or unavailable bookmark requires a new selection. Existing system permissions still apply. This feature does not turn on App Sandbox or Full Disk Access.

**Folder access.** A new profile shows a short access notice. Dismiss it with **Got it** or revisit it under **Settings → Privacy**. You can decline a folder request. Results then exclude inaccessible items. Rescan after changing permissions.

**Privacy.** Space Scanner sends no telemetry. Reports and indexes can contain local paths and filenames. Check their contents before using Share or AirDrop.

**Cache behavior.** Explicit scans and queries with `--exclude` or a non-default `--small-file-threshold` bypass the default index for both reads and writes. To replace an index saved by an earlier version with custom options, run `space ls . --force` with default options.

The default renderer is **wgpu** (Metal on macOS). A lost surface is recreated in place. If wgpu cannot initialize or reports a fatal device error, the app tries a single OpenGL restart. A startup retry preserves the requested folder. A runtime restart drops the unsaved selection and stops queued deletions between items. Check any interrupted work. Set `SPACE_RENDERER=glow` to choose OpenGL manually. Folder navigation and view switches use short zoom/fade transitions.

Use `space cache ls` to see saved scans and `space cache rm PATH` to remove just that index. `space cache clear --all` removes saved index pairs in the configured cache directory. Scanned files stay in place.

Set `--cache-level 1` for fast compression or `--cache-level 9` for compact indexes. The default zstd level is 3. The same option is available in Settings.

### Benches

```bash
cargo bench -p space-core --features bench --bench scan -- --profile quick
cargo bench -p space-core --features bench --bench scan -- --profile normal
```


Right-click the copy button in folder details to copy a link, for example
`space-scanner://open?path=%2FUsers%2FShared`. The macOS bundle accepts
the scheme. You can also paste a link or local `file://` URL into Go to
folder (⌘L). A link pre-fills the folder dialog for confirmation. A plain
folder argument still opens directly.
### UI tips

- On macOS 13 or later, **Settings → Open at login** manages the signed app through [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice/mainapp). Approve the item in System Settings if macOS requests it. If macOS cannot find the service, the control opens Login Items for manual setup. Preferences files never register login items.
- **Check for updates** in Settings or About asks the [GitHub releases API](https://docs.github.com/en/rest/releases/releases#get-the-latest-release) for a stable version only when clicked. The check calls system curl with a fixed URL and user agent. It sends no scan data, downloads no installer and never runs an update.

- Click a map item to select it. Double-click a folder to open it. In Rings, click the center to go up.
- Use **↑ ↓** in the tree, **Enter** to open a folder and **⌘← / ⌘→** for history. **⌘Z** undoes a folder jump when you are outside a text field.
- In **Settings → Edit shortcuts**, select one of the four scan and file manager actions, press a key combination and choose **Save shortcuts**. Use **Restore shortcuts** to return to the defaults below. Keyboard assignments stay on this device. Press **?** to see the current bindings.
- **⌘⇧R** reveals the selection in the file manager. Use **⌥⌘R** to rescan the current folder or **⌘R** to rescan the whole tree. **F5** refreshes the drive list. After 10 seconds the app keeps the previous list and ignores late results. If an OS call is still pending, the next check can start when it returns.
- Right-click an item to add it to the basket. **Move to Trash** and **Delete permanently** have separate confirmation settings.
- Press **⌘K** (Ctrl+K) to find any command, or a file or folder of the current scan by name. **More** lists the same commands. Nothing in the palette deletes files. If you assigned this key to another action earlier, that action keeps it.
- Click the basket count to review the queued paths without starting removal. Paths are grouped by where they came from; open a group to sort it **By path** or **By size**, or take the whole group off the list.
- The confirmation shows the same groups. Tick **Delete permanently, skipping the Trash** there to change how the items are removed.
- **⌘A** selects every listed row, including rows outside the viewport. Drag across the Container map to select tiles. Press **Esc** to cancel a drag.
- **Filter → Add filtered rows to basket** uses the current list. Extension filters add only files. **Queue same extension here** uses the selected file’s own folder and the current filter.
- Toggle **On disk / Apparent** in the toolbar above the map. The allocated total counts separate files. [APFS clones](https://eclecticlight.co/2023/04/28/apfs-hard-links-symlinks-aliases-and-clone-files-a-summary/) may share data blocks, so deleting one copy may recover less space than its reported allocation.
- Container legend chips filter by extension
- **Settings → Export settings** creates a portable JSON v1 file for language, appearance, units and map options. **Import settings** validates a regular file up to 64 KiB and asks before applying it. Paths, search history, security options and login items stay local. **Reset defaults** clears folder and search history, restores confirmations and keeps the active scan, pins, exclusions and named filter presets.
- For larger labels and taller rows choose **Settings → Density → Large text**. **Font size** sets the body text to 13–18 points. Choose **Use density preset** to restore automatic sizing. **Chart palette** includes the [Bright and Medium-contrast schemes by Paul Tol](https://sronpersonalpages.nl/~pault/) for maps, list swatches and legends.
- **Insights → Duplicates** starts with matching names and sizes. **Check listed contents** reads the listed candidate groups locally and shows matching BLAKE3 hashes. You can cancel the check. Changed or unreadable files are skipped. No files are queued automatically. **Same folder only** groups files with equal logical length under the same parent, including renamed copies.
- The **Filter** menu shows the active count. **Esc** clears an active filter when no scan or dialog takes precedence.

## Crates

- `space-core` — scan, tree, cache (`CACHE_VERSION` bump on schema change)
- `space-clean` — junk cleaner (ppduster rules/scan/clean/safety) + `rules/*.yaml`
- `space-app` — egui UI (`space-scanner`)
- `space-cli` — `space` binary

### Removal checks

When a file is locked, Space Scanner skips the selected item that contains it.
The results list identifies the blocked path. Unlock it and review the selection
before trying again. The CLI preview for `space rm` runs the same check.
A lock acquired after the check can still interrupt removal.

The check covers [macOS immutable and append flags](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/chflags.2.html),
[Linux inode flags](https://man7.org/linux/man-pages/man2/ioctl_iflags.2.html),
[advisory flock locks](https://man7.org/linux/man-pages/man2/flock.2.html)
on Unix and [Windows delete sharing](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew).
Read-only permissions alone do not prevent removal.

### Junk cleaner (from ppduster)

Rules live in [`rules/`](rules/) — **1,539,637** total across `categories/`, `platforms/`, and `generated/`, including 600,000 disabled, report-only PyPI cache probes. See [`rules/README.md`](rules/README.md).

**Rule manager** (prefs overlay, does not edit YAML):
- App: **Rules** button → search / toggle rules & categories / Enable all / Reset
- Prefs file: `~/Library/Application Support/com.themoretheless.SpaceScanner/rule-prefs.json` (macOS)
- Junk scan respects effective on/off from prefs; only host-matching platforms run

```bash
cargo run -p space-cli --release -- rules status
cargo run -p space-cli --release -- rules list --all -q win-
cargo run -p space-cli --release -- rules list --all -q linux-
cargo run -p space-cli --release -- junk -c caches,logs
```

**`any` is not used.** Cross-OS apps are split into `macos` / `linux` / `windows` rules (paths filtered per OS). Re-split: `cargo run -p space-tools -- split`.

Expand from a local package-name list: `cargo run -p space-tools -- catalog names.txt catalog-wave 15000`.
OS seed packs are maintained directly in `rules/platforms/`.

In the app, use **Quick clean** for findings and **Rules** for preferences.

### MCP server

`cargo build -p space-mcp --release` builds `target/release/space-mcp`, a stdio MCP
server for disk/junk scans and rule inspection. It supports paginated results and
uses the same scanner and preferences as the app. See [MCP setup and tools](docs/MCP.md).
