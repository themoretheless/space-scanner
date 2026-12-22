//! High-throughput parallel disk scanner structured as an acyclic pipeline DAG:
//! `mod -> {reader, builder, rescan} -> dag`.

mod builder;
mod checkpoint;
mod dag;
mod exclusions;
mod pause;
mod progress;
mod reader;
mod rescan;
#[cfg(target_os = "macos")]
mod thermal;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, Sender};
use crossbeam_deque::{Injector, Steal, Stealer, Worker};
use crossbeam_utils::thread::scope;
use crossbeam_utils::Backoff;

use crate::tree::{NodeId, SpaceTree};
use dag::{device_id, dir_identity, mtime_secs, DirVisitDag, WorkerShard, SMALL_FILE_THRESHOLD};
use reader::{scan_directory, DirScanCtx, DirTask, ReaderConfig, SharedScanEnv};

#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Root is depth zero. Boundary directories are listed but never entered.
    pub max_depth: Option<u16>,
    pub small_file_threshold: u64,
    /// A hint from the previous complete scan, measured in file paths.
    pub expected_items: Option<u64>,
    pub skip_hidden: bool,
    pub cross_mount: bool,
    /// Bare names match at any depth. Paths are absolute or relative to the scan root.
    pub exclude_names: Vec<String>,
    /// Glob patterns relative to the original scan root. Bare globs match any depth.
    pub exclude_globs: Vec<String>,
    /// Override worker thread count (`None` uses the host-tuned default).
    pub threads: Option<usize>,
    /// Disable Darwin `getattrlistbulk` fast path and use portable `read_dir`.
    pub force_read_dir: bool,
    /// Store a bounded, private directory journal below this cache directory.
    pub checkpoint_dir: Option<PathBuf>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            small_file_threshold: SMALL_FILE_THRESHOLD,
            expected_items: None,
            skip_hidden: false,
            cross_mount: false,
            exclude_names: Vec::new(),
            exclude_globs: Vec::new(),
            threads: None,
            force_read_dir: false,
            checkpoint_dir: None,
            max_depth: None,
        }
    }
}

/// Presets change only the hidden-file and rollup policy. Explicit path
/// exclusions, mount boundaries and concurrency are independent choices.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScanProfile {
    Quick,
    #[default]
    Full,
    Deep,
}

impl ScanProfile {
    pub const ALL: [Self; 3] = [Self::Quick, Self::Full, Self::Deep];
    pub fn options(self) -> ScanOptions {
        ScanOptions {
            skip_hidden: self == Self::Quick,
            small_file_threshold: match self {
                Self::Quick => 4 * 1024 * 1024,
                Self::Full => SMALL_FILE_THRESHOLD,
                Self::Deep => 0,
            },
            ..ScanOptions::default()
        }
    }
}

impl ScanOptions {
    /// Only default-content scans may read or update the shared index.
    pub fn uses_default_index(&self) -> bool {
        !self.skip_hidden
            && self.checkpoint_dir.is_none()
            && self.max_depth.is_none()
            && !self.cross_mount
            && self.exclude_names.is_empty()
            && self.exclude_globs.is_empty()
            && self.small_file_threshold == SMALL_FILE_THRESHOLD
    }
}

pub use progress::ScanProgress;

#[derive(Debug)]
pub enum ScanEvent {
    Progress(ScanProgress),
    Done(Box<SpaceTree>),
    Cancelled,
    Error(String),
}

pub struct ScanHandle {
    requested_root: PathBuf,
    pub events: Receiver<ScanEvent>,
    finished: bool,
    pause: Arc<pause::Pause>,
    cancel: Arc<AtomicBool>,
}

impl ScanHandle {
    /// The exact input path, even if traversal fails before producing a tree.
    pub fn requested_root(&self) -> &Path {
        &self.requested_root
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.resume();
    }

    /// Suspend traversal at a directory or entry boundary without discarding work.
    pub fn pause(&self) {
        self.pause.set(true)
    }
    pub fn resume(&self) {
        self.pause.set(false)
    }
    pub fn is_paused(&self) -> bool {
        self.pause.active()
    }

    /// Blocks until scanning finishes, discarding intermediate progress updates.
    pub fn wait(self) -> Result<SpaceTree, String> {
        self.wait_with(|_| {})
    }

    /// Blocks until scanning finishes while forwarding progress events to `on_progress`.
    pub fn wait_with(
        mut self,
        mut on_progress: impl FnMut(ScanProgress),
    ) -> Result<SpaceTree, String> {
        let result = loop {
            match self.events.recv() {
                Ok(ScanEvent::Progress(progress)) => on_progress(progress),
                Ok(ScanEvent::Done(tree)) => break Ok(*tree),
                Ok(ScanEvent::Cancelled) => break Err("cancelled".into()),
                Ok(ScanEvent::Error(err)) => break Err(err),
                Err(err) => break Err(err.to_string()),
            }
        };
        // The caller can still inspect the shared token after a synchronous rescan.
        self.finished = true;
        result
    }
}

impl Drop for ScanHandle {
    fn drop(&mut self) {
        if !self.finished {
            self.cancel();
        }
    }
}

pub fn scan_path(root: impl Into<PathBuf>) -> ScanHandle {
    scan_path_with_options(root, ScanOptions::default())
}

pub fn scan_path_with_expect(root: impl Into<PathBuf>, expected_items: Option<u64>) -> ScanHandle {
    scan_path_with_options(
        root,
        ScanOptions {
            expected_items,
            ..Default::default()
        },
    )
}

pub fn scan_path_with_options(root: impl Into<PathBuf>, options: ScanOptions) -> ScanHandle {
    scan_with_stop(root.into(), options, Arc::new(AtomicBool::new(false)))
}

fn scan_with_stop(root: PathBuf, options: ScanOptions, cancel: Arc<AtomicBool>) -> ScanHandle {
    scan_controlled(root, options, cancel, Arc::default())
}

fn scan_controlled(
    root: PathBuf,
    options: ScanOptions,
    cancel: Arc<AtomicBool>,
    pause: Arc<pause::Pause>,
) -> ScanHandle {
    let pause_bg = pause.clone();
    let requested_root = root.clone();
    // The UI may be suspended. Progress is replaceable, terminal events
    // always use send and are delivered when the receiver drains again.
    let (tx, rx) = bounded(16);
    let cancel_bg = Arc::clone(&cancel);
    let tx_bg = tx.clone();

    if let Err(err) =
        thread::Builder::new()
            .name("space-scan".into())
            .spawn(
                move || match run_scan(root, options, tx_bg.clone(), cancel_bg, pause_bg) {
                    Ok(()) => {}
                    Err(ScanFail::Cancelled) => {
                        let _ = tx_bg.send(ScanEvent::Cancelled);
                    }
                    Err(ScanFail::Error(err)) => {
                        let _ = tx_bg.send(ScanEvent::Error(err));
                    }
                },
            )
    {
        let _ = tx.send(ScanEvent::Error(format!(
            "failed to spawn scan thread: {err}"
        )));
    }

    ScanHandle {
        events: rx,
        requested_root,
        finished: false,
        cancel,
        pause,
    }
}

