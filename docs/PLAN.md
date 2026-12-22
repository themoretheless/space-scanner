# Space Scanner — Unified Plan

The next release plan appears first, followed by the UX specification, the original Top-200 checklist, and the feature backlog.

Companion reference docs:
- Performance benchmarks and measurements: [PERF.md](PERF.md)
- MCP server setup and tools: [MCP.md](MCP.md)
- Cleanup rules catalog and safety boundaries: [rules/README.md](../rules/README.md)

## Contents

- [0. Next release](#0-next-release)
- [1. Product & UX Plan](#1-product--ux-plan)
- [2. Top-200 Execution Roadmap (P0)](#2-top-200-execution-roadmap-p0)
- [3. Feature Backlog (F0001–F1125)](#3-feature-backlog-f0001f1125)

---

## 0. Next release

**Goal:** help users identify where disk space went, decide what can be cleared, and understand the outcome of each cleanup action.

**Baseline reviewed on 2026-11-18.** Commit `6778f86` contains Quick Clean category sorting and Downloads archive exclusion. The working tree adds cleanup engine and rule changes, Quick Clean changes, and five read-only CLI scenarios. The original checklist records 200 completed P0 items. The gates below apply to the next release candidate.

| Order | Deliverable | Acceptance |
| --- | --- | --- |
| 1 | Safe cleanup | On temporary fixtures, cover Trash and permanent deletion via their normal entry points. Verify that report-only findings, protected paths, and replaced paths are refused, overlapping selections are counted once, and partial failures remain visible. On macOS, verify Finder recovery for a trashed fixture and the separate permanent-delete confirmation. |
| 2 | Useful, read-only diagnostics | Exercise Docker volumes and the five new scenarios with fixtures or controlled command output. Check human-readable and JSON reports, missing tools and unreadable paths, sparse-image allocated vs apparent size, and clear treatment of worktrees, profiles, databases, and VM disks that require review. Verify that running a scenario leaves fixture contents intact. |
| 3 | Quick Clean and Folders acceptance | Launch the packaged macOS app and walk through scan → inspect → select → review → Trash → refresh. Check that switching tabs preserves checked items, that partial and historical scans are labelled, and that selected bytes and actual available capacity are shown separately. Use EN and RU, narrow and wide layouts, and keyboard navigation. |
| 4 | Release and performance checks | Require formatting, Clippy, and workspace tests on the existing macOS/Linux/Windows matrix. Launch the macOS artifact with its shipped rule pack, and exercise the full catalog separately. Compare release builds on the same fixtures for scan wall time, peak memory, and time to first Quick Clean results. Record machine, fixture, cold/warm conditions, and results against the baseline before signing off. |

**Verification status (2026-11-20, macOS `--locked`):** Restored `rules/categories/dev.yaml` and `Cargo.lock` (`rmcp-macros` kept at `3.1.2`, `libc` added for `space-clean`), added Finder Trash 32-item/per-item error fallback in `space-clean`, and excluded TCC-protected Apple daemon caches and `.app` bundles under `$HOME/.codex/computer-use`. Passed: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `./target/release/space-tools deduplicate` (`Duplicate rules: 0`), `./target/release/space rules status` (`1,534,387` rules / `513,309` macOS), `cargo test -p space-clean --release --locked` (58/58), `cargo test --workspace --exclude space-clean --locked` (55/55 active + 1 ignored `space-app` manual profile, 8/8 `space-cli`, 26/26 `space-core`, 2/2 `space-mcp`, 9/9 `space-tools`), all 6 read-only `space scenario` commands (`--json`), temporary-fixture Trash/recovery + `--permanent` deletion, `./target/release/space-tools dist --no-generated` (`SpaceScanner.app`), `scan_profile crates` (`median_ms=0.309`), and `present_scan_profile` (`median_ms=77.113`). Linux/Windows CI matrix and interactive GUI click-through remain separate acceptance checks.

### Release verification (2026-12-22)

[Source revision `9e9c390`](https://github.com/themoretheless/space-scanner/commit/9e9c390dc570da2fce9bf79cc707f009b3ccf8e4) passed [CI on all three platforms](https://github.com/themoretheless/space-scanner/actions/runs/51125427780). The [verification report](GOALS-2026-12-22.md) covers 146 newly completed items. All four release checks passed.

**2026-12-22 baseline verified.** The existing working tree passed formatting, Clippy with warnings denied, the core bench check, workspace build, 119 workspace tests, 65 release cleanup tests and the manual filter profile. Both release executables built. The ad-hoc signed `dist --no-generated` app passed `codesign --verify --deep --strict`.

| Gate | Verified | Still open |
| --- | --- | --- |
| 1. Safe cleanup · DONE | On 2026-12-22 fixture tests covered report-only and protected paths, symlink replacement, nested selections and partial Finder failures. CLI dry runs preserved a fixture. Finder restored it with the original SHA-256 before a separate permanent delete. The packaged app moved 2 MiB from Quick Clean and 4 MiB from Folders to Trash. Both files matched their originals on recovery. Cancelling the permanent dialog kept the 3 MiB Downloads fixture. Confirming it removed only that fixture. A later [rendered cleanup test](../crates/space-app/src/app/ui_smoke_tests/cleanup.rs#L51) also exercised cancellation, Finder recovery, permanent deletion and rescan. The [overlap test](../crates/space-app/src/app/ui_smoke_tests.rs#L950) verifies one total and a retained age guard for a file checked in all three sources. | None for the fixture gate. |
| 2. Read-only diagnostics · DONE | All six release CLI scenarios passed in text and JSON on 2026-12-22. All 26 fixture paths, modes and file hashes stayed intact. Checks covered controlled Docker output, missing Docker CLI, a sparse Colima disk (8,192 allocated / 16,777,216 apparent), worktrees, profiles and database preservation. All five filesystem scenarios [report incomplete traversal](../crates/space-cli/tests/cli_smoke.rs#L418), including an empty result. With 8,192 bytes inaccessible the Colima report now gives 4,096 readable bytes, one error and the affected path. | None for the fixture gate. |
| 3. Quick Clean and Folders · DONE | In an isolated EN profile at 1280 × 800, the basket combined 2 MiB from Quick Clean and 4 MiB from Folders. After Trash, both the tree and macOS accessibility output reported 4 items and 2 MiB. Quick Clean reported no findings. Finder restored both files and all five hashes matched. In RU at 760 × 560, arrows moved the selection, ⌘J changed tabs and Escape cancelled cleanup. Reopening showed both the saved scan and one denied path. Rescanning removed only the saved marker. The [disk header](GOALS-2026-12-22.md#quick-clean-volume-selection) waits for the home volume’s capacity. The [EN/RU regression](../crates/space-app/src/app/ui_smoke_tests.rs#L3944) covers updated announcements and retained skipped counts. | None for the EN/RU walkthrough. |
| 4. Release and performance · DONE | [CI for `9e9c390`](https://github.com/themoretheless/space-scanner/actions/runs/51125427780) passed formatting, Clippy, bench checks and tests on macOS (309 workspace and 69 release cleanup), Ubuntu (289 and 65) and Windows (281 and 61). The macOS artifact launched in EN and RU with its 50 rule files. The CLI loaded 10,230 packaged rules and 1,539,637 source rules (515,059 for macOS). In the [release comparison](PERF.md#published-source-2026-12-22) both Quick Clean lists arrived earlier in all 16 pairs. CLI scans took longer in 10 pairs and used about 4 MiB more memory. All 32 exported trees and four untimed item reports matched their respective references. [After the disk header fix](PERF.md#quick-clean-volume-selection-2026-12-22), Quick Clean kept its lead in all 16 warm pairs. CLI memory grew by about 3 MiB. | None for this gate. Results cover a disposable APFS image and a warm folder on a busy host. |

**Linux Clippy · DONE (2026-12-22).** Reproduced the original mode cast error on native arm64 Linux and the x86-64 Linux target. [Writable masks](../crates/space-clean/src/clean.rs#L1630) now use the platform mode type. Removed a redundant closure drop from the ring menu regression test without changing its assertions. Stable 1.98.1 workspace Clippy passed on Linux (Debian bookworm) and for `x86_64-pc-windows-gnu`. Linux x86-64 checks passed for core, clean and CLI. The initial macOS run passed all 65 cleanup tests. The Windows cross-check preceded the native CI run above.

**F0852, header direction · DONE.** [Layout and test coverage](GOALS-2026-12-22.md#workspace-header-direction-f0852) apply to the workspace header.

**F0847/F0849, localized results · DONE (2026-12-22).** [Synthetic small-file labels](../crates/space-app/src/i18n.rs#L370) use EN/RU plural rules in rows, maps and accessibility labels. Real file names and cache records stay unchanged. The Quick Clean header names the scope of each total, and the deletion status reports item size independently of free capacity.

**F0777, macOS panels · DONE (2026-12-22).** The synchronous folder picker aborted in winit during a nested event callback. [Open and Save](../crates/space-app/src/app/file_dialog.rs#L58) now use an asynchronous sheet attached to the active window. In an isolated QA bundle, ⌘O → Escape preserved the saved result. Reopening through More and choosing a different fixture scanned it successfully. The app exited normally.

**F0375, Bands · DONE (2026-12-22).** The [pointer regression test](../crates/space-app/src/app/ui_smoke_tests.rs#L3483) reproduced the current-folder panic before the fix. [Tree reveal](../crates/space-app/src/app/ui/usage.rs#L1803) now searches only the selected node’s parents. All 67 active app tests passed, including clicks on the current band, nested focus and expansion for descendant selections.

**F0879/F0887, exports · DONE (2026-12-22).** Moved the [JSON model and serializer](../crates/space-core/src/export/json.rs#L10) into one module. HTML and SVG use the common XML escaping function. The unchanged module dependency test reproduced the previous cycle and passed after the fix on macOS and Linux.

**F0026, checkpoint invalidation · DONE (2026-12-22).** Linux assigned identical change and modification timestamps to an empty directory and the same directory after a file was added. The unchanged regression failed 15 of 30 runs. [Fresh folder name checks](../crates/space-core/src/scan/checkpoint.rs#L84) passed 100 of 100 reruns. A macOS CLI scan interrupted with SIGTERM reused 10 listings and matched a fresh scan of 12,302 entries.

**F0122 · DONE (2026-12-22).** Explicit CLI scans now use the same cache policy as one-off queries. [Regression coverage](../crates/space-cli/tests/cli_smoke.rs#L569) checks that exclusions and non-default thresholds neither create an index nor overwrite existing files. Changing the thread count alone still allows caching.

After release acceptance, prioritize backlog items by observed user friction in scan coverage, cleanup review, and recovery. Reserved feature IDs carry no release commitments.

---

## 1. Product & UX Plan

The primary job is to answer **"what is taking up space, and what can I safely clear?"** alongside **"where did my disk space go folder by folder?"** Screens follow user jobs rather than the rendering engine.

### 1.1 User journey

1. **Quick clean**: present safe caches/logs, manual Downloads review items (installers and large non-archive entries), items needing review, and local Time Machine snapshots in a single uncluttered list with checkboxes.
2. **Folders (Disk usage)**: scan a chosen target (Home, a specific folder, or a disk) or open a saved result. Saved results are explicitly historical: opening one is immediate, and updating it is an explicit rescan.
3. **Explore & Select**: show the current folder, its children ranked by size, and a visual map of the same children. Keep location and search controls in a workspace sub-bar separate from global navigation. A single click selects an item and reveals its details; a second explicit action or double-click opens a folder. Selection does not imply removal.
4. **Basket / Review**: collect explicitly checked cleanup items, Downloads items, and manually queued files/folders in one persistent bottom Basket bar and review drawer. Switching between `Quick clean` and `Folders` preserves checked items without starting extra scans or preselecting risky items.
5. **Cleanup action**: default to Move to Trash and show the paths, item count, and checked bytes in the confirmation. Permanent deletion has a separate action and confirmation. Report actual successes and failures, and display checked bytes separately from volume capacity.
6. **Update & Snapshots**: refresh the affected folder, cleanup list, and disk capacity; remind the user that Finder's Trash must be emptied to release space. Local Time Machine snapshots stay behind their own permanent-removal confirmation.

### 1.2 Screen responsibilities

- **Quick clean (`Mode::Clean`)**: default streamlined workspace for freeing space. Groups safe caches (`JunkGroup::Safe`), installers and large non-archive Downloads entries (`downloads.rs`), optional review-needed junk (`JunkGroup::Review`), and local snapshots summary. Report-only findings cannot enter the removal selection. A rule classification is guidance, not a guarantee of safety; scanning and selecting remain separate actions.
- **Folders / Disk usage (`Mode::Explore`)**: size-ranked contents list paired with the visual map (Sunburst, Container treemap, Radial, Cascade). When no tree is loaded (or when picking a target), offers a streamlined scan target chooser (Home folder, specific folder, volumes, and individually actionable saved results). The inspector appears only when an item is selected: its primary action for folders is Open folder, Show in Finder verifies contents, and Add to Trash basket is a secondary choice. Avoid duplicating largest-child lists between inspector and contents.
- **Basket bar & review drawer**: shown at the bottom whenever at least one item is checked. Deduplicates overlapping paths before computing totals or trashing, lets users inspect and uncheck individual paths or clear all, and opens the Trash confirmation modal.
- **Secondary dialogs & `⋯` menu**: keeps Scan targets, Time Machine Snapshots, Rules manager, Settings, Appearance (Dark/Light skins), Keyboard shortcuts (`?`), and Language (`EN`/`RU`) accessible without crowding primary screens.

### 1.3 Responsive layout and input contract

- **Global navigation (`app_bar`)**: one `52 pt` row (`metrics::APP_BAR_H = 52.0`) with brand, the two primary mode tabs (`Quick clean` | `Folders`), and a `⋯` More menu (plus a compact status note on wide windows). Location, breadcrumbs, and search use a separate `48 pt` `sub_bar` in `Folders`. Scan progress uses its own bar.
- **Window width classes (`Density` in `crates/space-app/src/app/ui/mod.rs`)**:
  - **Wide (`>= 1180 pt`)**: size-ranked contents (`400 pt`) beside the map, and details in a right inspector panel only when an item is selected.
  - **Medium (`900–1180 pt`)**: contents (`320 pt`) beside the map, with details rendered as a drawer over the map.
  - **Narrow (`< 900 pt`)**: one workspace pane at a time (`List` | `Map` toggle in `sub_bar`), with details in a scrollable drawer.
- **Visual & control discipline**: Map style and size accounting (`On disk` / `Apparent`) sit in a compact toolbar above the map outside its interactive canvas. Segmented choices have no outer frame; only the active choice has a fill. Paths truncate cleanly with full-path tooltips; category counts sit on their own line when needed to avoid colliding with source labels. Shortcut lists scroll inside short windows so Close stays reachable. Nothing in the UI renders below `12 pt` (`type_scale::CAPTION = 12.0`, `TITLE = 18.0`, `DISPLAY = 22.0`), with `5 pt` corner radius (`metrics::RADIUS_CONTROL`) and `30 pt` control height (`metrics::CONTROL_H`). Shared widgets live in `widgets.rs`; tokens live in `theme::type_scale` and `theme::metrics`.
- **Shared selection semantics**: Across map wedges/tiles, contents list rows, and largest-file results: single click selects, double-click opens, and `⌘`-click toggles the Trash basket/review queue. Hover previews never overwrite the persistent selection or steal keyboard focus. Breadcrumbs shorten from the left; search reports its scope and match count and offers Clear.

### 1.4 States and disk-accounting language

- Explicitly distinguish a fresh scan, a saved historical result, a partial/cancelled scan, and inaccessible content. Errors remain visible with a recovery action.
- Scan progress is indeterminate unless measured against a prior index; never present that estimate as an exact percentage.
- For folder scans, disk usage outside the folder is expected—never attribute the difference from volume usage to snapshots. For whole-volume scans, unindexed space can reflect permissions, snapshots, or filesystem accounting; state these as possibilities.

### 1.5 Current implementation & remaining refinements

- **Implemented UI architecture (`crates/space-app/src/`)**: `app.rs` owns state, background workers, and shortcuts; `app/ui/{mod,shell,cleanup,usage,scan,dialogs,start_skins}.rs` draws the streamlined two-mode layout (`Quick clean` + `Folders`), persistent Basket bar and drawer, target chooser, Time Machine snapshot modal, rule manager, and EN/RU localization (`i18n.rs`, `i18n_ru.rs`, painter-drawn vector icons in `icons.rs`, safe Download discovery in `downloads.rs`, and rule findings in `junk_panel.rs`).
- **Completed UX & performance refinements**:
  1. Richer scan coverage and outcome presentation (clear summary of inaccessible/skipped roots after folder and volume scans).
  2. Keyboard selection in the tree and focus rings and widget labels for treemap tiles, radial bubbles, Cascade bands, the Sunburst hub and contents rows. Individual Sunburst wedges support Option-arrow navigation and AccessKit activation.
  3. macOS bulk metadata reader (`getattrlistbulk` in `crates/space-core/src/scan/reader.rs`) with a bulk-vs-`read_dir` parity test and warm-fixture wall-time measurements in [PERF.md](PERF.md); cold whole-disk IO was not measured.
  4. Map legibility and type. The Container treemap paints its top-level tile names in a second
     pass on a translucent plate, so nested children no longer hide every label. The type legend is
     only reserved when the map actually shows file types, and an extensionless file reads as
     "no extension" (RU: «без расширения»). Menu/tree arrows (`▾`/`▸`) and shortcut symbols
     (`⌥`/`⌫`) render through explicit font fallbacks (bundled Hack and Geist Mono, plus Apple
     Symbols on macOS) instead of tofu boxes.
  5. [Container layout](../crates/space-app/src/views/treemap.rs). Squarify preserves area across rows. Strip and Squarify stop emitting tiles at the remaining budget of 180 across nesting levels. Tests check proportions, overlap, stable ties and a budget ending mid-row.
  6. [Review screenshots](../scripts/README.md#single-frame-ui-review). A timed PNG capture uses the existing export writer and preserves the interactive window dimensions.

---

## 2. Top-200 Execution Roadmap (P0)

Status: `TODO` | `DONE`. Wave: `0–9` per release plan.

**Acceptance rule (all 200 items):** `Done when: User-visible or CLI: <Feature> works in release build.`

**Overall progress:** **200 / 200 DONE** (0 remaining). This is the original P0 milestone. See [current release verification](#release-verification-2026-12-22) for the F0375 regression test.

### 2.1 Wave summary

| Wave | DONE | TODO | Total |
|------|-----:|-----:|------:|
| Wave 0 | 17 | 0 | 17 |
| Wave 1 | 32 | 0 | 32 |
| Wave 2 | 8 | 0 | 8 |
| Wave 3 | 8 | 0 | 8 |
| Wave 4 | 24 | 0 | 24 |
| Wave 5 | 32 | 0 | 32 |
| Wave 6 | 16 | 0 | 16 |
| Wave 7 | 8 | 0 | 8 |
| Wave 8 | 23 | 0 | 23 |
| Wave 9 | 32 | 0 | 32 |
| **Total** | **200** | **0** | **200** |

### 2.2 Top-200 (`P0`) checklist

| ID | Wave | Category | Status | Feature |
|----|-----:|----------|--------|---------|
| `F0001` | 4 | Scan | DONE | parallel work-stealing walk |
| `F0002` | 4 | Scan | DONE | same-volume device filter |
| `F0003` | 4 | Scan | DONE | skip Spotlight |
| `F0004` | 4 | Scan | DONE | skip Trash |
| `F0005` | 4 | Scan | DONE | cancelable scan |
| `F0006` | 4 | Scan | DONE | progress files/bytes/path |
| `F0007` | 4 | Scan | DONE | hardlink inode dedup |
| `F0008` | 4 | Scan | DONE | apparent vs on-disk size |
| `F0111` | 4 | Cache | DONE | zstd+bincode cache |
| `F0112` | 4 | Cache | DONE | magic+version header |
| `F0113` | 4 | Cache | DONE | stale-by-mtime badge |
| `F0114` | 4 | Cache | DONE | async load/save |
| `F0115` | 4 | Cache | DONE | list recent |
| `F0116` | 4 | Cache | DONE | wipe one/all |
| `F0117` | 4 | Cache | DONE | TTL days |
| `F0118` | 4 | Cache | DONE | LRU eviction |
| `F0181` | 4 | Tree | DONE | NodeId stable |
| `F0182` | 4 | Tree | DONE | parent links |
| `F0183` | 4 | Tree | DONE | pre-sorted children |
| `F0184` | 4 | Tree | DONE | Arc sharing to UI |
| `F0185` | 4 | Tree | DONE | file_count rollup |
| `F0186` | 4 | Tree | DONE | allocated_size |
| `F0187` | 4 | Tree | DONE | apparent_size |
| `F0188` | 4 | Tree | DONE | path_string helper |
| `F0241` | 5 | Sunburst | DONE | 2-ring default |
| `F0242` | 5 | Sunburst | DONE | depth slider 1-4 |
| `F0243` | 5 | Sunburst | DONE | mesh geom cache |
| `F0244` | 5 | Sunburst | DONE | quantized size key |
| `F0245` | 5 | Sunburst | DONE | smooth tessellation |
| `F0246` | 5 | Sunburst | DONE | hover wedge stroke |
| `F0247` | 5 | Sunburst | DONE | tooltip on hover |
| `F0248` | 5 | Sunburst | DONE | center click up |
| `F0291` | 5 | Treemap | DONE | squarified layout |
| `F0292` | 5 | Treemap | DONE | strip layout option |
| `F0293` | 5 | Treemap | DONE | nest depth slider |
| `F0294` | 5 | Treemap | DONE | ext legend chips |
| `F0295` | 5 | Treemap | DONE | legend filter toggle |
| `F0296` | 5 | Treemap | DONE | hover highlight |
| `F0297` | 5 | Treemap | DONE | tile labels |
| `F0298` | 5 | Treemap | DONE | min px cull |
| `F0336` | 5 | Radial | DONE | focus center bubble |
| `F0337` | 5 | Radial | DONE | orbital children |
| `F0338` | 5 | Radial | DONE | size-proportional radius |
| `F0339` | 5 | Radial | DONE | max nodes LOD |
| `F0340` | 5 | Radial | DONE | orbit rings decor |
| `F0341` | 5 | Radial | DONE | hover hand cursor |
| `F0342` | 5 | Radial | DONE | double-click zoom |
| `F0343` | 5 | Radial | DONE | center double-click up |
| `F0371` | 5 | Cascade | DONE | icicle bands |
| `F0372` | 5 | Cascade | DONE | depth rows |
| `F0373` | 5 | Cascade | DONE | width-proportional size |
| `F0374` | 5 | Cascade | DONE | hover tip |
| `F0375` | 5 | Cascade | DONE | click select |
| `F0376` | 5 | Cascade | DONE | double-click zoom |
| `F0377` | 5 | Cascade | DONE | max depth control |
| `F0378` | 5 | Cascade | DONE | row height scale |
| `F0406` | 1 | Sidebar | DONE | volumes list |
| `F0407` | 1 | Sidebar | DONE | refresh volumes |
| `F0408` | 1 | Sidebar | DONE | filter box |
| `F0409` | 1 | Sidebar | DONE | children list capped |
| `F0410` | 1 | Sidebar | DONE | largest files list |
| `F0411` | 1 | Sidebar | DONE | hover sync highlight |
| `F0412` | 1 | Sidebar | DONE | scroll-to hover |
| `F0413` | 1 | Sidebar | DONE | info strip |
| `F0451` | 1 | Navigation | DONE | back history |
| `F0452` | 1 | Navigation | DONE | forward history |
| `F0453` | 1 | Navigation | DONE | up to parent |
| `F0454` | 1 | Navigation | DONE | breadcrumb bar |
| `F0455` | 1 | Navigation | DONE | click crumb |
| `F0456` | 1 | Navigation | DONE | copy path |
| `F0457` | 1 | Navigation | DONE | keyboard arrows |
| `F0458` | 1 | Navigation | DONE | Enter open |
| `F0501` | 2 | Filter | DONE | substring query |
| `F0502` | 2 | Filter | DONE | case-insensitive |
| `F0503` | 2 | Filter | DONE | debounce 150ms |
| `F0504` | 2 | Filter | DONE | regex toggle |
| `F0505` | 2 | Filter | DONE | ext chip multi |
| `F0506` | 2 | Filter | DONE | min size |
| `F0507` | 2 | Filter | DONE | max size |
| `F0508` | 2 | Filter | DONE | only dirs |
| `F0556` | 1 | HoverSelect | DONE | hover id action |
| `F0557` | 1 | HoverSelect | DONE | tooltip name/size/files |
| `F0558` | 1 | HoverSelect | DONE | sidebar row map ancestor |
| `F0559` | 1 | HoverSelect | DONE | hover underline |
| `F0560` | 1 | HoverSelect | DONE | sticky select on click |
| `F0561` | 1 | HoverSelect | DONE | hover≠select |
| `F0562` | 1 | HoverSelect | DONE | multi-select shift |
| `F0563` | 1 | HoverSelect | DONE | range select |
| `F0596` | 3 | ReviewTrash | DONE | right-click toggle review |
| `F0597` | 3 | ReviewTrash | DONE | review count badge |
| `F0598` | 3 | ReviewTrash | DONE | queue bytes sum |
| `F0599` | 3 | ReviewTrash | DONE | confirm delete modal |
| `F0600` | 3 | ReviewTrash | DONE | trash crate move |
| `F0601` | 3 | ReviewTrash | DONE | reveal in Trash |
| `F0602` | 3 | ReviewTrash | DONE | clear queue |
| `F0603` | 3 | ReviewTrash | DONE | export queue list |
| `F0646` | 6 | LargestDup | DONE | largest files async |
| `F0647` | 6 | LargestDup | DONE | largest folders |
| `F0648` | 6 | LargestDup | DONE | oldest large files |
| `F0649` | 6 | LargestDup | DONE | name+size duplicates |
| `F0650` | 6 | LargestDup | DONE | group by ext totals |
| `F0651` | 6 | LargestDup | DONE | export CSV top |
| `F0652` | 6 | LargestDup | DONE | limit N setting |
| `F0653` | 6 | LargestDup | DONE | bounded walk 8k |
| `F0691` | 8 | Volumes | DONE | fast list root and Volumes |
| `F0692` | 8 | Volumes | DONE | full sysinfo refresh |
| `F0693` | 8 | Volumes | DONE | dedupe APFS root+Data |
| `F0694` | 8 | Volumes | DONE | prefer Data mount |
| `F0695` | 8 | Volumes | DONE | skip Preboot/VM |
| `F0696` | 8 | Volumes | DONE | Home shortcut row |
| `F0697` | 8 | Volumes | DONE | used/total label |
| `F0698` | 8 | Volumes | DONE | refresh button |
| `F0731` | 7 | CLI | DONE | space scan |
| `F0732` | 7 | CLI | DONE | space ls |
| `F0733` | 7 | CLI | DONE | space du |
| `F0734` | 7 | CLI | DONE | space find |
| `F0735` | 7 | CLI | DONE | space largest |
| `F0736` | 7 | CLI | DONE | space export json |
| `F0737` | 7 | CLI | DONE | space export csv |
| `F0738` | 7 | CLI | DONE | space cache ls |
| `F0776` | 1 | Shortcuts | DONE | ? shortcuts sheet |
| `F0777` | 1 | Shortcuts | DONE | Cmd+O open |
| `F0778` | 1 | Shortcuts | DONE | Cmd+R rescan |
| `F0779` | 1 | Shortcuts | DONE | Cmd+, settings |
| `F0780` | 1 | Shortcuts | DONE | Cmd+F focus filter |
| `F0781` | 1 | Shortcuts | DONE | Cmd+L focus path |
| `F0782` | 1 | Shortcuts | DONE | Space Quick Look |
| `F0783` | 1 | Shortcuts | DONE | Delete review |
| `F0816` | 9 | A11y | DONE | accessible labels for controls |
| `F0817` | 9 | A11y | DONE | high contrast option |
| `F0818` | 9 | A11y | DONE | focus rings |
| `F0819` | 9 | A11y | DONE | keyboard-only |
| `F0820` | 9 | A11y | DONE | reduce motion |
| `F0821` | 9 | A11y | DONE | min contrast text |
| `F0822` | 9 | A11y | DONE | tooltip delay |
| `F0823` | 9 | A11y | DONE | hit target 24px |
| `F0846` | 9 | i18n | DONE | EN strings |
| `F0847` | 9 | i18n | DONE | RU strings |
| `F0848` | 9 | i18n | DONE | string table |
| `F0849` | 9 | i18n | DONE | plural rules |
| `F0850` | 9 | i18n | DONE | locale sizes Si/IEC |
| `F0851` | 9 | i18n | DONE | date format locale |
| `F0852` | 9 | i18n | DONE | bidirectional workspace header layout |
| `F0853` | 9 | i18n | DONE | language setting |
| `F0871` | 6 | Export | DONE | PNG screenshot view |
| `F0872` | 6 | Export | DONE | SVG sunburst export |
| `F0873` | 6 | Export | DONE | CSV children |
| `F0874` | 6 | Export | DONE | CSV largest |
| `F0875` | 6 | Export | DONE | JSON tree shallow |
| `F0876` | 6 | Export | DONE | JSON tree full |
| `F0877` | 6 | Export | DONE | clipboard TSV |
| `F0878` | 6 | Export | DONE | share sheet macOS |
| `F0906` | 0 | Settings | DONE | settings window |
| `F0907` | 0 | Settings | DONE | persist via json |
| `F0908` | 0 | Settings | DONE | size mode default |
| `F0909` | 0 | Settings | DONE | view default |
| `F0910` | 0 | Settings | DONE | small-file threshold |
| `F0911` | 0 | Settings | DONE | scan threads |
| `F0912` | 0 | Settings | DONE | cache TTL |
| `F0913` | 0 | Settings | DONE | exclude list editor |
| `F0946` | 0 | Perf | DONE | geom cache sunburst |
| `F0947` | 0 | Perf | DONE | geom cache treemap |
| `F0948` | 0 | Perf | DONE | no to_vec idle kids |
| `F0949` | 0 | Perf | DONE | sidebar row cache |
| `F0950` | 0 | Perf | DONE | quantize geom key |
| `F0951` | 0 | Perf | DONE | repaint 100/250ms |
| `F0952` | 0 | Perf | DONE | Arial font light |
| `F0953` | 0 | Perf | DONE | mesh Arc share |
| `F0991` | 9 | Robustness | DONE | panic hook /tmp log |
| `F0992` | 9 | Robustness | DONE | try_node guards |
| `F0993` | 9 | Robustness | DONE | channel try_recv |
| `F0994` | 9 | Robustness | DONE | busy flags |
| `F0995` | 9 | Robustness | DONE | confirm destructive |
| `F0996` | 9 | Robustness | DONE | offline volume |
| `F0997` | 9 | Robustness | DONE | ejected mid-scan |
| `F0998` | 9 | Robustness | DONE | corrupt cache recover |
| `F1031` | 8 | macOS | DONE | Reveal in Finder |
| `F1032` | 8 | macOS | DONE | Quick Look |
| `F1033` | 8 | macOS | DONE | open Terminal here |
| `F1034` | 8 | macOS | DONE | Dock name Space Scanner |
| `F1035` | 8 | macOS | DONE | .app bundle script |
| `F1036` | 8 | macOS | DONE | Info.plist |
| `F1037` | 8 | macOS | DONE | Retina capable |
| `F1038` | 8 | macOS | DONE | APFS Data prefer |
| `F1071` | 9 | Testing | DONE | unit tree path |
| `F1072` | 9 | Testing | DONE | unit filter match |
| `F1073` | 9 | Testing | DONE | unit volume dedupe |
| `F1074` | 9 | Testing | DONE | scan fixture tmp |
| `F1075` | 9 | Testing | DONE | bench quick profile |
| `F1076` | 9 | Testing | DONE | bench normal |
| `F1077` | 9 | Testing | DONE | cli smoke |
| `F1078` | 9 | Testing | DONE | ui smoke manual |
| `F1101` | 0 | Packaging | DONE | cargo run -p space-tools -- run-app |
| `F1102` | 8 | Packaging | DONE | dist SpaceScanner.app |
| `F1103` | 8 | Packaging | DONE | cargo release profile |
| `F1104` | 8 | Packaging | DONE | README run section |
| `F1105` | 8 | Packaging | DONE | LICENSE MIT |
| `F1106` | 8 | Packaging | DONE | gitignore target |
| `F1107` | 8 | Packaging | DONE | CI checks on macOS, Linux and Windows plus macOS app packaging |
| `F1108` | 8 | Packaging | DONE | version in about |

---

## 3. Feature Backlog (F0001–F1125)

IDs are stable across all 25 categories. `P0` entries mirror the original wave and status from Section 2. Contiguous `<Category> enhancement NNN` placeholder slots are grouped per `(Category, Priority)` range without omitting any IDs.

For P1 and P2, `DONE` indicates a verified implementation. A bare priority means the item is open or lacks sufficient evidence. Reserved ranges are excluded. See [release verification](#release-verification-2026-12-22) for current acceptance and regressions.

**2026-12-22 review.** All 272 named P1/P2 items are marked complete. [Evidence for the 146 additions](GOALS-2026-12-22.md#implementation-evidence) distinguishes implemented behavior from device and service checks. The 653 reserved slots have no acceptance criteria.

### 3.1 Scan

- `F0001` [P0 · W4 · DONE] parallel work-stealing walk
- `F0002` [P0 · W4 · DONE] same-volume device filter
- `F0003` [P0 · W4 · DONE] skip Spotlight
- `F0004` [P0 · W4 · DONE] skip Trash
- `F0005` [P0 · W4 · DONE] cancelable scan
- `F0006` [P0 · W4 · DONE] progress files/bytes/path
- `F0007` [P0 · W4 · DONE] hardlink inode dedup
- `F0008` [P0 · W4 · DONE] apparent vs on-disk size
- `F0009` [P1 · DONE] small-file rollup
- `F0010` [P1 · DONE] thread count setting
- `F0011` [P1 · DONE] scan pause/resume
- `F0012` [P1 · DONE] profile Quick/Full/Deep
- `F0013` [P1 · DONE] exclude path prefixes
- `F0014` [P1 · DONE] exclude globs
- `F0015` [P1 · DONE] cloud placeholder skip
- `F0016` [P1 · DONE] no-follow symlinks
- `F0017` [P1 · DONE] permission-denied nodes
- `F0018` [P1 · DONE] ETA from prior index
- `F0019` [P1 · DONE] expected items from cache
- `F0020` [P1 · DONE] NFC name normalize
- `F0021` [P2 · DONE] skip .git option
- `F0022` [P2 · DONE] skip node_modules option
- `F0023` [P2 · DONE] FSEvents-triggered rescan
- `F0024` [P2 · DONE] items/sec meter
- `F0025` [P2 · DONE] MB/s meter
- `F0026` [P2 · DONE] checkpoint resume
- `F0027` [P2 · DONE] depth-limited scan
- `F0028` [P2 · DONE] Home/Downloads shortcuts
- `F0029` [P2 · DONE] APFS clone note
- `F0030` [P2 · DONE] thermal throttle
- `F0031`–`F0110` [P2] Reserved Scan enhancement slots (001–080, 80 items)

### 3.2 Cache

- `F0111` [P0 · W4 · DONE] zstd+bincode cache
- `F0112` [P0 · W4 · DONE] magic+version header
- `F0113` [P0 · W4 · DONE] stale-by-mtime badge
- `F0114` [P0 · W4 · DONE] async load/save
- `F0115` [P0 · W4 · DONE] list recent
- `F0116` [P0 · W4 · DONE] wipe one/all
- `F0117` [P0 · W4 · DONE] TTL days
- `F0118` [P0 · W4 · DONE] LRU eviction
- `F0119` [P1 · DONE] atomic temp+rename
- `F0120` [P1 · DONE] cache dir open
- `F0121` [P1 · DONE] CLI cache ls/rm
- `F0122` [P1 · DONE] force rescan ignores cache
- `F0123` [P1 · DONE] corrupt auto-delete
- `F0124` [P1 · DONE] per-volume key
- `F0125` [P1 · DONE] show age+disk bytes
- `F0126` [P1 · DONE] pin entry
- `F0127` [P1 · DONE] offline open
- `F0128` [P1 · DONE] compress level
- `F0129` [P1 · DONE] autosave on quit
- `F0130` [P1 · DONE] schema fingerprint
- `F0131`–`F0180` [P2] Reserved Cache enhancement slots (001–050, 50 items)

### 3.3 Tree

- `F0181` [P0 · W4 · DONE] NodeId stable
- `F0182` [P0 · W4 · DONE] parent links
- `F0183` [P0 · W4 · DONE] pre-sorted children
- `F0184` [P0 · W4 · DONE] Arc sharing to UI
- `F0185` [P0 · W4 · DONE] file_count rollup
- `F0186` [P0 · W4 · DONE] allocated_size
- `F0187` [P0 · W4 · DONE] apparent_size
- `F0188` [P0 · W4 · DONE] path_string helper
- `F0189` [P1 · DONE] breadcrumb_names
- `F0190` [P1 · DONE] largest_files bounded
- `F0191` [P1 · DONE] try_node safe
- `F0192` [P1 · DONE] children borrowed slice
- `F0193` [P1 · DONE] mutate for rescan
- `F0194` [P1 · DONE] NFC normalize_unicode_names
- `F0195` [P1 · DONE] optional mtime field
- `F0196` [P1 · DONE] optional birthtime
- `F0197` [P1 · DONE] ext index side table
- `F0198` [P1 · DONE] dir vs file flag
- `F0199` [P1 · DONE] rollup small bucket node
- `F0200` [P1 · DONE] root_path stored
- `F0201`–`F0240` [P2] Reserved Tree enhancement slots (001–040, 40 items)

### 3.4 Sunburst

- `F0241` [P0 · W5 · DONE] 2-ring default
- `F0242` [P0 · W5 · DONE] depth slider 1-4
- `F0243` [P0 · W5 · DONE] mesh geom cache
- `F0244` [P0 · W5 · DONE] quantized size key
- `F0245` [P0 · W5 · DONE] smooth tessellation
- `F0246` [P0 · W5 · DONE] hover wedge stroke
- `F0247` [P0 · W5 · DONE] tooltip on hover
- `F0248` [P0 · W5 · DONE] center click up
- `F0249` [P1 · DONE] click zoom dir
- `F0250` [P1 · DONE] other wedge
- `F0251` [P1 · DONE] labels on large arcs
- `F0252` [P1 · DONE] color by ext
- `F0253` [P1 · DONE] color by dir hash
- `F0254` [P1 · DONE] color by age
- `F0255` [P1 · DONE] % of parent in tip
- `F0256` [P1 · DONE] keyboard ring nav
- `F0257` [P1 · DONE] LOD min sweep
- `F0258` [P1 · DONE] max arcs cap
- `F0259` [P1 · DONE] max top children
- `F0260` [P1 · DONE] selection overlay
- `F0261`–`F0290` [P2] Reserved Sunburst enhancement slots (001–030, 30 items)

### 3.5 Treemap

- `F0291` [P0 · W5 · DONE] squarified layout
- `F0292` [P0 · W5 · DONE] strip layout option
- `F0293` [P0 · W5 · DONE] nest depth slider
- `F0294` [P0 · W5 · DONE] ext legend chips
- `F0295` [P0 · W5 · DONE] legend filter toggle
- `F0296` [P0 · W5 · DONE] hover highlight
- `F0297` [P0 · W5 · DONE] tile labels
- `F0298` [P0 · W5 · DONE] min px cull
- `F0299` [P1 · DONE] max tiles cap
- `F0300` [P1 · DONE] color by ext
- `F0301` [P1 · DONE] dir muted option
- `F0302` [P1 · DONE] double-click zoom
- `F0303` [P1 · DONE] right-click review
- `F0304` [P1 · DONE] shared geom cache
- `F0305` [P1 · DONE] aspect ratio metric
- `F0306` [P1 · DONE] padding gaps
- `F0307` [P1 · DONE] animation fade
- `F0308` [P1 · DONE] empty filtered state
- `F0309` [P1 · DONE] nesting borders
- `F0310` [P1 · DONE] selection stroke
- `F0311`–`F0335` [P2] Reserved Treemap enhancement slots (001–025, 25 items)

### 3.6 Radial

- `F0336` [P0 · W5 · DONE] focus center bubble
- `F0337` [P0 · W5 · DONE] orbital children
- `F0338` [P0 · W5 · DONE] size-proportional radius
- `F0339` [P0 · W5 · DONE] max nodes LOD
- `F0340` [P0 · W5 · DONE] orbit rings decor
- `F0341` [P0 · W5 · DONE] hover hand cursor
- `F0342` [P0 · W5 · DONE] double-click zoom
- `F0343` [P0 · W5 · DONE] center double-click up
- `F0344` [P1 · DONE] labels under bubbles
- `F0345` [P1 · DONE] selection stroke
- `F0346` [P1 · DONE] review mark
- `F0347` [P1 · DONE] angle sort by size
- `F0348` [P1 · DONE] collision avoid simple
- `F0349` [P1 · DONE] zoom anim
- `F0350` [P1 · DONE] empty kids state
- `F0351`–`F0355` [P1] Reserved Radial enhancement slots (001–005, 5 items)
- `F0356`–`F0370` [P2] Reserved Radial enhancement slots (006–020, 15 items)

### 3.7 Cascade

- `F0371` [P0 · W5 · DONE] icicle bands
- `F0372` [P0 · W5 · DONE] depth rows
- `F0373` [P0 · W5 · DONE] width-proportional size
- `F0374` [P0 · W5 · DONE] hover tip
- `F0375` [P0 · W5 · DONE] click select
- `F0376` [P0 · W5 · DONE] double-click zoom
- `F0377` [P0 · W5 · DONE] max depth control
- `F0378` [P0 · W5 · DONE] row height scale
- `F0379` [P1 · DONE] label truncate
- `F0380` [P1 · DONE] muted sizes
- `F0381` [P1 · DONE] selection stroke
- `F0382` [P1 · DONE] layout children recursive
- `F0383` [P1 · DONE] take top 64
- `F0384` [P1 · DONE] min width cull
- `F0385`–`F0390` [P1] Reserved Cascade enhancement slots (001–006, 6 items)
- `F0391`–`F0405` [P2] Reserved Cascade enhancement slots (007–021, 15 items)

### 3.8 Sidebar

- `F0406` [P0 · W1 · DONE] volumes list
- `F0407` [P0 · W1 · DONE] refresh volumes
- `F0408` [P0 · W1 · DONE] filter box
- `F0409` [P0 · W1 · DONE] children list capped
- `F0410` [P0 · W1 · DONE] largest files list
- `F0411` [P0 · W1 · DONE] hover sync highlight
- `F0412` [P0 · W1 · DONE] reveal hovered map rows once, preserving selection and manual scrolling (pointer regression, 2026-12-22)
- `F0413` [P0 · W1 · DONE] info strip
- `F0414` [P1 · DONE] reveal button
- `F0415` [P1 · DONE] review queue summary
- `F0416` [P1 · DONE] density compact
- `F0417` [P1 · DONE] % of parent column
- `F0418` [P1 · DONE] mtime column
- `F0419` [P1 · DONE] ext column
- `F0420` [P1 · DONE] copy path button
- `F0421` [P1 · DONE] open Terminal
- `F0422` [P1 · DONE] Quick Look
- `F0423` [P1 · DONE] recent scans
- `F0424` [P1 · DONE] stale badge
- `F0425` [P1 · DONE] spinner busy
- `F0426`–`F0450` [P2] Reserved Sidebar enhancement slots (001–025, 25 items)

### 3.9 Navigation

- `F0451` [P0 · W1 · DONE] back history
- `F0452` [P0 · W1 · DONE] forward history
- `F0453` [P0 · W1 · DONE] up to parent
- `F0454` [P0 · W1 · DONE] breadcrumb bar
- `F0455` [P0 · W1 · DONE] click crumb
- `F0456` [P0 · W1 · DONE] copy path
- `F0457` [P0 · W1 · DONE] keyboard arrows
- `F0458` [P0 · W1 · DONE] Enter open
- `F0459` [P1 · DONE] Esc up
- `F0460` [P1 · DONE] Home root
- `F0461` [P1 · DONE] End largest child
- `F0462` [P1 · DONE] Cmd+[ back
- `F0463` [P1 · DONE] Cmd+] forward
- `F0464` [P1 · DONE] remember per volume
- `F0465` [P1 · DONE] deep link path
- `F0466` [P1 · DONE] jump to path paste
- `F0467` [P1 · DONE] zoom animation
- `F0468` [P1 · DONE] status focus name
- `F0469` [P1 · DONE] path in title
- `F0470` [P1 · DONE] select parent
- `F0471`–`F0500` [P2] Reserved Navigation enhancement slots (001–030, 30 items)

### 3.10 Filter

- `F0501` [P0 · W2 · DONE] substring query
- `F0502` [P0 · W2 · DONE] case-insensitive
- `F0503` [P0 · W2 · DONE] debounce 150ms
- `F0504` [P0 · W2 · DONE] regex toggle
- `F0505` [P0 · W2 · DONE] ext chip multi
- `F0506` [P0 · W2 · DONE] min size
- `F0507` [P0 · W2 · DONE] max size
- `F0508` [P0 · W2 · DONE] only dirs
- `F0509` [P1 · DONE] only files
- `F0510` [P1 · DONE] clear all
- `F0511` [P1 · DONE] active badge count
- `F0512` [P1 · DONE] jump next match
- `F0513` [P1 · DONE] jump prev match
- `F0514` [P1 · DONE] filter persists
- `F0515` [P1 · DONE] query history
- `F0516` [P1 · DONE] saved presets
- `F0517` [P1 · DONE] exclude matching
- `F0518` [P1 · DONE] invert filter
- `F0519` [P1 · DONE] size presets
- `F0520` [P1 · DONE] ext from legend
- `F0521`–`F0555` [P2] Reserved Filter enhancement slots (001–035, 35 items)

### 3.11 HoverSelect

- `F0556` [P0 · W1 · DONE] hover id action
- `F0557` [P0 · W1 · DONE] tooltip name/size/files
- `F0558` [P0 · W1 · DONE] sidebar row map ancestor
- `F0559` [P0 · W1 · DONE] hover underline
- `F0560` [P0 · W1 · DONE] sticky select on click
- `F0561` [P0 · W1 · DONE] hover≠select
- `F0562` [P0 · W1 · DONE] multi-select shift
- `F0563` [P0 · W1 · DONE] range select
- `F0564` [P1 · DONE] select all visible
- `F0565` [P1 · DONE] deselect
- `F0566` [P1 · DONE] marquee treemap
- `F0567` [P1 · DONE] keyboard move selection
- `F0568` [P1 · DONE] show path on hover
- `F0569` [P1 · DONE] % parent on hover
- `F0570` [P1 · DONE] open with default
- `F0571` [P1 · DONE] get info panel
- `F0572`–`F0575` [P1] Reserved HoverSelect enhancement slots (001–004, 4 items)
- `F0576`–`F0595` [P2] Reserved HoverSelect enhancement slots (005–024, 20 items)

### 3.12 ReviewTrash

- `F0596` [P0 · W3 · DONE] right-click toggle review
- `F0597` [P0 · W3 · DONE] review count badge
- `F0598` [P0 · W3 · DONE] queue bytes sum
- `F0599` [P0 · W3 · DONE] confirm delete modal
- `F0600` [P0 · W3 · DONE] trash crate move
- `F0601` [P0 · W3 · DONE] reveal last moved items in Finder by file reference (with F0608)
- `F0602` [P0 · W3 · DONE] clear queue
- `F0603` [P0 · W3 · DONE] export queue list
- `F0604` [P1 · DONE] add all filtered
- `F0605` [P1 · DONE] add similar ext
- `F0606` [P1 · DONE] add folder subtree
- `F0607` [P1 · DONE] safe delete details
- `F0608` [P1 · DONE] undo via Finder
- `F0609` [P1 · DONE] skip locked files
- `F0610` [P1 · DONE] partial failure report
- `F0611` [P1 · DONE] dry-run delete
- `F0612` [P1 · DONE] review sort by size
- `F0613` [P1 · DONE] review sort by path
- `F0614` [P1 · DONE] remove from queue
- `F0615` [P1 · DONE] select in view from queue
- `F0616`–`F0645` [P2] Reserved ReviewTrash enhancement slots (001–030, 30 items)

### 3.13 LargestDup

- `F0646` [P0 · W6 · DONE] largest files async
- `F0647` [P0 · W6 · DONE] largest folders
- `F0648` [P0 · W6 · DONE] oldest large files
- `F0649` [P0 · W6 · DONE] name+size duplicates
- `F0650` [P0 · W6 · DONE] group by ext totals
- `F0651` [P0 · W6 · DONE] export CSV top
- `F0652` [P0 · W6 · DONE] limit N setting
- `F0653` [P0 · W6 · DONE] bounded walk 8k
- `F0654` [P1 · DONE] reload on focus
- `F0655` [P1 · DONE] empty state
- `F0656` [P1 · DONE] open item
- `F0657` [P1 · DONE] add to review
- `F0658` [P1 · DONE] dedupe soft link warn
- `F0659` [P1 · DONE] opt-in local BLAKE3 comparison for duplicate candidates
- `F0660` [P1 · DONE] size histogram
- `F0661` [P1 · DONE] ext pie list
- `F0662` [P1 · DONE] consumers table
- `F0663` [P1 · DONE] refresh button
- `F0664` [P1 · DONE] min size gate
- `F0665` [P1 · DONE] same-folder dups only
- `F0666`–`F0690` [P2] Reserved LargestDup enhancement slots (001–025, 25 items)

### 3.14 Volumes

- `F0691` [P0 · W8 · DONE] fast list root and Volumes
- `F0692` [P0 · W8 · DONE] full sysinfo refresh
- `F0693` [P0 · W8 · DONE] dedupe APFS root+Data
- `F0694` [P0 · W8 · DONE] prefer Data mount
- `F0695` [P0 · W8 · DONE] skip Preboot/VM
- `F0696` [P0 · W8 · DONE] Home shortcut row
- `F0697` [P0 · W8 · DONE] used/total label
- `F0698` [P0 · W8 · DONE] refresh button
- `F0699` [P1 · DONE] eject warn
- `F0700` [P1 · DONE] offline grey
- `F0701` [P1 · DONE] external badge
- `F0702` [P1 · DONE] network badge
- `F0703` [P1 · DONE] free space bar
- `F0704` [P1 · DONE] click to scan
- `F0705` [P1 · DONE] last scanned age
- `F0706` [P1 · DONE] capacity sort
- `F0707` [P1 · DONE] name sort
- `F0708` [P1 · DONE] hide system synthetics
- `F0709` [P1 · DONE] boot volume mark
- `F0710` [P1 · DONE] volumes loading spinner
- `F0711`–`F0730` [P2] Reserved Volumes enhancement slots (001–020, 20 items)

### 3.15 CLI

- `F0731` [P0 · W7 · DONE] space scan
- `F0732` [P0 · W7 · DONE] space ls
- `F0733` [P0 · W7 · DONE] space du
- `F0734` [P0 · W7 · DONE] space find
- `F0735` [P0 · W7 · DONE] space largest
- `F0736` [P0 · W7 · DONE] space export json
- `F0737` [P0 · W7 · DONE] space export csv
- `F0738` [P0 · W7 · DONE] space cache ls
- `F0739` [P1 · DONE] space cache rm
- `F0740` [P1 · DONE] progress TTY
- `F0741` [P1 · DONE] --profile quick
- `F0742` [P1 · DONE] --profile full
- `F0743` [P1 · DONE] --json
- `F0744` [P1 · DONE] --apparent
- `F0745` [P1 · DONE] --on-disk
- `F0746` [P1 · DONE] --depth
- `F0747` [P1 · DONE] --threads
- `F0748` [P1 · DONE] exit codes
- `F0749` [P1 · DONE] man-like --help
- `F0750` [P1 · DONE] color TTY
- `F0751`–`F0775` [P2] Reserved CLI enhancement slots (001–025, 25 items)

### 3.16 Shortcuts

- `F0776` [P0 · W1 · DONE] ? shortcuts sheet
- `F0777` [P0 · W1 · DONE] Cmd+O open
- `F0778` [P0 · W1 · DONE] Cmd+R rescan
- `F0779` [P0 · W1 · DONE] Cmd+, settings
- `F0780` [P0 · W1 · DONE] Cmd+F focus filter
- `F0781` [P0 · W1 · DONE] Cmd+L focus path
- `F0782` [P0 · W1 · DONE] Space Quick Look
- `F0783` [P0 · W1 · DONE] Delete review
- `F0784` [P1 · DONE] Cmd+Backspace trash
- `F0785` [P1 · DONE] Cmd+1..4 views
- `F0786` [P1 · DONE] Cmd+Z undo nav
- `F0787` [P1 · DONE] Cmd+Shift+C copy path
- `F0788` [P1 · DONE] Cmd+Shift+R reveal
- `F0789` [P1 · DONE] F5 refresh vols
- `F0790` [P1 · DONE] / focus filter
- `F0791` [P1 · DONE] Esc clear
- `F0792` [P1 · DONE] Tab cycle panels
- `F0793` [P1 · DONE] Shift+Tab reverse
- `F0794` [P1 · DONE] arrow nav view
- `F0795` [P1 · DONE] enter zoom
- `F0796`–`F0815` [P2] Reserved Shortcuts enhancement slots (001–020, 20 items)

### 3.17 A11y

- `F0816` [P0 · W9 · DONE] accessible labels for controls
- `F0817` [P0 · W9 · DONE] high contrast option
- `F0818` [P0 · W9 · DONE] focus rings
- `F0819` [P0 · W9 · DONE] keyboard-only
- `F0820` [P0 · W9 · DONE] reduce motion
- `F0821` [P0 · W9 · DONE] min contrast text
- `F0822` [P0 · W9 · DONE] tooltip delay
- `F0823` [P0 · W9 · DONE] hit target 24px
- `F0824` [P1 · DONE] full path and size in accessible item labels
- `F0825` [P1 · DONE] announce selection
- `F0826` [P1 · DONE] announce scan done
- `F0827` [P1 · DONE] large text density
- `F0828` [P1 · DONE] colorblind palettes
- `F0829` [P1 · DONE] no color-only state
- `F0830` [P1 · DONE] aria-like egui ids
- `F0831`–`F0835` [P1] Reserved A11y enhancement slots (001–005, 5 items)
- `F0836`–`F0845` [P2] Reserved A11y enhancement slots (006–015, 10 items)

### 3.18 i18n

- `F0846` [P0 · W9 · DONE] EN strings
- `F0847` [P0 · W9 · DONE] RU strings
- `F0848` [P0 · W9 · DONE] string table
- `F0849` [P0 · W9 · DONE] plural rules
- `F0850` [P0 · W9 · DONE] locale sizes Si/IEC
- `F0851` [P0 · W9 · DONE] date format locale
- `F0852` [P0 · W9 · DONE] bidirectional workspace header layout
- `F0853` [P0 · W9 · DONE] language setting
- `F0854` [P1 · DONE] fallback EN
- `F0855` [P1 · DONE] scan status localized
- `F0856`–`F0865` [P1] Reserved i18n enhancement slots (001–010, 10 items)
- `F0866`–`F0870` [P2] Reserved i18n enhancement slots (011–015, 5 items)

### 3.19 Export

- `F0871` [P0 · W6 · DONE] PNG screenshot view
- `F0872` [P0 · W6 · DONE] SVG sunburst export
- `F0873` [P0 · W6 · DONE] CSV children
- `F0874` [P0 · W6 · DONE] CSV largest
- `F0875` [P0 · W6 · DONE] JSON tree shallow
- `F0876` [P0 · W6 · DONE] JSON tree full
- `F0877` [P0 · W6 · DONE] clipboard TSV of selected rows (verified with F0882)
- `F0878` [P0 · W6 · DONE] share sheet macOS
- `F0879` [P1 · DONE] report HTML
- `F0880` [P1 · DONE] copy an email summary without file names or paths
- `F0881` [P1 · DONE] AirDrop file
- `F0882` [P1 · DONE] export selection only
- `F0883` [P1 · DONE] export review queue
- `F0884` [P1 · DONE] include hidden meta
- `F0885` [P1 · DONE] pretty JSON
- `F0886` [P1 · DONE] gzip JSON
- `F0887` [P1 · DONE] schema version in export
- `F0888`–`F0890` [P1] Reserved Export enhancement slots (001–003, 3 items)
- `F0891`–`F0905` [P2] Reserved Export enhancement slots (004–018, 15 items)

### 3.20 Settings

- `F0906` [P0 · W0 · DONE] settings window
- `F0907` [P0 · W0 · DONE] persist via json
- `F0908` [P0 · W0 · DONE] size mode default
- `F0909` [P0 · W0 · DONE] view default
- `F0910` [P0 · W0 · DONE] small-file threshold
- `F0911` [P0 · W0 · DONE] scan threads
- `F0912` [P0 · W0 · DONE] cache TTL
- `F0913` [P0 · W0 · DONE] exclude list editor
- `F0914` [P1 · DONE] skiplist editor
- `F0915` [P1 · DONE] color mode
- `F0916` [P1 · DONE] density
- `F0917` [P1 · DONE] font size
- `F0918` [P1 · DONE] macOS login item controls and settings fallback. Ad-hoc builds returned NotFound. Registration and sign-in launch remain unverified.
- `F0919` [P1 · DONE] opt-in check for newer stable releases
- `F0920` [P1 · DONE] telemetry off
- `F0921` [P1 · DONE] reset defaults
- `F0922` [P1 · DONE] import settings
- `F0923` [P1 · DONE] export settings
- `F0924` [P1 · DONE] keybinding editor
- `F0925` [P1 · DONE] feature flags struct
- `F0926`–`F0945` [P2] Reserved Settings enhancement slots (001–020, 20 items)

### 3.21 Perf

- `F0946` [P0 · W0 · DONE] geom cache sunburst
- `F0947` [P0 · W0 · DONE] geom cache treemap
- `F0948` [P0 · W0 · DONE] no to_vec idle kids
- `F0949` [P0 · W0 · DONE] sidebar row cache
- `F0950` [P0 · W0 · DONE] quantize geom key
- `F0951` [P0 · W0 · DONE] repaint 100/250ms
- `F0952` [P0 · W0 · DONE] Arial font light
- `F0953` [P0 · W0 · DONE] mesh Arc share
- `F0954` [P1 · DONE] largest walk bound
- `F0955` [P1 · DONE] cap sidebar 120
- `F0956` [P1 · DONE] cap arcs 160
- `F0957` [P1 · DONE] cap tiles 180
- `F0958` [P1 · DONE] pre-sorted children
- `F0959` [P1 · DONE] Arc SpaceTree
- `F0960` [P1 · DONE] string-less hits
- `F0961` [P1 · DONE] batch mesh tris
- `F0962` [P1 · DONE] avoid per-frame format
- `F0963` [P1 · DONE] filter hash key
- `F0964` [P1 · DONE] airbug benches
- `F0965` [P1 · DONE] docs PERF.md
- `F0966`–`F0990` [P2] Reserved Perf enhancement slots (001–025, 25 items)

### 3.22 Robustness

- `F0991` [P0 · W9 · DONE] panic hook /tmp log
- `F0992` [P0 · W9 · DONE] try_node guards
- `F0993` [P0 · W9 · DONE] channel try_recv
- `F0994` [P0 · W9 · DONE] busy flags
- `F0995` [P0 · W9 · DONE] confirm destructive
- `F0996` [P0 · W9 · DONE] offline volume
- `F0997` [P0 · W9 · DONE] ejected mid-scan
- `F0998` [P0 · W9 · DONE] corrupt cache recover
- `F0999` [P1 · DONE] UTF-8 lossy paths
- `F1000` [P1 · DONE] window size remember
- `F1001` [P1 · DONE] crash on GPU recover
- `F1002` [P1 · DONE] error toast
- `F1003` [P1 · DONE] status error color
- `F1004` [P1 · DONE] retry button
- `F1005` [P1 · DONE] cancel everywhere
- `F1006` [P1 · DONE] timeout volumes list
- `F1007` [P1 · DONE] empty tree state
- `F1008` [P1 · DONE] permission copy first-run
- `F1009` [P1 · DONE] jetsam-safe fonts
- `F1010` [P1 · DONE] no unbounded Vec grow
- `F1011`–`F1030` [P2] Reserved Robustness enhancement slots (001–020, 20 items)

### 3.23 macOS

- `F1031` [P0 · W8 · DONE] Reveal in Finder
- `F1032` [P0 · W8 · DONE] Quick Look
- `F1033` [P0 · W8 · DONE] open Terminal here
- `F1034` [P0 · W8 · DONE] Dock name Space Scanner
- `F1035` [P0 · W8 · DONE] .app bundle script
- `F1036` [P0 · W8 · DONE] Info.plist
- `F1037` [P0 · W8 · DONE] Retina capable
- `F1038` [P0 · W8 · DONE] APFS Data prefer
- `F1039` [P1 · DONE] Trash integration
- `F1040` [P1 · DONE] bookmark-free paths
- `F1041` [P1 · DONE] security-scoped later
- `F1042` [P1 · DONE] local signature and notarization readiness checks
- `F1043` [P1 · DONE] Sparkle-less version
- `F1044` [P1 · DONE] optional menu bar actions for Show, Choose Folder and Refresh Disks
- `F1045` [P1 · DONE] macOS Services handler for one local folder
- `F1046` [P1 · DONE] drag folder onto app
- `F1047` [P1 · DONE] local Handoff prototype for screen identifiers only, without advertising or device transfer
- `F1048` [P1 · DONE] AppKit dispatch for folder and refresh actions, tested without physical Touch Bar hardware
- `F1049` [P1 · DONE] stage manager size
- `F1050` [P1 · DONE] fullscreen support
- `F1051`–`F1070` [P2] Reserved macOS enhancement slots (001–020, 20 items)

### 3.24 Testing

- `F1071` [P0 · W9 · DONE] unit tree path
- `F1072` [P0 · W9 · DONE] unit filter match
- `F1073` [P0 · W9 · DONE] unit volume dedupe
- `F1074` [P0 · W9 · DONE] scan fixture tmp
- `F1075` [P0 · W9 · DONE] bench quick profile
- `F1076` [P0 · W9 · DONE] bench normal
- `F1077` [P0 · W9 · DONE] cli smoke
- `F1078` [P0 · W9 · DONE] ui smoke manual
- `F1079` [P1 · DONE] cache roundtrip
- `F1080` [P1 · DONE] NFC roundtrip
- `F1081` [P1 · DONE] geom key stable
- `F1082` [P1 · DONE] review toggle
- `F1083` [P1 · DONE] format_bytes
- `F1084` [P1 · DONE] largest bounded
- `F1085` [P1 · DONE] dedupe volumes test
- `F1086` [P1 · DONE] skiplist unit
- `F1087` [P1 · DONE] size mode unit
- `F1088` [P1 · DONE] export csv unit
- `F1089` [P1 · DONE] settings serde
- `F1090` [P1 · DONE] roadmap DONE checks
- `F1091`–`F1100` [P2] Reserved Testing enhancement slots (001–010, 10 items)

### 3.25 Packaging

- `F1101` [P0 · W0 · DONE] cargo run -p space-tools -- run-app
- `F1102` [P0 · W8 · DONE] dist SpaceScanner.app
- `F1103` [P0 · W8 · DONE] cargo release profile
- `F1104` [P0 · W8 · DONE] README run section
- `F1105` [P0 · W8 · DONE] LICENSE MIT
- `F1106` [P0 · W8 · DONE] gitignore target
- `F1107` [P0 · W8 · DONE] CI checks on macOS, Linux and Windows plus macOS app packaging
- `F1108` [P0 · W8 · DONE] version in about
- `F1109` [P1 · DONE] build and verify a local macOS disk image
- `F1110` [P1 · DONE] generate a Homebrew Cask draft with the disk image checksum
- `F1111` [P1 · DONE] generate an unsigned Sparkle appcast draft
- `F1112` [P1 · DONE] codesign script
- `F1113` [P1 · DONE] notarize script
- `F1114` [P1 · DONE] application icon with ten Finder size and scale variants
- `F1115` [P1 · DONE] screenshots folder
- `F1116`–`F1120` [P1] Reserved Packaging enhancement slots (001–005, 5 items)
- `F1121`–`F1125` [P2] Reserved Packaging enhancement slots (006–010, 5 items)

---

**Total: 1,125 features (472 named + 653 reserved slots) across 25 categories.**
