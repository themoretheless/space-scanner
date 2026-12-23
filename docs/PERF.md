# Scan performance

## September 2026 optimization

The scan now assigns directory IDs before enqueueing work. Records store a parent
ID instead of a copied full path, and tree construction no longer hashes paths or
reconstructs missing ancestors. Sorting directory records by ID preserves the
parent-before-child order required for bottom-up totals.

On macOS the worker cap is eight; caps of four and sixteen were slower on the
measured fixture. Other platforms retain the previous cap. Small files no longer
allocate full child paths or normalize names that aggregation discards.
ASCII display names bypass Unicode normalization. File and byte counters are
published in batches of 256, with the remainder published at directory completion.
Hardlink deduplication and metadata reads remain unchanged.

## Local measurements

Release build, macOS, warm temporary SSD fixtures, airbug-bench quick profile
(8 observations per case). These are local wall-time medians; background load and
CPU frequency are uncontrolled. They do not predict cold whole-disk scan times.

| Case | Before | After | Time reduction |
|---|---:|---:|---:|
| 512 files | 1.95 ms | 1.52 ms | 22% |
| 4096 files | 7.71 ms | 6.69 ms | 13% |
| 4096 files, read totals | 8.71 ms | 6.05 ms | 30% |
| Rescan 256 of 4096 files | 0.698 ms | 0.559 ms | 20% |

A separate comparison scanned the same existing 65,536-file tree, alternating
before/after process order. Each process discarded one warmup and measured 11
scans. Baseline medians were 61.75 and 60.58 ms; optimized medians were 53.34 and
48.65 ms (14–20% less time in the paired runs). Both versions returned exactly
65,536 files, 4,194,304 apparent bytes, 268,435,456 allocated bytes, 2,081 nodes,
and zero errors. These aggregate checks do not establish equivalence for every
filesystem feature; the regression tests cover the cases listed below.

The 4096-file fixture still produces 529 nodes. Regression tests check exact file
counts, apparent and allocated totals, parent links, decomposed Unicode directory
names, empty directories, symlink cycles, exclusions, hardlinks, and subtree rescans.

## Reproduce

```bash
cargo bench -p space-core --features bench --bench scan -- --profile quick
# Larger fixture (created once and reused):
cargo bench -p space-core --features bench --bench scan -- \
  --filter tree_65536 --samples 5 --sample-ms 1 --warmup-ms 1
# Compare release binaries against the same existing directory:
cargo run -p space-core --release --example scan_profile -- /path/to/directory
```