pub fn rescan_subtree(tree: &SpaceTree, dir_id: NodeId) -> Result<SpaceTree, String> {
    rescan_subtree_with_options(tree, dir_id, ScanOptions::default())
}

pub fn rescan_subtree_with_options(
    tree: &SpaceTree,
    dir_id: NodeId,
    options: ScanOptions,
) -> Result<SpaceTree, String> {
    rescan_subtree_cancellable(tree, dir_id, options, Arc::new(AtomicBool::new(false)))
}

/// The same cancellation token is observed by the caller and directory readers.
pub fn rescan_subtree_cancellable(
    tree: &SpaceTree,
    dir_id: NodeId,
    options: ScanOptions,
    cancel: Arc<AtomicBool>,
) -> Result<SpaceTree, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    // A root-relative exclusion can also remove the rescan target or an ancestor.
    if (tree.max_depth.is_some()
        || tree.volume_key != crate::volume_key::identify(&tree.root_fs_path())
        || options.max_depth.is_some()
        || !options.exclude_names.is_empty()
        || !options.exclude_globs.is_empty())
        && tree.try_node(dir_id).is_some_and(|n| n.is_dir)
    {
        return scan_with_stop(tree.root_fs_path(), options, cancel).wait();
    }
    rescan::rescan_subtree_with(tree, dir_id, |target| {
        scan_with_stop(target.clone(), options.clone(), cancel.clone()).wait()
    })
}

enum ScanFail {
    Cancelled,
    Error(String),
}

fn run_scan(
    root: PathBuf,
    options: ScanOptions,
    tx: Sender<ScanEvent>,
    cancel: Arc<AtomicBool>,
    pause: Arc<pause::Pause>,
) -> Result<(), ScanFail> {
    if !root.exists() {
        return Err(ScanFail::Error(format!(
            "path does not exist: {}",
            root.display()
        )));
    }

    let root_meta = std::fs::metadata(&root).map_err(|e| ScanFail::Error(e.to_string()))?;
    if crate::cloud::is_placeholder(&root_meta) {
        return Err(ScanFail::Error(format!(
            "cloud placeholder is offline: {}",
            root.display()
        )));
    }
    let volume_key = crate::volume_key::identify(&root);
    let root_dev = device_id(&root_meta);
    let root_mtime = mtime_secs(&root_meta);
    let mut allowed_devs = HashSet::new();
    allowed_devs.insert(root_dev);
    // macOS: When scanning the read-only `/` root volume, APFS firmlinks cross
    // onto `/System/Volumes/Data` (e.g. `/Users`, `/Applications`, `/Library`).
    let is_root_scan = root == Path::new("/");
    if is_root_scan {
        if let Ok(m) = std::fs::metadata("/System/Volumes/Data") {
            allowed_devs.insert(device_id(&m));
        }
    }

    // The eight-worker cap outperformed caps of four and sixteen on the
    // warm macOS metadata fixtures; extra workers add contention and overhead.
    let max_threads = if cfg!(target_os = "macos") { 8 } else { 16 };
    let threads = options.threads.map(|n| n.clamp(1, 32)).unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, max_threads)
    });

    let skip_volumes_prefix = !options.cross_mount && {
        let s = root.to_string_lossy();
        !(s.starts_with("/Volumes/") || root == Path::new("/Volumes"))
    };
    let mut exclude_set = HashSet::new();
    let mut excluded_paths = HashSet::new();
    for entry in options
        .exclude_names
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let path = Path::new(entry);
        if path.file_name() == Some(path.as_os_str()) {
            exclude_set.insert(entry.to_owned());
            continue;
        }
        let relative = if path.is_absolute() {
            let absolute =
                std::path::absolute(&root).map_err(|e| ScanFail::Error(e.to_string()))?;
            let Ok(rel) = path.strip_prefix(&absolute) else {
                continue;
            };
            rel
        } else {
            path
        };
        if relative.file_name().is_none()
            || relative
                .components()
                .any(|p| matches!(p, std::path::Component::ParentDir))
        {
            return Err(ScanFail::Error(format!(
                "expected a path beneath the scan root: {entry}"
            )));
        }
        excluded_paths.insert(root.join(relative));
    }

    let globs = exclusions::compile_globs(&options.exclude_globs).map_err(ScanFail::Error)?;
    let small_file_threshold = options.small_file_threshold;
    let journal = options
        .checkpoint_dir
        .as_deref()
        .map(|dir| checkpoint::Journal::open(&root, dir, &mut excluded_paths).map(Arc::new))
        .transpose()
        .map_err(|e| ScanFail::Error(format!("open checkpoint: {e}")))?;
    let progress_journal = journal.clone();
    let config = ReaderConfig {
        max_depth: options.max_depth,
        journal,
        root: root.clone(),
        small_file_threshold,
        skip_hidden: options.skip_hidden,
        cross_mount: options.cross_mount,
        exclude_set,
        excluded_paths,
        globs,
        allowed_devs,
        skip_volumes_prefix,
        force_read_dir: options.force_read_dir,
    };

    let dag = DirVisitDag::new(dir_identity(&root_meta));
    let expected_items = options.expected_items.filter(|n| *n > 0);
    let started = std::time::Instant::now();
    let tx_progress = tx.clone();
    let env = Arc::new(SharedScanEnv {
        pause: pause.clone(),
        cancel,
        aborted: AtomicBool::new(false),
        fatal_error: Mutex::new(None),
        config,
        dag,
        next_dir: AtomicUsize::new(1),
        files_seen: AtomicU64::new(0),
        bytes_seen: AtomicU64::new(0),
        skipped_errors: AtomicU64::new(0),
        denied_dirs: Mutex::new(HashSet::new()),
        skipped_roots: Mutex::new(Vec::new()),
        started,
        last_emit_ms: AtomicU64::new(0),
        sleeping: AtomicUsize::new(0),
        pending: AtomicUsize::new(1), // root queued
        workers: Mutex::new(Vec::with_capacity(threads)),
        on_progress: Box::new(move |files_seen, bytes_seen, path, skipped_errors| {
            let _ = tx_progress.try_send(ScanEvent::Progress(ScanProgress {
                elapsed: pause.elapsed(started),
                resumed_dirs: progress_journal
                    .as_ref()
                    .map_or(0, |j| j.reused.load(Ordering::Relaxed)),
                expected_items,
                files_seen,
                bytes_seen,
                current_path: path.display().to_string(),
                skipped_errors,
            }));
        }),
    });

    let injector = Arc::new(Injector::<DirTask>::new());
    injector.push(DirTask {
        depth: 0,
        path: root.clone(),
        id: 0,
    });

    let mut worker_stealers = Vec::with_capacity(threads);
    let mut local_workers = Vec::with_capacity(threads);
    for _ in 0..threads {
        let w = Worker::<DirTask>::new_lifo();
        worker_stealers.push(w.stealer());
        local_workers.push(Some(w));
    }
    let stealers = Arc::new(worker_stealers);

    let scoped_result = scope(|scope| {
        let mut handles = Vec::with_capacity(threads);
        for (wid, slot) in local_workers.iter_mut().enumerate() {
            let worker = slot.take().unwrap();
            let env = Arc::clone(&env);
            let injector = Arc::clone(&injector);
            let stealers = Arc::clone(&stealers);
            handles.push(scope.spawn(move |_| worker_loop(wid, worker, env, injector, stealers)));
        }
        let mut collected = Vec::with_capacity(threads);
        for h in handles {
            collected.push(h.join());
        }
        collected
    });

    let shard_results =
        scoped_result.map_err(|e| ScanFail::Error(format!("scan scope panicked: {e:?}")))?;
    let mut shards = Vec::with_capacity(threads);
    for res in shard_results {
        match res {
            Ok(shard) => shards.push(shard),
            Err(e) => return Err(ScanFail::Error(format!("scan workers panicked: {e:?}"))),
        }
    }

    if let Some(reason) = env
        .config
        .journal
        .as_ref()
        .and_then(|journal| journal.write_failure())
    {
        return Err(ScanFail::Error(format!("write checkpoint: {reason}")));
    }
    if env.cancel.load(Ordering::Relaxed) {
        return Err(ScanFail::Cancelled);
    }
    if env.aborted.load(Ordering::Acquire) {
        let msg = env
            .fatal_error
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| format!("scan root became unavailable: {}", root.display()));
        return Err(ScanFail::Error(msg));
    }

    let dir_count = env.next_dir.load(Ordering::Acquire);
    let skipped_errors = env.skipped_errors.load(Ordering::Relaxed);
    let skipped_roots = std::mem::take(&mut *env.skipped_roots.lock().unwrap());
    (env.on_progress)(
        env.files_seen.load(Ordering::Relaxed),
        env.bytes_seen.load(Ordering::Relaxed),
        &root,
        skipped_errors,
    );
    let mut tree = builder::build_tree(
        &root,
        root_mtime,
        dir_count,
        shards,
        builder::BuildMeta {
            root_birthtime: dag::birthtime_secs(&root_meta),
            denied_dirs: std::mem::take(&mut *env.denied_dirs.lock().unwrap()),
            skipped_errors,
            skipped_roots,
            small_file_threshold,
        },
    )
    .map_err(ScanFail::Error)?;
    if env.stopped() {
        return Err(ScanFail::Cancelled);
    }
    tree.volume_key = volume_key;
    tree.max_depth = options.max_depth;
    tree.include_hidden = Some(!options.skip_hidden);
    if let Some(journal) = &env.config.journal {
        journal
            .finish()
            .map_err(|e| ScanFail::Error(format!("remove checkpoint: {e}")))?;
    }
    let _ = tx.send(ScanEvent::Done(Box::new(tree)));
    Ok(())
}