**Completed on macOS.** The scanner now uses [bulk metadata reads](../crates/space-core/src/scan/reader.rs) by default.
The `bulk_and_read_dir_produce_identical_trees` test checks parity with the portable reader.
See the [warm fixture comparison](#darwin-getattrlistbulk-vs-stdfsread_dir).
Cold whole-disk and network filesystem timings remain unverified.

## Junk-rule scan optimization

Compiled glob sets are shared within each scan (bounded to 256 pattern lists per
cache), including the grouped project-output path. Invalid patterns still fail
even when their root is absent. Path-template environment substitutions are
prepared once per scan phase. Template expansion no longer performs an unused
existence check before the scanner's own root check.

A release fixture with 10,000 absent application roots, shared include/exclude
patterns, and five repeated scans went from a median **224.19 ms to 14.87 ms**
(about **15.1x**). Both versions scanned all 10,000 rules and returned zero findings.
This measures catalog overhead for missing applications, not whole-disk IO.

```bash
cargo run -p space-clean --release --example scan_profile
```

Regression tests also cover existing log/temp files, exclusions, duplicate
findings, invalid patterns on missing roots, project-output grouping, and
conservative migration of overrides for removed duplicate rules.

## Catalog reload and rule panel

`RulePack::load_many_shared` shares an immutable catalog using `Arc`. Each reload
hashes all source file contents, including file identities and order. A same-length
edit with an unchanged modification timestamp invalidates the cache; additions,
removals and malformed replacements are covered by regression tests. Concurrent
loads are serialized, and a catalog changed during parsing is not cached.

With 933,179 rules, initial parse plus fingerprint verification took 9.33–11.41 s;
a verified reload took 216–293 ms in two local release runs. Both handles share
the same catalog allocation. This cache is in-process and is not persisted.

The rule panel loads the initial catalog on a background thread. It caches its
summary and visible page until preferences, filters, page size or the catalog
change. It constructs only 200 display rows initially rather than all 312,880
host-platform matches. Building that page took 11.94 ms in the release fixture.
Tests cover cache reuse, changed toggles/search/page size and catalog replacement.

```bash
cargo run -p space-clean --release --example load_profile
cargo test -p space-app --release rules_panel::tests
```

## Real-tree and existing-file checks

On the existing `airbug` checkout, the original and optimized disk scanners each
ran one warmup plus 11 measured scans. Median wall time was **62.05 → 42.50 ms**
(32% less). Both reported 12,122 files, 1,572,326,280 apparent bytes,
1,543,188,480 allocated bytes, 5,947 nodes and zero errors. This is a warm real
project tree, not a cold whole-volume measurement.

Junk scanning now resolves its home-directory safety boundary once per process,
consistent with the existing process-lifetime protected-path indexes. A fixture
of 5,000 existing log files went from **44.61 → 32.01 ms** (28% less), with 5,000
findings totaling exactly 35,000 bytes in both runs. Home/root/protected-ancestor
regression tests still apply.

Rule search now normalizes query/tag filters once per listing and reuses a text
buffer instead of allocating joined/lowercased text for every rule. On the real
catalog, five-sample medians changed from **129.48 → 51.09 ms** for `cache`
(311,757 matches), and **129.07 → 50.44 ms** for a missing term (zero matches).
Tests cover ASCII case handling, Unicode, cross-field spaces, normalized tags,
preference filters, and zero-size pages.

```bash
cargo run -p space-clean --release --example present_scan_profile
cargo run -p space-clean --release --example load_profile
```

## Persistent catalog and repeated traversal reuse

The shared loader now persists an enriched binary catalog in the application
cache directory. Its key includes source paths, full YAML content hashes, and
parser/tag-enrichment source versions. The payload has a checksum; missing,
truncated, incompatible or corrupt caches fall back to YAML and are replaced
atomically. Cache IO failures do not prevent loading rules. Source fingerprints
are rechecked before publishing the shared cache. The existing in-process cache
continues to work.

Two consecutive release processes on the 933,179-rule catalog measured **11.19 s**
for YAML loading plus cache creation and **1.12 s** for loading the persisted
catalog, including source verification. In-process verified reloads took
219–226 ms. This is a local warm-filesystem comparison, not a cold-disk guarantee.
The initial YAML parse is still required after source or parser changes.

Ordinary rules with identical traversal conditions and normalized roots now reuse
an earlier traversal within the scan (up to 256 cached keys). IDs, labels and tags
may differ; filtering by preferences still occurs before scanning, and effective
age overrides remain part of the key. Risk, category, report-only status, matching
patterns, depth and deletion mode remain distinct. This does not combine walks
whose matching conditions differ. First-rule attribution and matched-rule counts
are preserved without accumulating duplicate findings.

A fixture with 12 distinct rule IDs/tags and 5,000 log files measured **347.68 ms**
for separate traversals versus **28.34 ms** with reuse (five-sample medians after a
warmup). Full serialized findings matched; both yielded 5,000 files / 35,000 bytes,
and all 12 rules matched. This measures repeated identical predicates, not a
12x improvement for every scan.

```bash
# Run in two separate processes to compare cache creation and reuse:
cargo run -p space-clean --release --example load_profile
cargo run -p space-clean --release --example load_profile
cargo run -p space-clean --release --example repeated_scan_profile
```

## Progress delivery and search text assembly

Junk scan progress is now throttled inside the scanner before cloning snapshots,
with initial/final delivery forced, including empty scans. Scans without a progress
subscriber bypass snapshot creation and clock checks. The app forwards these
already throttled updates directly. Intermediate delivery is limited to once per
50 ms; scan counters continue to update normally.

Search text assembly now appends fields directly to its reusable buffer instead
of invoking formatting machinery. Field separators, ASCII case conversion and
cross-field substring matching are unchanged; no additional index is retained.
Two paired release runs (second pair in reversed order) measured:

| Case | Before medians | After medians |
|---|---:|---:|
| Search `cache` | 34.91 / 35.62 ms | 27.09 / 27.67 ms |
| Search missing term | 34.06 / 34.68 ms | 25.99 / 26.08 ms |
| 10,000 absent roots, no progress subscriber | 15.33 / 14.00 ms | 13.68 / 13.37 ms |

Search returned the same 311,757 / zero matches. The missing-root scan returned
zero findings and processed all 10,000 rules. These are warm local microbenchmarks;
the smaller missing-root improvement varied between 4% and 11%.

## Tree queries and UI work (September 30, 2026)

Largest-file queries now select the requested prefix before sorting it. The
comparator includes discovery order, preserving the previous stable ordering
when names and sizes tie. The bounded depth-first walk uses an explicit stack;
tests include a 30,000-level tree. Child sorting reuses its existing allocation,
and path assembly copies borrowed names directly into the final string.

Paired local release runs, alternating before/after order, with 11 samples after
warmup on trees in memory:

| Operation | Before | After |
|---|---:|---:|
| Largest 50 of 24,999 files, apparent size | 929–936 µs | 155–157 µs |
| Largest 50 of 24,999 files, allocated size | 913–922 µs | 157 µs |
| Construct a path with 128 components | 3.27–3.29 µs | 0.69–0.70 µs |

Reference comparisons check exact node IDs, stable ties, both size modes and
visit budgets. Selection retains each candidate's discovery index, increasing
temporary storage compared with the previous vector of node IDs. These timings
measure queries after scanning, not disk traversal.

The app now starts one largest-file task per request instead of repeating it on
every frame while a result is pending. A generation number rejects responses from
older trees even when their focus node IDs match. Request state is separate from
rendering. Tests cover repeated frames, empty results, rescan replacement,
out-of-order completion and failed thread creation retries.

The file strip caches its rows by immutable tree identity, folder, size mode,
filter and limit. A weak reference avoids retaining an old tree and invalidates
the cache on `Arc::make_mut` edits. With 50,000 direct files and a 100-row limit,
uncached calculation took 550 µs versus 15 ns for unchanged cache access (31 local
release samples). A cache miss still computes the list; this is not a first-load
speedup. Tests cover filter changes, empty lists, modes, limits and tree edits.

```bash
cargo run -p space-core --release --example tree_profile
cargo test -p space-app --release --locked largest_files::tests
# Historical command for the retired file-strip benchmark
# cargo test -p space-app --release folder_files_profile -- --ignored --nocapture
```

## Catalog statistics and facets

Statistics use one pass without constructing display rows or a temporary list of
host rules. Category, tag, kind and risk lists share one aggregation function,
borrow keys from the catalog, and evaluate preferences once per rule. Owned names
are created only for the final rows.

Local release medians on the 933,179-rule catalog, five samples after warmup,
with output formatting included equally:

| Operation | Default preferences, before → after | Overrides, before → after |
|---|---:|---:|
| Statistics | 172.05 → 82.03 ms | 325.57 → 93.89 ms |
| Tags | 136.23 → 73.81 ms | 262.43 → 80.11 ms |
| Categories | 13.03 → 7.75 ms | 23.59 → 18.31 ms |

All ten output hashes matched across versions. Kind/risk timings were broadly
unchanged; the default kind list took about 0.9 ms longer. Tests cover platform
filtering, row order/counts, preference precedence and untagged rules.

```bash
cargo run -p space-clean --release --example manager_profile
```

## Large junk reports

Report aggregates are prepared once when a scan completes. A separate selection
bitmap maintains count and byte totals on checkbox changes. Read-only findings
cannot enter the selection, and selection totals handle saturation and subsequent
deselection. The single category scroller renders only finding rows intersecting
its viewport; checkbox IDs remain stable while scrolling.

Headless egui release measurements, 900×700 viewport, one expanded category,
20 frames after warmup (report construction excluded):

| Findings | Before, mean per frame | After, mean per frame |
|---|---:|---:|
| 1,000 | 1.537 ms | 0.02868 ms |
| 20,000 | 54.301 ms | 0.02757 ms |

This measures egui frame construction without GPU rendering. Cached selected-byte
totals no longer clone findings; the old 20,000-item calculation took 1.804 ms per
call. Tests click a checkbox, scroll to the final finding, verify selection
survives scrolling, and cover report replacement and report-only safety.

```bash
cargo test -p space-app --release junk_panel::tests
# Historical command for the retired timing harness
# cargo test -p space-app --release benchmark_large_junk_panel -- --ignored --nocapture
```

## ASCII filtering and scan result ownership

ASCII filename/query matching now compares borrowed byte windows without building
lowercase strings for every node. Non-ASCII input retains Unicode lowercase
matching. Tests compare both paths against the previous substring semantics and
check that kind, size and extension filters retain their behavior.

Local release medians, 50,000 synthetic filenames, 11 samples after warmup:

| Query | Matches | Before | After |
|---|---:|---:|---:|
| `FILE` | 50,000 | 2.570 ms | 0.519 ms |
| `missing` | 0 | 3.851 ms | 0.791 ms |

This measures filename filtering in memory. Unicode queries keep their previous
allocation cost. The sidebar also stops copying its row vector every frame and
avoids a redundant ancestor walk and expansion-set clone during hover updates.
Tests cover visible peers, focus ancestors and collapse when hover ends.

Ordinary and grouped junk traversals share a result accumulator, which owns
findings, skipped roots and matched rule IDs and constructs the final report.
The mixed-traversal regression checks findings, totals and final progress. All
eight existing Clippy warnings were resolved; strict workspace Clippy now passes.

```bash
cargo test -p space-app --release filter_query_profile -- --ignored --nocapture
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
```


## Darwin getattrlistbulk vs std::fs::read_dir

Measured with `cargo bench -p space-core --features bench --bench scan --offline -- --profile normal`
(30 observations per case on a shared 65,536-file temporary tree fixture).

### Environment

- OS / Arch: `Darwin 27.3.0 arm64`
- Compiler: `rustc 1.102.0-nightly (ac8310ba6 2026-11-09)`

### Phase Profile (`tree_4096`)

```text
items=529 files=4096 size=16.0 MiB wall=6.310958ms (649030 files/s)
per-file≈2µs  nodes=529
```

### Results (`--profile normal`)

| Case | Median (ns) | Median (ms) | Observations | Notes |
|---|---:|---:|---:|---|
| `space_scan/scan/tree_512` | 5,284,333.5 | 5.28 | 30 | `ScanOptions::default()` (`getattrlistbulk`) |
| `space_scan/scan/tree_4096` | 12,104,583.5 | 12.10 | 30 | `ScanOptions::default()` (`getattrlistbulk`) |
| `space_scan/scan/tree_65536` | 54,115,146.0 | 54.12 | 30 | `ScanOptions::default()` (`getattrlistbulk`) |
| `space_scan/scan/tree_65536_read_dir` | 111,353,958.5 | 111.35 | 30 | `ScanOptions { force_read_dir: true, .. }` |
| `space_scan/scan/sums_4096` | 10,239,187.5 | 10.24 | 30 | In-memory bottom-up rollup + sort |
| `space_scan/rescan/subtree_256_of_4096` | 5,836,354.5 | 5.84 | 30 | Incremental subtree rescan |

### Comparison

On the 65,536-file fixture, Darwin `getattrlistbulk` (`54.12 ms` median) is **2.06× faster**
(`51.4%` lower wall-clock latency) than `std::fs::read_dir` (`111.35 ms` median).

## Scan, Cache & UI Architecture Optimization Pass

### Architecture & Refactoring (DAG, SOLID, DRY)

The measurements below describe the v6-era implementation. [Current cache format](../crates/space-core/src/cache.rs) v8 checks a fingerprint of the serialized field order and types before decompression. It adds per-directory permission flags and keeps the original filesystem bytes alongside normalized display names. The loader also accepts v7 snapshots, which have only aggregate error counts and skipped paths.

- **`crates/space-core/src/scan/` DAG split**: decomposed `scan.rs` into an acyclic submodule graph (`mod` -> `{reader, builder, rescan}` -> `dag`) verified by Kahn's topological sort in `crates/space-core/tests/dag_architecture.rs`.
- **Lock-free LIFO work-stealing**: worker threads push discovered subdirectories onto thread-local `crossbeam_deque::Worker` LIFO queues, steal half-batches via `Injector::steal_batch_and_pop` and peer `Stealer`s, use `crossbeam_utils::Backoff` + `thread::park_timeout`, and resolve hardlink deduplication deterministically via `resolve_hardlink_dag`.
- **Cache v6 (`crates/space-core/src/cache.rs`)**: upgraded to `CACHE_VERSION = 6` with lossless encoded OS path keys, streaming `blake3` payload checksums (`HashingWriter` / `HashingReader`) + atomic `TmpFileGuard` writes, 60-second `last_accessed_unix` touch throttling, and shared `evict_lru_keeping` / `evict_to_budget` helpers.
- **`space-cli` & benchmark DRY**: unified duplicate event-drain loops behind `ScanHandle::wait` and `ScanHandle::wait_with`.
- **UI & `space-app` caches / SOLID split**: split `app.rs` into `app/{caches,workers,actions}.rs`, added O(1) versioned `AppCaches` (`BasketCache`, `ReviewSetCache`, `ContentsListingCache`), eliminated per-frame `symlink_metadata` calls on cached Quick Clean findings, added `ViewFilter.query_lower` caching and `GeomCache::{Radial,Cascade}`, shared `views::truncate`, O(Q+depth) `review` ancestor checks, and virtualized `contents_list` with `ScrollArea::show_rows`.

### Scan Throughput Results (`--profile normal`)

Measured with `cargo bench -p space-core --features bench --bench scan --offline -- --profile normal` (30 observations per case):

- Phase profile (`tree_4096`): `items=529 files=4096 size=16.0 MiB wall=5.607458ms (730456 files/s)`.

| Benchmark | Median (ns) | Median (ms) | Samples |
|---|---:|---:|---:|
| `space_scan/scan/tree_512` | 6,527,156.25 | 6.53 | 30 |
| `space_scan/scan/tree_4096` | 7,915,541.50 | 7.92 | 30 |
| `space_scan/scan/tree_65536` | 32,620,937.00 | 32.62 | 30 |
| `space_scan/scan/tree_65536_read_dir` | 69,398,271.00 | 69.40 | 30 |
| `space_scan/scan/sums_4096` | 11,895,729.00 | 11.90 | 30 |
| `space_scan/rescan/subtree_256_of_4096` | 8,934,572.75 | 8.93 | 30 |

## Container map layout (2026-12-12)

Apple M4 Max, macOS, rustc 1.102.0-nightly (e25a27c33), rustc -O,
emath 0.31.1. Times are microseconds of thread CPU per layout (median
and p95), excluding tree access, painting and cache hits. The host was
busy with other builds. These measurements do not predict frame latency.

| Layout | Children | Before median / p95 | After median / p95 |
| --- | ---: | ---: | ---: |
| Squarify | 180 | 23.19 / 27.54 | 2.76 / 2.77 |
| Squarify | 10,000 | 1274.27 / 1527.89 | 195.66 / 253.53 |
| Strip | 180 | 2.32 / 3.50 | 2.31 / 3.41 |
| Strip | 10,000 | 190.21 / 248.23 | 173.31 / 174.11 |

The microbenchmark used a 900 × 600 rectangle at the origin, IDs
0..n and weights (371 × id) % 997 + 1. The baseline called the layout
functions from e2598e3 with prepared ID and weight slices. The new version
zipped the slices into a fresh vector inside the timed loop and called
layout with a budget of 180. Both returned vectors went through black_box.
Each batch ran floor(90000 / n) calls measured with CLOCK_THREAD_CPUTIME_ID.
Discard the first four batches and sort the next 31 (indices 15 and 29).
Strip results overlap across runs. Squarify also corrects area proportions,
so its old coordinates are unsuitable as a reference. Run
`cargo test -p space-app --locked views::treemap` for area, overlap,
stable ordering and partial-row checks.

## Rule loading and tree queries (2026-12-12)

The keyword index maps the first word of each phrase, including simple
plurals, to possible tags. The matcher borrows words from one ASCII-lowercased
buffer per rule. The v4 encoder borrows the parsed pack before publication.
The encoder moves inferred tag vectors aside, restores them even on an encoding
error, and reserves the exact byte count for one output buffer. Publication
still checks source fingerprints and uses an atomic rename. The cache key
includes the parser and enrichment sources, so this update rebuilds older
caches once.

Duplicate detection borrows names and starts a member list on the second
occurrence. Extension queries borrow suffixes and preserve ASCII-only folding.
File, folder and search rankings share one iterative walk. Visits include
the starting node for largest files and start with its children for the other
queries. Discovery rank preserves stable ties. These three rankings retain
at most `max(8192, 2 * limit)` candidates at a time. If the limit covers the
visit budget or the whole tree, a stable sort of IDs avoids storing ranks.

### Matched release measurements

Apple M4 Max, arm64 macOS, four Rayon workers for the catalog, Cargo release
with thin LTO and one codegen unit. Five before/after process pairs alternated
order against the sources at `e2598e3`. Process CPU sums thread time. Wall
time varied with system load. The table gives observations per version after
one warmup for tree queries and tag inference. Fresh catalog creation and
disk-cache reads each started a new process. The filesystem cache stayed
warm. With five observations the nearest-rank p95 is the maximum.

| Workload | n | CPU p50 before → after (ms) | CPU p95 before → after (ms) | CPU p50 change | Wall p50 before → after (ms) |
|---|---:|---:|---:|---:|---:|
| Full catalog, create application cache | 5 | 29 753 → 34 787 | 35 001 → 37 968 | +16.9% | 68 701 → 58 955 |
| Full catalog, persisted cache in a new process | 5 | 2 437 → 2 308 | 3 422 → 3 134 | −5.3% | 12 767 → 14 278 |
| Infer tags for 58,916 loaded rules | 25 | 334.2 → 126.6 | 430.4 → 161.1 | −62.1% | 2 826 → 1 111 |
| Encode and atomically write 58,916 rules | 25 | 124.3 → 63.58 | 175.5 → 80.28 | −48.8% | 649.3 → 499.8 |
| Duplicate groups, 100k visits | 25 | 33.97 → 22.49 | 45.10 → 28.99 | −33.8% | 253.0 → 204.1 |
| Extension totals, 150k visit budget | 25 | 33.81 → 20.55 | 39.02 → 24.64 | −39.2% | 266.4 → 181.2 |
| Five tree queries together | 25 | 72.73 → 40.53 | 84.32 → 55.39 | −44.3% | 589.8 → 429.0 |
| Top 50 with no search filter | 25 | 52.55 → 2.945 | 77.53 → 5.625 | −94.4% | 555.0 → 5.817 |
| Top 50 matching `iTeM` | 25 | 59.60 → 22.39 | 76.26 → 25.73 | −62.4% | 508.9 → 205.0 |
| Top 50 matching JPG, LOG or PNG | 25 | 35.35 → 14.87 | 40.73 → 19.89 | −57.9% | 291.5 → 178.1 |
| Five queries on a 13,034-node build snapshot | 35 | 2.553 → 1.941 | 3.391 → 3.413 | −24.0% | 2.566 → 1.942 |

First-load CPU time fell in two of five pairs and elapsed time fell in three.
High system load and overlapping CPU quartiles make the end-to-end time
inconclusive. On-disk reloads also showed mixed time results.
Peak process RSS fell in all five first-load pairs, with medians of
**6 275 → 4 062 MiB**.
All 1,539,637 rules (2,003 YAML files) hashed identically across versions after
loading and reloading. With one fixed source key, `cmp` verified all 941,042,417
bytes of the full v4 cache. The regular release `load_profile` produced an
identical checksum and payload after the 32-byte key. A second run and
`space --threads 4 rules status` reused that file without rewriting it.
The shared reload in the same process returned the same `Arc`.
Across 24 writes of the 58,916-rule sample, peak RSS dropped
from 265.14 to 194.16 MiB. A trial that grew the buffer during serialization
reached 968.69 MiB and was discarded.

In a separate diagnostic, four additional release pairs sampled
`proc_pid_rusage` at the boundaries of each phase. The full first load retired fewer
instructions in all four pairs. The median fell from 447.1 to 348.5 billion
(−22.0%). Parsing and enrichment accounted for most of this reduction.
Encoding and publishing used 31.9 → 11.3 billion instructions. The median CPU
time in these instrumented runs was 31.55 → 25.72 s. The main series above
excludes these four pairs. The smaller catalog sample included every file in
`categories` and `platforms` plus every 32nd sorted generated YAML file,
starting with the first.

The generated tree has 120,000 files in 234 directories, mixed-case and Unicode
names, and repeating keys for 10% of file positions. The combined query calls
use a limit of 50, 8,000 visits each for files and folders, 100,000 for old files
and duplicates, and 150,000 for types. Timing excludes tree creation, disk scans,
UI row copying and painting. An independent counting allocator observed
**189 232 → 824** allocation or reallocation calls for duplicate groups
and **112 531 → 18** for types.
The unbounded search returned the same ordered IDs with the same allocation
counts. An absent literal initially took 13.3% more median CPU on the generated
tree and 39.9% more on the snapshot. In 12 dedicated pairs per tree, the
changes were −2.9% and +3.0%, with overlapping quartiles. These results apply
to in-memory queries and warm filesystem reads.

### Local checks

`tree_profile` includes a flat 120,000-file smoke fixture and reports elapsed
microseconds. The paired results above used the hierarchical fixture and a
frozen `json-full` export. For a fresh catalog run, use a temporary home for the
built example and run it twice with the same home.

```sh
cargo test --locked -p space-core --lib tree::tests
cargo test --locked -p space-clean --release --lib -- rules::tests tags::tests
cargo run --locked -p space-core --release --example tree_profile
cargo build --locked -p space-clean --release --example load_profile
profile_home="$(mktemp -d)"
HOME="$profile_home" SPACE_RULES_DIR="$PWD/rules" RAYON_NUM_THREADS=4 target/release/examples/load_profile
HOME="$profile_home" SPACE_RULES_DIR="$PWD/rules" RAYON_NUM_THREADS=4 target/release/examples/load_profile
```

## Persisted catalog load: borrowed decode and parallel phases (2026-12-15)

Every CLI command that reads the junk catalog paid roughly three seconds of
persisted-load time on the full 1,539,637-rule catalog: the 941 MB v4 cache was
decoded sequentially, materialising every rule string, then hashed in one
thread, then indexed in one thread. Three changes move that work off the
serial path without changing the on-disk format:

1. **Borrowed cache view + parallel materialisation.** `BorrowedCatalog` /
   `BorrowedRule` borrow all strings from the payload slice with
   `#[serde(borrow)]`, so the sequential pass allocates only per-rule pointer
   vectors. `BorrowedCatalog::into_pack` then turns the borrowed rows into owned
   `Rule`s with Rayon. The v4 bytes are consumed exactly as before; the cache
   key still includes `rules.rs`, so the first run after the update rebuilds
   the cache once.
2. **Parallel payload digest.** The BLAKE3 checksum of the nearly 1 GB payload
   uses `Hasher::update_rayon` (the workspace `blake3` dependency enables its
   `rayon` feature; `Cargo.lock` gains only the `rayon-core` edge). Small
   digests stay serial inside BLAKE3.
3. **Chunk-parallel `RuleIndex::build`.** Rules are tallied in ordered chunks
   with borrowed keys (about 17.8 M tag occurrences); the per-chunk maps are
   merged afterwards, and the host index keeps its original order.

Before/after phase timings for one persisted cache hit (same 941 MB cache,
warm page cache, release build, local macOS; a phase-timing build was used for
both rows, then removed). The machine was busy with other builds all session
(load average 115–217); wall times are noisy, so CPU time is listed where it
was instrumented. CPU columns are process CPU summed over threads, not wall.

| Phase | Before wall (ms) | After wall (ms) | After CPU (ms) |
| --- | ---: | ---: | ---: |
| read payload | 99 | 105 | 105 |
| BLAKE3 digest | 733 | 115–155 | 550–565 |
| bincode decode | 1,852 | 430–548 | 385–422 |
| materialise `Rule`s | 100 | 319–403 | 1,502–1,549 |
| cache total | 2,784 | 1,012–1,154 | 2,543–2,642 |
| `RuleIndex::build` (≈ initial − cache − stamps) | ≈ 450 | 77–178 | 299–407 |
| `load_many_shared` initial | 3,296 | 1,190–1,407 | — |

The sequential decode drops about 4×; the materialisation, digest and index
work now run across threads. Total CPU is roughly unchanged (decoding freed
from serial string allocation, materialisation pays for the same
allocations); the wall-time win is the serial→parallel shift. A clean build
without instrumentation measured `initial_ms` 1,478 on its best warm run
(other runs hit load spikes).

End-to-end CLI medians on the same catalog (`space <command>`, warm cache,
4 runs after the change vs 5 before, load average 115–217):

| Command | Before wall (ms) | After wall (ms) | After CPU (ms) |
| --- | ---: | ---: | ---: |
| `rules status` | 2,572 | 3,431 (min 3,214) | 2,871 |
| `categories` | 7,358 | 2,547 (min 2,457) | 2,868 |
| `tags` | 4,555 | 3,072 (min 2,215) | 3,085 |
| `kinds` | 4,631 | 1,462 (min 1,148) | 2,976 |

The CLI wall spread is dominated by machine load; earlier baseline
`/usr/bin/time -p` runs for `rules status` measured 2.0–2.1 s user + 0.6 s sys,
and the after runs measure 2.8–2.9 s total CPU, so CPU cost is comparable and
the win is wall-clock parallelism. Peak RSS stays at about 3.9 GiB for these
commands: borrowed views, the 941 MB payload and the owned pack are alive
together during materialisation. Sharing tag strings (about 17.8 M `tags`
entries and 15.9 M `inferred_tags` entries, a few hundred distinct names) would
cut both materialisation CPU and peak memory; that requires changing rule tag
ownership and is left as a separate change.

```bash
cargo run --locked -p space-clean --release --example load_profile
cargo test --locked -p space-clean --release --lib -- rules::tests tags::tests
# Compare per-command time and CPU:
/usr/bin/time -p ./target/release/space rules status
```

## Matched release fixtures (2026-12-22)

Apple M4 Max, 128 GiB, macOS 27.3 (26C60). The baseline includes the
pre-existing local changes on e2598e3. The first candidate includes the
release acceptance fixes. Both used the same locked release profile and
shipped rules. Each cell is a median of eight observations with the range
in parentheses. Order alternated by pair. A loss means the candidate's
measurement was higher than its paired baseline.

Each pair used separate mounts of the same local APFS image with fresh
writable shadows. The first run measured a newly mounted filesystem and
the second ran immediately on the same mount. The host page cache was
not flushed. This tests cold filesystem metadata and warm reuse on the
fixture. It cannot establish cold physical disk, network or cloud speed.
Host load was high (one-minute average 90–178).

| Measurement | Phase | Baseline | First candidate | Losses / 8 |
|---|---|---:|---:|---:|
| Scan ms | Remount | 971.18 (936–1000) | 961.42 (949–984) | 4 |
| Scan ms | Warm | 72.05 (67–76) | 71.76 (70–74) | 3 |
| Scan RSS MiB | Remount | 5.688 (5.67–5.70) | 5.625 (5.59–5.64) | 0 |
| Scan RSS MiB | Warm | 5.711 (5.69–5.78) | 5.656 (5.58–5.67) | 0 |
| Quick Clean first ms | Remount | 154.98 (137–250) | 155.69 (138–263) | 5 |
| Quick Clean first ms | Warm | 166.06 (153–175) | 177.13 (155–184) | 5 |
| Quick Clean both ms | Remount | 368.86 (353–384) | 379.42 (339–429) | 5 |
| Quick Clean both ms | Warm | 326.02 (315–336) | 340.11 (327–353) | 7 |
| App RSS MiB | Remount | 178.57 (176–182) | 179.99 (177–181) | 7 |
| App RSS MiB | Warm | 141.08 (140–144) | 142.82 (141–144) | 6 |

Scan timing includes process launch, traversal, index writes and exit.
Peak process RSS comes from wait4. Each untimed full export produced the
same canonical tree digest after sorting siblings and removing numeric
IDs. All 32 runs had 32,992 file paths, 689 nodes, 64 hardlinks deduplicated,
1,286,864,896 apparent bytes, 213,385,216 allocated bytes and zero errors.

An identical local probe in both GUI binaries measured main entry to the
first completed egui update containing either result, then both. This
excludes compositor presentation. All 32 launches used the same test home
and returned 512 findings (2,097,152 bytes) and eight Downloads entries
(9,830,400 bytes). Scan RSS was slightly lower. Scan timing was mixed.
Quick Clean was slower in most pairs, particularly on warm starts. These
results do not support a speedup claim.

## Final working tree (2026-12-22)

These two series cover the feature build later committed as `84dbc99`.
The [published source](#published-source-2026-12-22) section covers the later
accessibility and command reader fixes.

**Quick Clean delivered both lists earlier in 31 of 32 pairs across two series.**
The first series had 16 wins in 16 pairs. In the
[repeat after the platform checks](#replication-after-platform-checks) it was 15 of 16. The time to
the first list varied in both directions. The CLI used more memory in every
pair and took longer in 20 of 32 pairs.

The first series compares the original working tree and the completed feature set.
Both used the same locked nightly release profile (Rust 1.102.0-nightly,
`e25a27c33`) on the M4 Max above. Each block alternated build order and used
a separate shadow of the same APFS image per application and build. The
GUI probes requested an inactive, background window. No compilation ran
alongside the measurements. One-minute host load ranged from 414 to 507,
so timing is specific to this busy host. No observation was trimmed.

Each cell shows the median and range for eight launches. Paired change is
the median of the eight candidate-minus-baseline differences in the units
of that row. Losses count pairs with a higher value. “First list” means
the first completed egui update with data from either worker. “Both lists”
requires results from both workers. These timings end before compositor
presentation. They come from temporary instrumented builds. The distributed
application contains no timing hook.

| Metric | Phase | Baseline | Candidate | Paired change | Losses / 8 |
| --- | --- | ---: | ---: | ---: | ---: |
| Scan ms | Remount | 966.19 (905.48–1032.90) | 978.23 (944.47–1539.86) | +34.50 | 5 |
| Scan ms | Warm | 82.92 (72.24–87.40) | 86.19 (79.84–117.61) | +5.90 | 6 |
| Scan RSS MiB | Remount | 5.688 (5.547–5.734) | 8.953 (8.906–9.031) | +3.258 | 8 |
| Scan RSS MiB | Warm | 5.688 (5.641–5.750) | 8.984 (8.906–9.047) | +3.289 | 8 |
| First list ms | Remount | 304.16 (208.46–405.84) | 226.12 (211.60–258.49) | -77.09 | 2 |
| First list ms | Warm | 288.24 (273.63–399.50) | 302.45 (287.96–497.98) | +16.52 | 6 |
| Both lists ms | Remount | 583.30 (489.30–828.70) | 404.43 (359.34–449.51) | -180.62 | 0 |
| Both lists ms | Warm | 494.41 (473.80–539.37) | 325.13 (287.96–499.44) | -161.71 | 0 |
| App RSS MiB | Remount | 183.649 (176.297–189.375) | 177.016 (173.250–181.297) | -5.773 | 1 |
| App RSS MiB | Warm | 147.476 (143.891–149.406) | 145.891 (144.047–147.547) | -1.649 | 1 |

All 32 CLI exports matched the original tree digest
`f6a182483c00c2498747d85f4afbe2c0950bcb87e57b87202696f13bac118fbc`.
This compares nested names, both sizes, file counts, directory and synthetic
flags, modification times and sorted children. IDs and newly introduced
metadata are outside this comparison. All 32 GUI runs scanned 1,964 rules
and returned the same counts and bytes as the first candidate. The timed GUI
probe checks totals only. The repeat includes a separate per-file check.

### Why startup changed

In the intermediate feature build the two read-only jobs waited for the
renderer. Before changing it, a second series on the same fixtures
(one-minute load 332–442) showed a warm regression and an outlier of
4,140 ms to first results. It is included in the range below.

| Metric | Phase | Baseline | Candidate | Paired change | Losses / 8 |
| --- | --- | ---: | ---: | ---: | ---: |
| Scan ms | Remount | 971.03 (928.71–1304.72) | 980.95 (939.08–1195.45) | +7.41 | 6 |
| Scan ms | Warm | 85.01 (77.86–128.22) | 91.48 (85.36–105.84) | +5.12 | 6 |
| Scan RSS MiB | Remount | 5.664 (5.578–5.750) | 8.961 (8.906–9.031) | +3.273 | 8 |
| Scan RSS MiB | Warm | 5.696 (5.656–5.766) | 9.016 (8.922–9.031) | +3.305 | 8 |
| First list ms | Remount | 246.04 (193.33–699.55) | 257.14 (204.99–4140.25) | -4.77 | 4 |
| First list ms | Warm | 271.33 (208.15–357.66) | 326.17 (249.48–741.56) | +55.12 | 7 |
| Both lists ms | Remount | 612.48 (506.22–917.99) | 579.43 (511.27–7618.91) | +6.45 | 5 |
| Both lists ms | Warm | 473.29 (436.95–1235.73) | 538.39 (456.40–801.82) | +27.34 | 7 |
| App RSS MiB | Remount | 182.007 (177.703–184.422) | 183.047 (181.359–187.375) | +2.219 | 6 |
| App RSS MiB | Warm | 145.117 (143.703–146.359) | 146.539 (144.172–147.328) | +1.055 | 7 |

A separate 32-launch comparison held the feature set constant and moved
the two jobs ahead of graphics initialization. Baseline here means the
previous start order, candidate means the overlapped start. Both variants
logged the same stage markers. Host load was 410–436. First results
improved in 12 of 16 pairs. Both lists improved in every pair.

| Metric | Phase | Baseline | Candidate | Paired change | Losses / 8 |
| --- | --- | ---: | ---: | ---: | ---: |
| Renderer ms | Remount | 248.60 (169.22–372.08) | 210.63 (187.70–331.63) | -41.47 | 3 |
| Renderer ms | Warm | 281.36 (189.08–317.07) | 265.63 (207.68–381.68) | +2.86 | 4 |
| Downloads start ms | Remount | 253.44 (170.17–374.29) | 2.13 (1.01–6.15) | -252.05 | 0 |
| Downloads start ms | Warm | 282.69 (189.91–318.00) | 2.93 (1.82–4.60) | -278.33 | 0 |
| Downloads end ms | Remount | 312.27 (219.12–435.15) | 45.72 (38.16–63.45) | -272.54 | 0 |
| Downloads end ms | Warm | 319.70 (230.82–354.27) | 38.87 (31.91–56.06) | -271.43 | 0 |
| Rules start ms | Remount | 253.44 (170.12–374.03) | 2.13 (1.01–6.18) | -252.14 | 0 |
| Rules start ms | Warm | 282.65 (189.89–317.99) | 2.92 (1.76–4.59) | -278.29 | 0 |
| Rules end ms | Remount | 691.28 (497.52–1198.45) | 400.33 (350.17–545.53) | -298.70 | 0 |
| Rules end ms | Warm | 569.94 (461.77–637.38) | 259.97 (233.50–310.42) | -309.97 | 0 |
| First list ms | Remount | 387.04 (235.07–633.79) | 259.62 (228.58–396.16) | -124.89 | 1 |
| First list ms | Warm | 345.08 (233.11–465.99) | 308.11 (253.43–441.43) | -13.14 | 3 |
| Both lists ms | Remount | 720.21 (499.83–1206.26) | 448.50 (389.05–728.65) | -299.46 | 0 |
| Both lists ms | Warm | 573.44 (464.37–642.94) | 316.39 (260.04–441.43) | -213.21 | 0 |
| App RSS MiB | Remount | 183.078 (179.672–188.203) | 176.203 (170.484–179.453) | -7.492 | 0 |
| App RSS MiB | Warm | 146.632 (144.922–149.500) | 146.250 (143.266–147.688) | -1.984 | 1 |

The [startup code](../crates/space-app/src/app.rs) now starts Quick Clean
before the renderer on normal launches. An explicit folder or link skips
both jobs. Closing the app during startup cancels the work. Native UI,
volume refresh and the index worker still attach to a live context.

### CLI memory investigation

The new [thermal pacing](../crates/space-core/src/scan/thermal.rs) reads
`NSProcessInfo` from Foundation. A temporary binary that kept Foundation
linked and disabled the read used 5.875 MiB on `--version` and 7.953 MiB
on a one-file scan. A diagnostic build without Foundation used 3.250 and
5.312 MiB respectively. These controls isolate much of the additional
memory. Neither control implements the required temperature response.

Two alternatives kept thermal monitoring. A rotating four-build comparison
used one warm mount, one priming run per build and ten timed scans per build.
All 40 timed exports matched the original digest.

| Thermal sampling | Scan median ms | Peak RSS median MiB | Time losses / 10 | RSS losses / 10 |
| --- | ---: | ---: | ---: | ---: |
| Direct Foundation, retained | 117.95 | 9.000 | reference | reference |
| Deferred load | 122.28 | 12.375 | 5 | 10 |
| Shared sample | 119.83 | 8.985 | 6 | 3 |
| Original working tree | 120.78 | 5.711 | 5 | 0 |

Deferred loading moved the cost into the scan and increased RSS. Sharing
one sample changed the paired median RSS by only −0.008 MiB and the
paired time by +3.27 ms. Both experiments were discarded. The additional
CLI memory and the warm first-result delay remain visible in the primary
comparison.

### Replication after platform checks

The final source includes the Linux and Windows shortcut labels and
platform-specific menu fixes. The 64-launch repeat used the same baseline,
probe points, release profile and APFS image. Source comparisons against
the original and final trees found only the temporary probes in `main.rs`
and `app.rs`. One-minute host load ranged from 340.8 to 703.4. Remounting
preserves the host page cache. This measures neither a cold disk nor time
to a presented frame.

| Metric | Phase | Baseline | Candidate | Paired change | Losses / 8 |
| --- | --- | ---: | ---: | ---: | ---: |
| Scan ms | Remount | 1045.39 (952.98–1649.07) | 1037.76 (1000.28–1281.60) | +3.20 | 4 |
| Scan ms | Warm | 85.03 (76.01–135.05) | 92.14 (86.98–109.18) | +8.96 | 5 |
| Scan RSS MiB | Remount | 5.625 (5.578–5.719) | 8.984 (8.922–9.047) | +3.359 | 8 |
| Scan RSS MiB | Warm | 5.734 (5.641–5.766) | 8.961 (8.906–9.000) | +3.234 | 8 |
| First list ms | Remount | 235.98 (212.69–293.29) | 238.93 (219.80–334.71) | +20.97 | 6 |
| First list ms | Warm | 302.23 (276.80–439.29) | 286.68 (252.39–434.71) | -16.77 | 2 |
| Both lists ms | Remount | 612.46 (555.27–945.06) | 426.82 (374.90–729.52) | -184.11 | 1 |
| Both lists ms | Warm | 538.93 (504.14–616.19) | 325.48 (278.72–480.48) | -206.33 | 0 |
| App RSS MiB | Remount | 181.633 (174.953–186.969) | 176.469 (173.328–181.500) | -3.445 | 2 |
| App RSS MiB | Warm | 144.414 (142.812–145.688) | 143.484 (141.188–145.359) | -1.195 | 1 |

Both lists were ready sooner in seven of eight remount pairs and all
eight warm pairs. The median paired changes were −184.11 and −206.33 ms.
For the first list, the direction reversed in both phases compared with
the first series. There is no consistent first-result speedup. All 32 CLI
trees matched the digest above. Warm scans took longer in five of eight
pairs and the CLI used roughly 3.3 MiB more memory in both phases.

In four additional untimed runs, each build produced identical ordered
results after remount and on a warm mount. The comparison included all
512 findings, their rules, risk, sizes, modification times and selection.
All 512 were checked. All eight installer downloads were unchecked.
The combined basket held exactly those 512 paths and 2,097,152 bytes.
For downloads the check uses the file modification time because relative
age changes between runs. Replacing the fixture root with `$PROFILE` gave
the same SHA-256 for all four JSON payloads,
`b0984ad7b68a47e21e59c9b93fad99d7299d414d4da1d5ee90e9b6725d9a2851`.

For the uninstrumented nightly builds, the CLI grew from 5,633,072 to
6,033,536 bytes and the GUI from 14,928,288 to 16,422,272 bytes.
The stable arm64 executable in the earlier `84dbc99` local disk image was
16,474,800 bytes. The package used a separate stable toolchain.

## Published source (2026-12-22)

[Source `9e9c390`](https://github.com/themoretheless/space-scanner/commit/9e9c390dc570da2fce9bf79cc707f009b3ccf8e4)
delivered both Quick Clean lists earlier in **16 of 16 pairs**. The CLI
used more memory in all 16 pairs and took longer in 10. The first list
arrived earlier in 15 pairs. The earlier series showed mixed first-list
timings, so the consistent gain across series is for both lists together.

After a host restart, the session patch restored the original checkout in
a separate directory. Source hashes matched the pre-restart baseline and
candidate. The same fixture script recreated 32,992 files in 272 directories
on a disposable APFS image. File modification times changed, so this run used a
fresh reference export. Both builds used the same 50 packaged rule files,
Rust 1.102.0-nightly (`e25a27c33`), thin LTO and one codegen unit on a
128 GiB Apple M4 Max running macOS 27.3. The one-minute load ranged from
32.4 to 122.8. Compare builds within each pair. Host load and filesystem
caches differed from the earlier series.

The 64 launches used eight alternating blocks, each with a fresh writable
shadow per build and workload, then a warm repeat. Remounting leaves the
host page cache intact. GUI time ends at the egui update containing the
results, before display presentation. Each cell gives the median and range.
Paired change is the median of the candidate minus baseline differences.
A loss means the candidate value was higher.

| Metric | Phase | Baseline | Candidate | Paired change | Losses / 8 |
| --- | --- | ---: | ---: | ---: | ---: |
| Scan ms | Remount | 152.54 (130.69–180.12) | 167.59 (136.05–369.58) | +5.93 | 5 |
| Scan ms | Warm | 71.39 (67.17–85.12) | 75.99 (68.20–91.51) | +2.47 | 5 |
| Scan RSS MiB | Remount | 5.867 (5.828–5.938) | 9.891 (9.828–9.969) | +4.008 | 8 |
| Scan RSS MiB | Warm | 5.883 (5.812–5.953) | 9.899 (9.812–9.938) | +4.008 | 8 |
| First list ms | Remount | 251.91 (229.56–286.24) | 192.35 (139.86–409.06) | -63.08 | 1 |
| First list ms | Warm | 279.44 (251.25–340.83) | 182.69 (170.92–257.33) | -79.71 | 0 |
| Both lists ms | Remount | 586.40 (475.81–655.52) | 364.99 (308.17–482.91) | -179.64 | 0 |
| Both lists ms | Warm | 537.21 (419.63–598.74) | 376.67 (289.31–484.52) | -132.47 | 0 |
| App RSS MiB | Remount | 206.008 (202.141–209.297) | 195.852 (189.344–200.688) | -10.461 | 0 |
| App RSS MiB | Warm | 167.789 (166.375–169.344) | 165.852 (155.406–167.375) | -2.125 | 1 |

The image checksum stayed unchanged. All 32 CLI exports matched the
reference digest `685f713bb6e7bb705c675e9870a8dee348b94b055bf0909a0fc1dbe321f202a7`
under the [same tree comparison](#final-working-tree-2026-12-22). Each
timed GUI launch returned 512 findings and eight downloads. Four untimed
runs also matched the earlier ordered JSON digest
`b0984ad7b68a47e21e59c9b93fad99d7299d414d4da1d5ee90e9b6725d9a2851`,
including every checked item and the 2 MiB basket.

The arm64 executable in [CI artifact 17575897884](https://github.com/themoretheless/space-scanner/actions/runs/51125427780/job/157881811947)
was 16,532,992 bytes. It was built with stable Rust. The timing probes ran
in separate nightly binaries.

### macOS command output

The [original CI failure](https://github.com/themoretheless/space-scanner/actions/runs/51122412489/job/157871245844)
involved a child writing 384 KiB to stdout and 512 KiB to stderr. The
[reader](../crates/space-app/src/volumes.rs#L14) now waits for activity
on either stream and stops polling a stream at EOF. It caps each idle
wait at 15 ms to recheck child exit and retains the five-second test
deadline. The [new regression](../crates/space-app/src/volumes.rs#L594)
also checks all 8 MiB of stderr when stdout has already closed.

For this isolated test, two release binaries used the reader from `5d5ebad`
and `9e9c390`, the same shell command and the same comparison of all output
bytes and exit code 7. Both used Rust 1.98.1, thin LTO and one codegen
unit on the same Mac. Each requested buffer size had eight pairs, with
each version first four times. A timeout counts as a failed attempt and
has no completion time. These measurements apply to process output only.

In the first 32 pairs, the original reader timed out 16 times. The
revised one completed all 32 commands. With the system defaults, median
completion time fell from 1,116.52 to 30.30 ms. The table shows the
independent repeat after the host restart. Each median covers successful
commands only.

| Requested socket buffer | Before, completed | After, completed | Before ms | After ms |
| --- | ---: | ---: | ---: | ---: |
| Default | 8/8 | 8/8 | 1,516.84 | 28.03 |
| 1 KiB | 0/8 | 8/8 | — | 44.54 |
| 2 KiB | 0/8 | 8/8 | — | 31.29 |
| 4 KiB | 8/8 | 8/8 | 3,200.60 | 26.30 |

Both versions completed 16 pairs. The new reader finished sooner
in all 16. The one-minute load ranged from 52.0 to 120.7 during the
repeat. Requested buffer sizes apply to both ends of the socket. The
operating system may adjust them.

## Quick Clean volume selection (2026-12-22)

With the [home volume fix](GOALS-2026-12-22.md#quick-clean-volume-selection),
both lists arrived earlier in **16 of 16 warm pairs** against the original
working tree. This compares the complete changes with the starting point.
It does not isolate a speed change from the title correction. First-list
timing remained mixed. The CLI took longer in nine pairs and used about
3 MiB more peak memory in all 16.

A restart interrupted a separate image-based series. All ten recorded
launches from that series are excluded. The two complete series below
used the same ordinary local APFS folder, without mounting an image or
flushing caches. Neither series measures a cold disk. The fixture, Mac,
release profile, nightly compiler, rule files and timing boundaries match
the [previous comparison](#published-source-2026-12-22). Only the GUI
builds contain the temporary timing hook.

Each series excluded four priming launches, one per build and workload.
The next 32 launches counted. Build order alternated in
each block and reversed for the repeat. The repeat used nice +8. One-minute load was 196–209 in A and 36–39 in B.
Compare within each series. Cells give medians and ranges. Paired change
is the median of eight differences. Losses count higher values.

| Metric | Series | Baseline | Candidate | Paired change | Losses / 8 |
| --- | --- | ---: | ---: | ---: | ---: |
| Scan ms | A | 34.98 (27.02–54.21) | 35.66 (29.07–39.28) | +0.16 | 4 |
| Scan ms | B | 106.79 (85.49–126.25) | 105.32 (85.99–118.26) | +1.39 | 5 |
| Scan RSS MiB | A | 5.72 (5.67–5.77) | 8.74 (8.69–8.80) | +3.02 | 8 |
| Scan RSS MiB | B | 5.70 (5.66–5.77) | 8.68 (8.64–8.73) | +2.98 | 8 |
| First list ms | A | 170.18 (159.00–185.59) | 168.22 (151.91–195.95) | -2.05 | 4 |
| First list ms | B | 170.34 (136.28–237.22) | 160.20 (144.12–196.45) | -13.28 | 3 |
| Both lists ms | A | 358.77 (331.61–419.63) | 261.29 (230.04–299.86) | -105.91 | 0 |
| Both lists ms | B | 339.18 (311.01–378.01) | 238.13 (212.19–285.60) | -95.59 | 0 |
| App RSS MiB | A | 159.50 (153.72–162.27) | 158.11 (154.67–160.84) | -1.97 | 2 |
| App RSS MiB | B | 159.48 (158.73–160.47) | 158.46 (157.02–159.72) | -1.15 | 3 |

Untimed exports after all 32 measured scans and four priming scans
matched the new folder reference tree SHA-256
`0579fa343742c7042e67e4ac2cfe87987ebcd90bce42c44582b37ba53457b829`.
All 36 GUI launches returned 512 findings (2 MiB) and eight downloads
(9,830,400 bytes) using 1,964 rules. Four separate untimed item reports
on the earlier image matched the [per-file digest](#replication-after-platform-checks),
including the checked findings and unchecked downloads.

## Quick clean: scan set and name-first matching (December 2026)

Phase timings showed that loading the catalog, not walking the disk, dominated Quick
clean: a default scan runs 1,838 rules on Linux but decoded the whole catalog for them.
`load_scan_set` now keeps the selected rules in a separate 1.4 MB file. Its key covers
the source contents, parser, tag and selection code, host platform and preferences, so
any change selects from the full catalog again. Age overrides are applied while scanning
and are not part of the key. The Rules window still loads the full catalog.

Under broad roots such as `~/.cache`, files are now matched by name before the
protection lookup and `stat`. Files that match still go through both.

Linux container, 4 cores, release build, warm cache, synthetic home with 135,000 entries:

| Operation | Before | After |
|---|---:|---:|
| Load rules for a scan, catalog cached on disk | 3.6–3.8 s | 16–22 ms |
| Peak memory of the profile process | 4.4 GB | 13 MB |
| Scan, medians of three paired runs | 552–585 ms | 320–327 ms |

JSON reports (73 findings, 136,884,289 bytes) were byte-identical before and after. One run
after dropping the page cache loaded the rules in 31 ms. macOS and Windows were not measured.

### First run: scan index

A missing scan set used to load the whole catalog. A 3.9 MB scan index now replaces that:
it holds the default-on rules for the platform and, per source file, the categories, tags
and id hashes of the default-off ones. Changed preferences parse only the files that can
hold newly enabled rules. `space-tools` writes the index into the bundle
(`Contents/rules/_scan-index.bin`), so the first scan after an install or update does not
parse the catalog. Its key covers every source digest and the code that reads it; an index
that does not match is ignored and built from the sources, in the user cache.

| Load rules for a scan, scan set missing | Before | After |
|---|---:|---:|
| App bundle, empty cache | 10.8 s, 4.4 GB | 0.11 s, 22 MB |
| App bundle, empty cache, cold page cache (one run) | not measured | 0.34 s |
| No bundled index (`cargo run`), empty cache | 10.8 s, 4.4 GB | 7.8 s, 225 MB |
| Preferences changed, index present | 2.8 s, 4.4 GB | 0.04–0.3 s, 20–59 MB |

Preferences that reach more than half of the files, such as turning everything on, use the
host catalog below.

### Rules window: host catalog

The window shows only rules for the current platform, 519,852 of 1,539,637 on Linux, but
loaded all of them, and then resolved every rule path one by one to see which folders exist.
It now reads a host catalog: the platform's rules, one zstd frame per source file, decoded in
parallel (16.5 MB, bundled next to the scan index, or built with it). Equal tag lists share
one allocation. The folder check runs in parallel and settles missing paths with one `lstat`.

| Rules window, before it can show anything | Before | After |
|---|---:|---:|
| App bundle, empty cache | 16.3 s, 4.4 GB | 1.4 s, 0.48 GB |
| Later app launches | 8.6 s, 4.4 GB | 0.95 s, 0.48 GB |
| No bundled files (`cargo run`), empty cache | 16.3 s, 4.4 GB | 8.8 s, 0.86 GB |

Of that, the folder check went from 5.7 s to 0.5-0.9 s and found the same 273 rules. The
scan and the window share one parse of the sources, whichever comes first. The CLI and MCP
server still load the full catalog.

```bash
cargo run -p space-clean --release --example rules_window_profile
```

```bash
cargo build -p space-clean --release --example phase_profile
HOME=/path/to/fixture target/release/examples/phase_profile 5 report.json
# The full catalog, as the Rules window loads it:
PHASE_CATALOG=1 HOME=/path/to/fixture target/release/examples/phase_profile 5
```