fn worker_loop(
    wid: usize,
    local: Worker<DirTask>,
    env: Arc<SharedScanEnv>,
    injector: Arc<Injector<DirTask>>,
    stealers: Arc<Vec<Stealer<DirTask>>>,
) -> WorkerShard {
    env.workers.lock().unwrap().push(thread::current());

    let mut shard = WorkerShard {
        dirs: Vec::with_capacity(1024),
        files: Vec::with_capacity(4096),
        small_buckets: Vec::with_capacity(512),
    };
    #[cfg(target_os = "macos")]
    let mut bulk_buf: Vec<u8> = vec![0u8; 64 * 1024];

    #[cfg(target_os = "macos")]
    let mut pacer = thermal::Pacer::new();
    while let Some(task) = next_task_or_wait(wid, &local, &injector, &stealers, &env) {
        let mut ctx = DirScanCtx {
            #[cfg(target_os = "macos")]
            pacer: &mut pacer,
            env: &env,
            local: &local,
            shard: &mut shard,
        };
        scan_directory(
            &task,
            &mut ctx,
            #[cfg(target_os = "macos")]
            &mut bulk_buf,
        );
        if env.pending.fetch_sub(1, Ordering::AcqRel) == 1 {
            env.unpark_all();
        }
    }

    shard
}

fn next_task_or_wait(
    wid: usize,
    local: &Worker<DirTask>,
    injector: &Injector<DirTask>,
    stealers: &[Stealer<DirTask>],
    env: &SharedScanEnv,
) -> Option<DirTask> {
    let backoff = Backoff::new();
    loop {
        if env.stopped() {
            return None;
        }
        if let Some(task) = find_task(wid, local, injector, stealers) {
            return Some(task);
        }
        if env.pending.load(Ordering::Acquire) == 0 {
            return None;
        }
        if !backoff.is_completed() {
            backoff.snooze();
            continue;
        }

        env.sleeping.fetch_add(1, Ordering::SeqCst);
        if let Some(task) = find_task(wid, local, injector, stealers) {
            env.sleeping.fetch_sub(1, Ordering::Release);
            return Some(task);
        }
        if env.pending.load(Ordering::SeqCst) == 0 || env.stopped() {
            env.sleeping.fetch_sub(1, Ordering::Release);
            return None;
        }
        thread::park_timeout(Duration::from_micros(100));
        env.sleeping.fetch_sub(1, Ordering::Release);
        backoff.reset();
    }
}

fn find_task(
    wid: usize,
    local: &Worker<DirTask>,
    injector: &Injector<DirTask>,
    stealers: &[Stealer<DirTask>],
) -> Option<DirTask> {
    if let Some(task) = local.pop() {
        return Some(task);
    }
    loop {
        match injector.steal_batch_and_pop(local) {
            Steal::Success(task) => return Some(task),
            Steal::Empty => break,
            Steal::Retry => continue,
        }
    }
    let count = stealers.len();
    for offset in 1..count {
        let target = (wid + offset) % count;
        loop {
            match stealers[target].steal_batch_and_pop(local) {
                Steal::Success(task) => return Some(task),
                Steal::Empty => break,
                Steal::Retry => continue,
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::dag::{allocated_bytes, display_name, DirVisitDag, SMALL_FILE_THRESHOLD};
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::time::Duration;

    fn scan_blocking(root: PathBuf) -> Result<SpaceTree, String> {
        scan_path(root).wait()
    }

    fn scan_blocking_with_options(
        root: PathBuf,
        options: ScanOptions,
    ) -> Result<SpaceTree, String> {
        scan_path_with_options(root, options).wait()
    }

    #[test]
    fn display_names_are_normalized_once_at_ingest() {
        let nfd = std::ffi::OsStr::new("e\u{301}");
        assert_eq!(display_name(nfd), "é");
    }

    #[test]
    fn sparse_local_file_is_not_an_offline_placeholder() {
        let dir = std::env::temp_dir().join(format!("space-sparse-local-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::File::create(dir.join("offline.icloud"))
            .unwrap()
            .set_len(32 << 20)
            .unwrap();
        for force_read_dir in [false, true] {
            let tree = scan_blocking_with_options(
                dir.clone(),
                ScanOptions {
                    force_read_dir,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(tree.node(tree.root).apparent_size, 32 << 20);
            assert_eq!(tree.skipped_errors, 0);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn optional_birthtime_is_independent_of_modified_time_and_survives_roundtrip() {
        let base = std::env::temp_dir().join(format!("space-birth-{}", std::process::id()));
        let root = base.join("root");
        let dir = root.join("nested");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("file");
        let f = fs::File::create(&file).unwrap();
        f.set_len(1024 * 1024).unwrap();
        f.set_modified(std::time::SystemTime::now() + Duration::from_secs(3600))
            .unwrap();
        drop(f);
        fs::write(dir.join("small"), b"test").unwrap();
        let expected = dag::birthtime_secs(&file.metadata().unwrap());
        #[cfg(target_os = "macos")]
        assert!(expected.is_some());
        let store = crate::CacheStore::with_dir(base.join("cache")).unwrap();
        for force_read_dir in [false, true] {
            let options = ScanOptions {
                force_read_dir,
                ..Default::default()
            };
            let tree = scan_blocking_with_options(root.clone(), options.clone()).unwrap();
            assert_eq!(
                tree.node(tree.root).birthtime_unix,
                dag::birthtime_secs(&root.metadata().unwrap())
            );
            let folder = tree.find_path(&dir).unwrap();
            assert_eq!(
                tree.node(folder).birthtime_unix,
                dag::birthtime_secs(&dir.metadata().unwrap())
            );
            let node = tree.node(tree.find_path(&file).unwrap());
            assert_eq!(node.birthtime_unix, expected);
            if let Some(created) = expected {
                assert_ne!(node.mtime_unix, created.get());
            }
            assert!(tree
                .nodes
                .iter()
                .any(|n| n.synthetic && n.birthtime_unix.is_none()));
            store.save(&tree).unwrap();
            let saved = store.load(&root).unwrap().tree;
            assert_eq!(
                saved.node(saved.find_path(&file).unwrap()).birthtime_unix,
                expected
            );
            let fresh = rescan_subtree_with_options(&saved, folder, options).unwrap();
            assert_eq!(
                fresh.node(fresh.find_path(&file).unwrap()).birthtime_unix,
                expected
            );
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn depth_boundary_protects_directories_and_stays_relative_to_root() {
        let base = std::env::temp_dir().join(format!("space-depth-{}", std::process::id()));
        let dir = base.join("root");
        fs::create_dir_all(dir.join("a/b")).unwrap();
        for (file, bytes) in [("one", 1), ("a/two", 2), ("a/b/three", 3)] {
            fs::write(dir.join(file), vec![1; bytes]).unwrap();
        }
        let store = crate::CacheStore::with_dir(base.join("cache")).unwrap();
        let full = scan_blocking(dir.clone()).unwrap();
        store.save(&full).unwrap();
        for force_read_dir in [true, false] {
            for (depth, total) in [(0, 0), (1, 1), (2, 3), (3, 6)] {
                let options = ScanOptions {
                    max_depth: Some(depth),
                    force_read_dir,
                    small_file_threshold: 0,
                    ..Default::default()
                };
                assert!(!ScanOptions {
                    max_depth: Some(depth),
                    ..Default::default()
                }
                .uses_default_index());
                let tree = scan_blocking_with_options(dir.clone(), options.clone()).unwrap();
                assert_eq!(tree.max_depth, Some(depth));
                assert_eq!(tree.node(tree.root).apparent_size, total);
                assert_eq!(tree.node(tree.root).file_count, depth as u64);
                assert_eq!(tree.skipped_errors, 0);
                assert_eq!(tree.skipped_roots.is_empty(), depth >= 3);
                assert!(store.save(&tree).is_err());
                if depth >= 1 {
                    let folder = tree.find_path(&dir.join("a")).unwrap();
                    assert!(!tree.can_review(folder));
                    assert!(tree.can_review(tree.find_path(&dir.join("one")).unwrap()));
                    let fresh = rescan_subtree_with_options(&tree, folder, options).unwrap();
                    assert_eq!(fresh.node(fresh.root).apparent_size, total);
                    let complete = rescan_subtree(&tree, folder).unwrap();
                    assert_eq!(complete.max_depth, None);
                    assert_eq!(complete.node(complete.root).apparent_size, 6);
                }
            }
        }
        assert_eq!(store.load(&dir).unwrap().tree.max_depth, None);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn hidden_export_policy_survives_cache_and_marks_mixed_rescans() {
        use crate::SizeMode;
        let base = std::env::temp_dir().join(format!("space-hidden-export-{}", std::process::id()));
        let root = base.join("data");
        fs::create_dir_all(root.join("a")).unwrap();
        fs::write(root.join("a/.inside"), b"test").unwrap();
        fs::write(root.join(".outside"), b"test").unwrap();
        let cache = crate::CacheStore::with_dir(base.join("cache")).unwrap();
        let tree = scan_path_with_options(&root, ScanProfile::Full.options())
            .wait_with(|_| {})
            .unwrap();
        assert_eq!(tree.include_hidden, Some(true));
        cache.save(&tree).unwrap();
        let saved = cache.load(&root).unwrap().tree;
        assert_eq!(saved.include_hidden, Some(true));
        let id = saved.find_path(&root.join("a")).unwrap();
        let mixed = rescan_subtree_with_options(&saved, id, ScanProfile::Quick.options()).unwrap();
        assert_eq!(mixed.include_hidden, None);
        let quick =
            rescan_subtree_with_options(&mixed, mixed.root, ScanProfile::Quick.options()).unwrap();
        let deep =
            rescan_subtree_with_options(&saved, saved.root, ScanProfile::Deep.options()).unwrap();
        for (tree, expected) in [(&mixed, None), (&quick, Some(false)), (&deep, Some(true))] {
            for text in [
                crate::export::json_full(tree).unwrap(),
                crate::export::json_shallow(tree, tree.root, SizeMode::OnDisk, 0),
            ] {
                let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
                assert_eq!(
                    doc.get("include_hidden"),
                    Some(&serde_json::json!(expected))
                );
            }
        }
        let doc: serde_json::Value = serde_json::from_str(&crate::export::json_shallow(
            &deep,
            deep.root,
            SizeMode::OnDisk,
            0,
        ))
        .unwrap();
        let children = doc["children"].as_array().unwrap();
        assert!(children
            .iter()
            .any(|n| n["name"] == ".outside" && n["hidden"] == true));
        assert!(children
            .iter()
            .any(|n| n["name"] == "a" && n["hidden"] == false));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn profile_rollups_and_hidden_paths_are_distinct() {
        let dir = std::env::temp_dir().join(format!("space-profiles-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("small.txt"), b"abc").unwrap();
        fs::write(dir.join(".hidden"), b"12345").unwrap();
        fs::write(dir.join("large.bin"), vec![1; 1024 * 1024]).unwrap();
        for profile in ScanProfile::ALL {
            let opts = profile.options();
            assert_eq!(opts.uses_default_index(), profile == ScanProfile::Full);
            let tree = scan_blocking_with_options(dir.clone(), opts).unwrap();
            let names: Vec<_> = tree.nodes.iter().map(|n| n.name.as_str()).collect();
            assert_eq!(names.contains(&"large.bin"), profile != ScanProfile::Quick);
            assert_eq!(names.contains(&"small.txt"), profile == ScanProfile::Deep);
            assert_eq!(names.contains(&".hidden"), profile == ScanProfile::Deep);
            assert_eq!(
                tree.node(tree.root).apparent_size,
                1024 * 1024 + if profile == ScanProfile::Quick { 3 } else { 8 }
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn paused_scan_holds_workers_and_can_resume_or_cancel() {
        let dir = std::env::temp_dir().join(format!("space-scan-pause-{}", std::process::id()));
        fs::create_dir_all(dir.join("folder")).unwrap();
        fs::write(dir.join("folder/my.bin"), [1; 8192]).unwrap();
        for force_read_dir in [false, true] {
            for cancel in [false, true] {
                let pause = Arc::new(pause::Pause::default());
                pause.set(true);
                let handle = scan_controlled(
                    dir.clone(),
                    ScanOptions {
                        force_read_dir,
                        threads: Some(4),
                        ..Default::default()
                    },
                    Arc::default(),
                    pause,
                );
                handle.pause();
                assert!(handle.is_paused());
                assert!(matches!(
                    handle.events.recv_timeout(Duration::from_millis(100)),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout)
                ));
                if cancel {
                    handle.cancel();
                } else {
                    handle.resume();
                }
                assert!(!handle.is_paused());
                loop {
                    match handle.events.recv_timeout(Duration::from_secs(5)).unwrap() {
                        ScanEvent::Progress(_) => continue,
                        ScanEvent::Done(tree) => {
                            assert!(!cancel);
                            assert_eq!(tree.node(tree.root).apparent_size, 8192);
                            break;
                        }
                        ScanEvent::Cancelled => {
                            assert!(cancel);
                            break;
                        }
                        ScanEvent::Error(e) => panic!("{e}"),
                    }
                }
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn scans_nested_tree_and_sums_sizes() {
        let dir = std::env::temp_dir().join(format!("space-scanner-ws-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::create_dir_all(dir.join("c")).unwrap();
        fs::File::create(dir.join("a/b/file.bin"))
            .unwrap()
            .write_all(&[0u8; 1024])
            .unwrap();
        fs::File::create(dir.join("c/x.bin"))
            .unwrap()
            .write_all(&[2u8; 2048])
            .unwrap();
        fs::File::create(dir.join("root.txt"))
            .unwrap()
            .write_all(&[1u8; 512])
            .unwrap();

        let handle = scan_path(&dir);
        let tree = loop {
            match handle.events.recv_timeout(Duration::from_secs(30)) {
                Ok(ScanEvent::Done(t)) => break t,
                Ok(ScanEvent::Progress(_)) => continue,
                Ok(ScanEvent::Cancelled) => panic!("cancelled"),
                Ok(ScanEvent::Error(e)) => panic!("{e}"),
                Err(e) => panic!("timeout/recv: {e}"),
            }
        };

        assert!(tree.total_size() >= 1536 + 2048);
        assert!(tree.item_count >= 5);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn hardlinks_counted_once_on_disk() {
        let dir = std::env::temp_dir().join(format!("space-scanner-hl2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.bin");
        let b = dir.join("b.bin");
        fs::File::create(&a)
            .unwrap()
            .write_all(&[7u8; 4096])
            .unwrap();
        let _ = fs::remove_file(&b);
        std::fs::hard_link(&a, &b).unwrap();

        let handle = scan_path(&dir);
        let tree = loop {
            match handle.events.recv_timeout(Duration::from_secs(30)) {
                Ok(ScanEvent::Done(t)) => break t,
                Ok(ScanEvent::Progress(_)) => continue,
                Ok(ScanEvent::Cancelled) => panic!("cancelled"),
                Ok(ScanEvent::Error(e)) => panic!("{e}"),
                Err(e) => panic!("{e}"),
            }
        };

        assert!(tree.node(tree.root).allocated_size < 4096 * 2);
        assert_eq!(tree.hardlink_candidates, 2);
        assert!(tree.hardlinks_deduped >= 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn hardlink_dag_ownership_is_deterministic_across_parallel_workers() {
        let dir = std::env::temp_dir().join(format!("space-scanner-hl-dag-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("alpha")).unwrap();
        fs::create_dir_all(dir.join("mid")).unwrap();
        fs::create_dir_all(dir.join("zeta")).unwrap();

        let payload = vec![5u8; (SMALL_FILE_THRESHOLD as usize) + 4096];
        let alpha = dir.join("alpha/link.bin");
        fs::write(&alpha, &payload).unwrap();
        fs::hard_link(&alpha, dir.join("mid/link.bin")).unwrap();
        fs::hard_link(&alpha, dir.join("zeta/link.bin")).unwrap();

        let link_sizes = |threads: usize| {
            let tree = scan_blocking_with_options(
                dir.clone(),
                ScanOptions {
                    threads: Some(threads),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(tree.hardlink_candidates, 3);
            assert_eq!(tree.hardlinks_deduped, 2);
            let mut out = Vec::new();
            for folder in ["alpha", "mid", "zeta"] {
                let d_id = tree
                    .children(tree.root)
                    .iter()
                    .copied()
                    .find(|id| tree.node(*id).name == folder)
                    .unwrap();
                let f_id = tree
                    .children(d_id)
                    .iter()
                    .copied()
                    .find(|id| tree.node(*id).name == "link.bin")
                    .unwrap();
                out.push((folder, tree.node(f_id).allocated_size));
            }
            out
        };

        let baseline = link_sizes(1);
        assert!(baseline[0].1 > 0);
        assert_eq!(baseline[1].1, 0);
        assert_eq!(baseline[2].1, 0);
        for _ in 0..4 {
            assert_eq!(link_sizes(8), baseline);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dir_visit_dag_rejects_revisited_directory_inodes() {
        let dag = DirVisitDag::new(Some((1, 100)));
        assert!(!dag.visit(1, 100));
        assert!(dag.visit(1, 101));
        assert!(!dag.visit(1, 101));
        assert!(dag.visit(2, 100));
    }

    #[test]
    fn parallel_scan_preserves_hierarchy_and_exact_totals() {
        let dir = std::env::temp_dir().join(format!("space-scanner-ids-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut apparent = 0;
        let mut allocated = 0;
        for i in 0..64 {
            // Decomposed Unicode names must not create duplicate directories
            // when workers emit parent and child records in different orders.
            let leaf = dir.join(format!("e\u{301}-{i}/nested/empty"));
            fs::create_dir_all(&leaf).unwrap();
            for (name, size) in [("small", 17), ("large", SMALL_FILE_THRESHOLD + 1)] {
                let path = leaf.parent().unwrap().join(name);
                fs::File::create(&path).unwrap().set_len(size).unwrap();
                let meta = fs::metadata(&path).unwrap();
                apparent += meta.len();
                allocated += allocated_bytes(&meta);
            }
        }
        for _ in 0..3 {
            let tree = scan_blocking(dir.clone()).unwrap();
            assert_eq!(tree.node(tree.root).file_count, 128);
            assert_eq!(tree.node(tree.root).apparent_size, apparent);
            assert_eq!(tree.node(tree.root).allocated_size, allocated);
            assert_eq!(tree.nodes.len(), 1 + 64 * 5);
            assert_eq!(tree.children(tree.root).len(), 64);
            for (i, node) in tree.nodes.iter().enumerate() {
                for &child in &node.children {
                    assert_eq!(tree.node(child).parent, Some(NodeId(i as u32)));
                }
                if node.is_dir {
                    assert_eq!(
                        node.file_count,
                        node.children
                            .iter()
                            .map(|&id| tree.node(id).file_count)
                            .sum::<u64>()
                    );
                    assert_eq!(
                        node.apparent_size,
                        node.children
                            .iter()
                            .map(|&id| tree.node(id).apparent_size)
                            .sum::<u64>()
                    );
                }
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn soft_links_are_not_duplicate_candidates() {
        let dir = std::env::temp_dir().join(format!(
            "space-dup-links-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        for part in ["a", "b", "c"] {
            fs::create_dir_all(dir.join(part)).unwrap();
        }
        std::os::unix::fs::symlink(dir.join("a/same.bin"), dir.join("c/same.bin")).unwrap();
        for (len, options) in [
            (
                4096,
                ScanOptions {
                    small_file_threshold: 0,
                    ..Default::default()
                },
            ),
            (SMALL_FILE_THRESHOLD as usize + 4096, ScanOptions::default()),
        ] {
            for part in ["a", "b"] {
                fs::write(dir.join(part).join("same.bin"), vec![1; len]).unwrap();
            }
            let tree = scan_blocking_with_options(dir.clone(), options).unwrap();
            let groups = tree.duplicate_name_size(tree.root, crate::SizeMode::Apparent, 1, 10);
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].nodes.len(), 2);
            assert!(groups[0].nodes.iter().all(|&id| tree
                .fs_path(id)
                .symlink_metadata()
                .unwrap()
                .is_file()));
            assert!(dir.join("c/same.bin").is_symlink());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlink_cycles_and_excluded_directories() {
        let dir = std::env::temp_dir().join(format!("space-scanner-skip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".Trash")).unwrap();
        fs::write(dir.join(".Trash/ignored"), b"ignored").unwrap();
        fs::write(dir.join("kept"), b"kept").unwrap();
        std::os::unix::fs::symlink(&dir, dir.join("cycle")).unwrap();
        let tree = scan_blocking(dir.clone()).unwrap();
        assert_eq!(tree.node(tree.root).file_count, 1);
        assert_eq!(tree.node(tree.root).apparent_size, 4);
        assert_eq!(tree.nodes.len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn incremental_rescan_replaces_only_the_selected_subtree() {
        let dir =
            std::env::temp_dir().join(format!("space-scanner-incremental-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join("b")).unwrap();
        fs::write(dir.join("a/one"), b"1").unwrap();
        fs::write(dir.join("b/one"), b"1").unwrap();

        let tree = scan_blocking(dir.clone()).unwrap();
        let a = tree
            .children(tree.root)
            .iter()
            .copied()
            .find(|id| tree.node(*id).name == "a")
            .unwrap();
        fs::write(dir.join("a/two"), b"22").unwrap();
        let rescanned = rescan_subtree(&tree, a).unwrap();

        let rescanned_a = rescanned
            .children(rescanned.root)
            .iter()
            .copied()
            .find(|id| rescanned.node(*id).name == "a")
            .unwrap();
        assert_eq!(rescanned.node(rescanned_a).file_count, 2);
        assert_eq!(rescanned.node(rescanned.root).file_count, 3);
        assert_eq!(rescanned.nodes.len() as u64, rescanned.item_count);
        let stop = Arc::new(AtomicBool::new(false));
        let next =
            rescan_subtree_cancellable(&tree, a, ScanOptions::default(), stop.clone()).unwrap();
        assert_eq!(next.node(next.root).file_count, 3);
        assert!(
            !stop.load(Ordering::Relaxed),
            "finished scan was marked cancelled"
        );
        let missing = dir.join("absent");
        assert!(
            scan_with_stop(missing, ScanOptions::default(), stop.clone())
                .wait()
                .is_err()
        );
        assert!(
            !stop.load(Ordering::Relaxed),
            "failed scan was marked cancelled"
        );
        let abandoned = scan_with_stop(dir.clone(), ScanOptions::default(), stop.clone());
        drop(abandoned);
        assert!(
            stop.load(Ordering::Relaxed),
            "abandoned scan did not cancel"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn incremental_rescan_falls_back_when_hardlinks_require_global_dedupe() {
        let dir = std::env::temp_dir().join(format!(
            "space-scanner-incremental-hardlink-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join("b")).unwrap();
        fs::write(dir.join("a/one"), b"1").unwrap();
        fs::write(dir.join("b/link-one"), b"linked").unwrap();
        fs::hard_link(dir.join("b/link-one"), dir.join("b/link-two")).unwrap();

        let tree = scan_blocking(dir.clone()).unwrap();
        assert!(tree.hardlink_candidates > 0);
        let a = tree
            .children(tree.root)
            .iter()
            .copied()
            .find(|id| tree.node(*id).name == "a")
            .unwrap();
        // This outside-subtree change is observed only by the exact full-scan
        // fallback required for global hardlink ownership.
        fs::write(dir.join("b/new"), b"new").unwrap();
        let rescanned = rescan_subtree(&tree, a).unwrap();
        assert_eq!(rescanned.node(rescanned.root).file_count, 4);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn bulk_and_read_dir_produce_identical_trees() {
        let dir =
            std::env::temp_dir().join(format!("space-scanner-bulk-parity-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("nested/sub")).unwrap();
        fs::create_dir_all(dir.join("empty")).unwrap();
        fs::write(dir.join("nested/small.txt"), b"hello").unwrap();
        fs::write(dir.join("nested/large.bin"), vec![7u8; 600 * 1024]).unwrap();
        fs::write(dir.join(".hidden"), vec![9u8; 600 * 1024]).unwrap();
        fs::hard_link(
            dir.join("nested/large.bin"),
            dir.join("nested/sub/large-link.bin"),
        )
        .unwrap();
        std::os::unix::fs::symlink(dir.join("nested"), dir.join("sym-dir")).unwrap();

        let bulk = scan_blocking_with_options(
            dir.clone(),
            ScanOptions {
                force_read_dir: false,
                ..Default::default()
            },
        )
        .unwrap();
        let fallback = scan_blocking_with_options(
            dir.clone(),
            ScanOptions {
                force_read_dir: true,
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(bulk.item_count, fallback.item_count);
        assert_eq!(bulk.total_size(), fallback.total_size());
        assert_eq!(
            bulk.total_size_mode(crate::tree::SizeMode::Apparent),
            fallback.total_size_mode(crate::tree::SizeMode::Apparent)
        );
        assert_eq!(bulk.hardlink_candidates, fallback.hardlink_candidates);
        assert_eq!(bulk.hardlinks_deduped, fallback.hardlinks_deduped);

        let snapshot = |t: &SpaceTree| {
            let mut rows: Vec<_> = (0..t.nodes.len())
                .map(|i| {
                    let id = NodeId(i as u32);
                    let n = t.node(id);
                    let path = t.path_string(id);
                    let alloc = if path.contains("large") {
                        None
                    } else {
                        Some(n.allocated_size)
                    };
                    (
                        path,
                        n.name.clone(),
                        n.is_dir,
                        n.synthetic,
                        n.apparent_size,
                        alloc,
                        n.file_count,
                        n.mtime_unix,
                    )
                })
                .collect();
            rows.sort();
            rows
        };
        assert_eq!(snapshot(&bulk), snapshot(&fallback));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_options_exclude_names_and_skip_hidden_record_skipped_roots() {
        let dir = std::env::temp_dir().join(format!("space-scanner-opts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("node_modules/pkg/big.js"), vec![1u8; 600 * 1024]).unwrap();
        fs::write(dir.join(".secret"), vec![2u8; 600 * 1024]).unwrap();
        fs::write(dir.join("src/main.rs"), vec![3u8; 600 * 1024]).unwrap();

        let opts = ScanOptions {
            skip_hidden: true,
            exclude_names: vec!["node_modules".into()],
            ..Default::default()
        };
        let tree = scan_blocking_with_options(dir.clone(), opts).unwrap();
        assert_eq!(tree.node(tree.root).file_count, 1);
        assert!(tree
            .skipped_roots
            .iter()
            .any(|p| p.ends_with("node_modules")));
        assert!(tree.skipped_roots.iter().any(|p| p.ends_with(".secret")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_expectation_counts_files_instead_of_rollups() {
        let root = std::env::temp_dir().join(format!("space-expected-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for i in 0..9 {
            fs::write(root.join(i.to_string()), b"1").unwrap();
        }
        let store = crate::cache::CacheStore::with_dir(root.with_extension("cache")).unwrap();
        let mut tree = scan_blocking(root.clone()).unwrap();
        assert_eq!(tree.item_count, 2);
        store.save(&tree).unwrap();
        let hint = store.peek_meta(&root).unwrap().file_count;
        assert_eq!(hint, Some(9));
        fs::write(root.join("extra"), b"2").unwrap();
        let mut progress = None;
        scan_path_with_expect(root.clone(), hint)
            .wait_with(|p| progress = Some(p))
            .unwrap();
        let p = progress.unwrap();
        assert_eq!((p.files_seen, p.expected_items), (10, Some(9)));
        tree.skipped_errors = 1;
        assert_eq!(store.save(&tree).unwrap().file_count, None);
        fs::remove_dir_all(store.dir()).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn denied_directory_is_distinct_from_empty_and_recovers_on_refresh() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = std::env::temp_dir().join(format!("space-denied-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let denied = root.join("parent/denied");
        fs::create_dir_all(&denied).unwrap();
        fs::create_dir(root.join("empty")).unwrap();
        fs::write(denied.join("file"), b"x").unwrap();
        let store = crate::cache::CacheStore::with_dir(root.with_extension("index")).unwrap();
        for force_read_dir in [false, true] {
            fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
            let inaccessible = fs::read_dir(&denied).is_err();
            let result = scan_blocking_with_options(
                root.clone(),
                ScanOptions {
                    force_read_dir,
                    ..Default::default()
                },
            );
            fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
            if !inaccessible {
                continue;
            } // A privileged process can bypass mode bits.
            let tree = result.unwrap();
            let id = tree.find_path(&denied).unwrap();
            assert!(tree.node(id).permission_denied);
            assert!(!tree.node(id).can_review());
            assert!(tree.node(tree.root).permission_denied);
            assert!(tree
                .node(tree.find_path(&root.join("empty")).unwrap())
                .can_review());
            store.save(&tree).unwrap();
            let saved = store.load(&root).unwrap().tree;
            assert!(saved.node(id).permission_denied);
            let fresh = rescan_subtree(&saved, id).unwrap();
            assert!(!fresh.node(fresh.root).permission_denied);
            assert_eq!(fresh.skipped_errors, 0);
            assert_eq!(fresh.node(fresh.root).file_count, 1);
        }
        fs::remove_dir_all(store.dir()).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exclusion_globs_prune_files_dirs_and_invalid_patterns_fail() {
        let root = std::env::temp_dir().join(format!("space-globs-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for path in [
            "a.tmp",
            "x/b.tmp",
            "x/a.js",
            "x/sub/b.js",
            "x/sub/build-1/out",
            "out/build-1/file",
        ] {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"x").unwrap();
        }
        for force_read_dir in [false, true] {
            let mut opts = ScanOptions {
                exclude_globs: vec!["*.tmp".into(), "x/*.js".into(), "x/**/build-?".into()],
                force_read_dir,
                ..Default::default()
            };
            let tree = scan_blocking_with_options(root.clone(), opts.clone()).unwrap();
            assert_eq!(tree.node(tree.root).file_count, 2);
            assert_eq!(tree.skipped_roots.len(), 4);
            assert!(tree.find_path(&root.join("out/build-1")).is_some());
            opts.exclude_globs = vec!["[".into()];
            assert!(scan_blocking_with_options(root.clone(), opts)
                .unwrap_err()
                .contains("invalid exclusion"));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn excluded_prefixes_are_rooted_at_path_components() {
        let dir = std::env::temp_dir().join(format!("space-prefix-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        for path in ["work/cache", "work/cache-old", "other/cache", "absolute"] {
            fs::create_dir_all(dir.join(path)).unwrap();
            fs::write(dir.join(path).join("item"), b"x").unwrap();
        }
        for force_read_dir in [true, false] {
            let opts = ScanOptions {
                exclude_names: vec![
                    "work/cache".into(),
                    dir.join("absolute").display().to_string(),
                ],
                force_read_dir,
                ..Default::default()
            };
            let tree = scan_blocking_with_options(dir.clone(), opts.clone()).unwrap();
            assert_eq!(tree.node(tree.root).file_count, 2);
            assert_eq!(tree.skipped_roots.len(), 2);
            let work = tree.find_path(&dir.join("work")).unwrap();
            let fresh = rescan_subtree_with_options(&tree, work, opts).unwrap();
            assert_eq!(fresh.node(fresh.root).file_count, 2);
            assert!(fresh.find_path(&dir.join("work/cache-old")).is_some());
            assert!(fresh.find_path(&dir.join("other/cache")).is_some());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_root_returns_error_event() {
        let missing =
            std::env::temp_dir().join(format!("space-scanner-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&missing);
        let err = scan_blocking(missing).unwrap_err();
        assert!(err.contains("does not exist"));
    }

    #[test]
    fn raw_nfd_names_round_trip_through_fs_path_find_path_and_rescan() {
        let dir = std::env::temp_dir().join(format!("space-scanner-nfd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let nfd_folder = "re\u{0301}sume\u{0301}";
        let nfc_folder = "résumé";
        let sub = dir.join(nfd_folder);
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("big.bin"), vec![1u8; 600 * 1024]).unwrap();

        let mut tree = scan_blocking(dir.clone()).unwrap();
        let found_nfd = tree.find_path(&sub).expect("find by NFD path");
        let found_nfc = tree
            .find_path(&dir.join(nfc_folder))
            .expect("find by NFC path");
        assert_eq!(found_nfd, found_nfc);
        assert_eq!(tree.node(found_nfd).name, nfc_folder);
        assert!(tree.fs_path(found_nfd).exists());

        // Incremental rescan of an NFD directory must resolve on disk and keep parent sorted.
        let small_sibling = dir.join("aaa");
        fs::create_dir_all(&small_sibling).unwrap();
        fs::write(small_sibling.join("s.bin"), vec![2u8; 600 * 1024]).unwrap();
        tree = scan_blocking(dir.clone()).unwrap();
        let sub_id = tree.find_path(&sub).unwrap();
        fs::write(sub.join("huge.bin"), vec![3u8; 1_500_000]).unwrap();
        let rescanned = rescan_subtree(&tree, sub_id).expect("rescan NFD folder");
        let root_children = rescanned.children(rescanned.root);
        assert_eq!(rescanned.node(root_children[0]).name, nfc_folder);

        // `remove_node` tombstones removed subtree so `largest_entries` never surfaces it.
        let mut pruned = rescanned.clone();
        let target_id = pruned.find_path(&sub).unwrap();
        pruned.remove_node(target_id);
        let top =
            crate::tree::largest_entries(&pruned, crate::tree::SizeMode::OnDisk, 10, true, true);
        assert!(!top.contains(&target_id));
        for id in top {
            assert_ne!(pruned.node(id).name, "huge.bin");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn parse_darwin_name_attr_rejects_underflow_and_oob_offsets() {
        // Negative offset (would wrap without checked check).
        let mut bad_neg = vec![0u8; 32];
        bad_neg[8..12].copy_from_slice(&(-4i32).to_ne_bytes());
        bad_neg[12..16].copy_from_slice(&4u32.to_ne_bytes());
        assert!(reader::parse_darwin_name_attr(&bad_neg, 8).is_none());

        // Offset < 8 overlapping attribute descriptor itself.
        let mut bad_overlap = vec![0u8; 32];
        bad_overlap[8..12].copy_from_slice(&4i32.to_ne_bytes());
        bad_overlap[12..16].copy_from_slice(&4u32.to_ne_bytes());
        assert!(reader::parse_darwin_name_attr(&bad_overlap, 8).is_none());

        // Offset past end of entry.
        let mut bad_oob = vec![0u8; 24];
        bad_oob[8..12].copy_from_slice(&64i32.to_ne_bytes());
        bad_oob[12..16].copy_from_slice(&4u32.to_ne_bytes());
        assert!(reader::parse_darwin_name_attr(&bad_oob, 8).is_none());

        // Valid attribute record at offset 8 -> string at 16.
        let mut ok_buf = vec![0u8; 24];
        ok_buf[8..12].copy_from_slice(&8i32.to_ne_bytes());
        ok_buf[12..16].copy_from_slice(&6u32.to_ne_bytes());
        ok_buf[16..22].copy_from_slice(b"hello\0");
        let (name, next) = reader::parse_darwin_name_attr(&ok_buf, 8).unwrap();
        assert_eq!(name, b"hello");
        assert_eq!(next, 16);
    }
}
