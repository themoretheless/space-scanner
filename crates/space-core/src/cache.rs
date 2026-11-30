use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bincode::Options as _;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::tree::SpaceTree;

const CACHE_MAGIC: &[u8; 8] = b"SPSCACHE";
/// Bump when `SpaceTree` / `Node` on-disk schema changes.
pub const CACHE_VERSION: u32 = 7;
const DEFAULT_MAX_CACHE_ENTRIES: usize = 32;
const LAST_ACCESS_TOUCH_INTERVAL_SECS: u64 = 60;
const MAX_META_BYTES: u64 = 1024 * 1024;
const MAX_COMPRESSED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_DECOMPRESSED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum CacheError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("encode: {0}")]
    Encode(String),
    #[error("decode: {0}")]
    Decode(String),
    #[error("stale or missing cache")]
    Miss,
    #[error("cache directory unavailable")]
    NoDir,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheMeta {
    pub root_path: String,
    pub root_mtime_secs: u64,
    pub scanned_at_unix: u64,
    pub item_count: u64,
    pub total_size: u64,
    #[serde(default)]
    pub last_accessed_unix: u64,
    #[serde(default)]
    pub checksum: [u8; 32],
    #[serde(default)]
    pub payload_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct CacheLoad {
    pub meta: CacheMeta,
    pub tree: SpaceTree,
    /// True when root mtime moved ahead of cached snapshot.
    pub stale: bool,
    /// True when the root path is currently unreachable/offline.
    pub offline: bool,
}

pub struct CacheStore {
    dir: PathBuf,
}

impl Clone for CacheStore {
    fn clone(&self) -> Self {
        Self {
            dir: self.dir.clone(),
        }
    }
}

impl CacheStore {
    pub fn open() -> Result<Self, CacheError> {
        let dir = if let Some(override_dir) =
            std::env::var_os("SPACE_CACHE_DIR").filter(|v| !v.is_empty())
        {
            PathBuf::from(override_dir)
        } else {
            let base = directories::ProjectDirs::from("com", "themoretheless", "SpaceScanner")
                .ok_or(CacheError::NoDir)?;
            let unified = base.cache_dir().join("trees");
            if let Some(legacy_base) =
                directories::ProjectDirs::from("dev", "space", "space-scanner")
            {
                let legacy = legacy_base.cache_dir().join("trees");
                if !unified.exists() && legacy.is_dir() {
                    migrate_legacy_cache_dir(&legacy, &unified);
                }
            }
            unified
        };
        Self::with_dir(dir)
    }

    pub fn with_dir(dir: PathBuf) -> Result<Self, CacheError> {
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn key_for(root: &Path) -> String {
        let canonical = canonicalize_best_effort(root);
        let hash = blake3::hash(canonical.as_os_str().as_encoded_bytes());
        hash.to_hex().to_string()
    }

    fn paths(&self, root: &Path) -> (PathBuf, PathBuf) {
        let key = Self::key_for(root);
        (
            self.dir.join(format!("{key}.meta")),
            self.dir.join(format!("{key}.bin")),
        )
    }

    pub fn peek_meta(&self, root: &Path) -> Option<CacheMeta> {
        let (meta_path, _) = self.paths(root);
        read_meta_bounded(&meta_path).ok()
    }

    /// Load cache even if stale; sets `stale` when root mtime advanced or `offline` when unreachable.
    pub fn load(&self, root: &Path) -> Result<CacheLoad, CacheError> {
        self.load_with_ttl(root, 0)
    }

    /// Load cache enforcing `ttl_days` (`0` = no age limit); auto-deletes corrupt entries.
    pub fn load_with_ttl(&self, root: &Path, ttl_days: u32) -> Result<CacheLoad, CacheError> {
        let (meta_path, bin_path) = self.paths(root);
        if !meta_path.exists() || !bin_path.exists() {
            return Err(CacheError::Miss);
        }

        let mut meta: CacheMeta = match read_meta_bounded(&meta_path) {
            Ok(meta) => meta,
            Err(err) => {
                let _ = self.invalidate(root);
                return Err(err);
            }
        };

        let now = now_unix();
        if ttl_days > 0 && now.saturating_sub(meta.scanned_at_unix) > u64::from(ttl_days) * 86_400 {
            let _ = self.invalidate(root);
            return Err(CacheError::Miss);
        }

        let offline = !root.exists();
        let stale = if offline {
            false
        } else {
            let current_mtime = path_mtime_secs(root).unwrap_or(0);
            current_mtime > meta.root_mtime_secs
        };

        let tree = match read_and_validate_tree(&bin_path, &meta.checksum, meta.payload_bytes) {
            Ok(tree) => tree,
            Err(err) => {
                // Re-read `.meta` once in case a concurrent `save()` replaced
                // `.bin` first and `.meta` right after we read `.meta`.
                if let Ok(newer_meta) = read_meta_bounded(&meta_path) {
                    if newer_meta.checksum != meta.checksum
                        || newer_meta.payload_bytes != meta.payload_bytes
                    {
                        if let Ok(tree) = read_and_validate_tree(
                            &bin_path,
                            &newer_meta.checksum,
                            newer_meta.payload_bytes,
                        ) {
                            meta = newer_meta;
                            return Ok(CacheLoad {
                                meta,
                                tree,
                                stale,
                                offline,
                            });
                        }
                    }
                }
                let _ = self.invalidate(root);
                return Err(err);
            }
        };

        if now.saturating_sub(meta.last_accessed_unix) >= LAST_ACCESS_TOUCH_INTERVAL_SECS {
            meta.last_accessed_unix = now;
            let _ = write_meta_atomic(&meta_path, &meta);
        }

        Ok(CacheLoad {
            meta,
            tree,
            stale,
            offline,
        })
    }

    pub fn load_if_fresh(&self, root: &Path) -> Result<(CacheMeta, SpaceTree), CacheError> {
        let loaded = self.load(root)?;
        if loaded.stale {
            return Err(CacheError::Miss);
        }
        Ok((loaded.meta, loaded.tree))
    }

    pub fn save(&self, tree: &SpaceTree) -> Result<CacheMeta, CacheError> {
        let root = Path::new(&tree.root_path);
        let (meta_path, bin_path) = self.paths(root);

        let tmp_bin = unique_tmp_path(&bin_path, "bin");
        let mut tmp_guard = TmpFileGuard::new(&tmp_bin);
        let (checksum, payload_bytes) = {
            let f = open_private_tmp(&tmp_bin)?;
            let mut hw = HashingWriter::new(f);
            hw.write_all(CACHE_MAGIC)?;
            hw.write_all(&CACHE_VERSION.to_le_bytes())?;
            {
                let mut encoder = zstd::stream::write::Encoder::new(&mut hw, 3)
                    .map_err(|e| CacheError::Encode(e.to_string()))?;
                bincode::serialize_into(&mut encoder, tree)
                    .map_err(|e| CacheError::Encode(e.to_string()))?;
                encoder
                    .finish()
                    .map_err(|e| CacheError::Encode(e.to_string()))?;
            }
            let (f, checksum, payload_bytes) = hw.finish();
            f.sync_all()?;
            (checksum, payload_bytes)
        };
        fs::rename(&tmp_bin, &bin_path)?;
        tmp_guard.disarm();

        let now = now_unix();
        let meta = CacheMeta {
            root_path: tree.root_path.clone(),
            root_mtime_secs: path_mtime_secs(root).unwrap_or(0),
            scanned_at_unix: tree.scanned_at_unix,
            item_count: tree.item_count,
            total_size: tree.total_size(),
            last_accessed_unix: now,
            checksum,
            payload_bytes,
        };
        write_meta_atomic(&meta_path, &meta)?;
        let _ = self.evict_lru_keeping(DEFAULT_MAX_CACHE_ENTRIES, Some(&meta_path));

        Ok(meta)
    }

    pub fn invalidate(&self, root: &Path) -> Result<(), CacheError> {
        let (meta_path, bin_path) = self.paths(root);
        let _ = fs::remove_file(meta_path);
        let _ = fs::remove_file(bin_path);
        Ok(())
    }

    pub fn list_recent(&self) -> Result<Vec<CacheMeta>, CacheError> {
        let mut out = Vec::new();
        if !self.dir.exists() {
            return Ok(out);
        }
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("meta") {
                continue;
            }
            if let Ok(meta) = read_meta_bounded(&path) {
                out.push(meta);
            }
        }
        out.sort_by_key(|meta| std::cmp::Reverse(meta.scanned_at_unix));
        Ok(out)
    }

    pub fn wipe_all(&self) -> Result<usize, CacheError> {
        if !self.dir.exists() {
            return Ok(0);
        }
        let mut removed = 0usize;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("meta") {
                removed += 1;
            }
            let _ = fs::remove_file(path);
        }
        Ok(removed)
    }

    pub fn prune_ttl(&self, ttl_days: u32) -> Result<usize, CacheError> {
        if ttl_days == 0 || !self.dir.exists() {
            return Ok(0);
        }
        let cutoff = now_unix().saturating_sub(u64::from(ttl_days).saturating_mul(86_400));
        let mut removed = 0usize;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("meta") {
                continue;
            }
            let expired = read_meta_bounded(&path)
                .ok()
                .is_none_or(|m| m.scanned_at_unix < cutoff);
            if expired {
                remove_cache_pair(&path);
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn evict_lru(&self, max_entries: usize) -> Result<usize, CacheError> {
        self.evict_lru_keeping(max_entries, None)
    }

    /// Evicts oldest cache entries down to `max_entries`, protecting `keep_meta`.
    pub fn evict_lru_keeping(
        &self,
        max_entries: usize,
        keep_meta: Option<&Path>,
    ) -> Result<usize, CacheError> {
        let mut entries = collect_cache_entries(&self.dir)?;
        if entries.len() <= max_entries {
            return Ok(0);
        }
        entries.sort_by_key(|e| {
            let kept = keep_meta.is_some_and(|k| e.meta_path == k);
            std::cmp::Reverse((kept, e.stamp))
        });
        let mut evicted = 0usize;
        for item in entries.into_iter().skip(max_entries) {
            remove_cache_pair(&item.meta_path);
            evicted += 1;
        }
        Ok(evicted)
    }

    /// Returns total on-disk bytes currently stored inside the cache directory.
    pub fn total_bytes(&self) -> Result<u64, CacheError> {
        if !self.dir.exists() {
            return Ok(0);
        }
        let mut total = 0u64;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
        Ok(total)
    }

    /// Evicts oldest entries until total cache directory usage fits within `max_bytes`.
    pub fn evict_to_budget(&self, max_bytes: u64) -> Result<usize, CacheError> {
        let mut total = self.total_bytes()?;
        if total <= max_bytes {
            return Ok(0);
        }
        let mut entries = collect_cache_entries(&self.dir)?;
        entries.sort_by_key(|e| e.stamp);
        let mut evicted = 0usize;
        for item in entries {
            if total <= max_bytes {
                break;
            }
            remove_cache_pair(&item.meta_path);
            total = total.saturating_sub(item.pair_bytes);
            evicted += 1;
        }
        Ok(evicted)
    }
}

struct CacheEntryRecord {
    stamp: u64,
    meta_path: PathBuf,
    pair_bytes: u64,
}

fn collect_cache_entries(dir: &Path) -> Result<Vec<CacheEntryRecord>, CacheError> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("meta") {
            continue;
        }
        let bin_path = path.with_extension("bin");
        let stamp = read_meta_bounded(&path)
            .ok()
            .map_or(0, |m| m.last_accessed_unix.max(m.scanned_at_unix));
        let meta_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let bin_len = fs::metadata(&bin_path).map(|m| m.len()).unwrap_or(0);
        entries.push(CacheEntryRecord {
            stamp,
            meta_path: path,
            pair_bytes: meta_len.saturating_add(bin_len),
        });
    }
    Ok(entries)
}

fn remove_cache_pair(meta_path: &Path) {
    let bin_path = meta_path.with_extension("bin");
    let _ = fs::remove_file(meta_path);
    let _ = fs::remove_file(bin_path);
}

struct TmpFileGuard<'a> {
    path: &'a Path,
    armed: bool,
}

impl<'a> TmpFileGuard<'a> {
    fn new(path: &'a Path) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TmpFileGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(self.path);
        }
    }
}

struct HashingWriter<W> {
    inner: W,
    hasher: blake3::Hasher,
    bytes: u64,
}

impl<W: Write> HashingWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            hasher: blake3::Hasher::new(),
            bytes: 0,
        }
    }

    fn finish(self) -> (W, [u8; 32], u64) {
        (self.inner, *self.hasher.finalize().as_bytes(), self.bytes)
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.hasher.update(&buf[..written]);
        self.bytes = self.bytes.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn read_meta_bounded(meta_path: &Path) -> Result<CacheMeta, CacheError> {
    let f = fs::File::open(meta_path)?;
    let len = f.metadata()?.len();
    if len > MAX_META_BYTES {
        return Err(CacheError::Decode("meta exceeds size limit".into()));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    f.take(MAX_META_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_META_BYTES {
        return Err(CacheError::Decode("meta exceeds size limit".into()));
    }
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .allow_trailing_bytes()
        .with_limit(MAX_META_BYTES)
        .deserialize(&bytes)
        .map_err(|e| CacheError::Decode(e.to_string()))
}

fn read_and_validate_tree(
    bin_path: &Path,
    expected_checksum: &[u8; 32],
    expected_bytes: u64,
) -> Result<SpaceTree, CacheError> {
    if !(12..=MAX_COMPRESSED_BYTES).contains(&expected_bytes) {
        return Err(CacheError::Decode("invalid payload length".into()));
    }
    let mut file = fs::File::open(bin_path)?;
    let actual_len = file.metadata()?.len();
    if actual_len != expected_bytes {
        return Err(CacheError::Decode("payload length mismatch".into()));
    }

    // Verify header + BLAKE3 digest BEFORE handing bytes to zstd / bincode so
    // corrupted or crafted length prefixes can never trigger huge allocations.
    let mut header = [0u8; 12];
    file.read_exact(&mut header)?;
    if &header[..8] != CACHE_MAGIC {
        return Err(CacheError::Decode("bad magic".into()));
    }
    let ver = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    if ver != CACHE_VERSION {
        return Err(CacheError::Decode("version mismatch".into()));
    }

    let mut hasher = blake3::Hasher::new();
    hasher.update(&header);
    let mut hashed_bytes = 12u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hashed_bytes = hashed_bytes.saturating_add(n as u64);
        if hashed_bytes > expected_bytes {
            return Err(CacheError::Decode("payload length mismatch".into()));
        }
        hasher.update(&buf[..n]);
    }
    if hashed_bytes != expected_bytes || hasher.finalize().as_bytes() != expected_checksum {
        return Err(CacheError::Decode("checksum mismatch".into()));
    }

    file.seek(SeekFrom::Start(12))?;
    let tree: SpaceTree = {
        let decoder = zstd::stream::read::Decoder::new(file)
            .map_err(|e| CacheError::Decode(e.to_string()))?;
        let mut bounded = decoder.take(MAX_DECOMPRESSED_BYTES);
        bincode::DefaultOptions::new()
            .with_fixint_encoding()
            .allow_trailing_bytes()
            .with_limit(MAX_DECOMPRESSED_BYTES)
            .deserialize_from(&mut bounded)
            .map_err(|e| CacheError::Decode(e.to_string()))?
    };
    tree.validate()
        .map_err(|msg| CacheError::Decode(msg.into()))?;
    Ok(tree)
}

fn unique_tmp_path(target: &Path, kind: &str) -> PathBuf {
    let seq = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = target
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("cache");
    target.with_file_name(format!("{stem}.{kind}.{}.{seq}.tmp", std::process::id()))
}

fn open_private_tmp(path: &Path) -> std::io::Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

fn migrate_legacy_cache_dir(legacy: &Path, unified: &Path) {
    if let Some(parent) = unified.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::rename(legacy, unified).is_ok() {
        return;
    }
    if fs::create_dir_all(unified).is_err() {
        return;
    }
    let Ok(rd) = fs::read_dir(legacy) else {
        return;
    };
    for entry in rd.flatten() {
        let src = entry.path();
        if let Some(name) = src.file_name() {
            let dst = unified.join(name);
            if !dst.exists() {
                let _ = fs::copy(&src, &dst);
            }
        }
    }
}

fn write_meta_atomic(meta_path: &Path, meta: &CacheMeta) -> Result<(), CacheError> {
    let bytes = bincode::serialize(meta).map_err(|e| CacheError::Encode(e.to_string()))?;
    let tmp = unique_tmp_path(meta_path, "meta");
    let mut tmp_guard = TmpFileGuard::new(&tmp);
    {
        let mut f = open_private_tmp(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, meta_path)?;
    tmp_guard.disarm();
    Ok(())
}

fn canonicalize_best_effort(path: &Path) -> PathBuf {
    if let Ok(c) = path.canonicalize() {
        return c;
    }
    let mut missing = Vec::new();
    let mut cur = Some(path);
    while let Some(p) = cur {
        if let Ok(canon) = p.canonicalize() {
            let mut out = canon;
            for part in missing.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        if let Some(name) = p.file_name() {
            missing.push(name.to_os_string());
        } else {
            break;
        }
        cur = p.parent();
    }
    path.to_path_buf()
}

fn path_mtime_secs(path: &Path) -> Option<u64> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Node, NodeId};

    fn sample_tree(root: &Path, scanned_at_unix: u64) -> SpaceTree {
        SpaceTree {
            root_path: root.to_string_lossy().into_owned(),
            nodes: vec![Node {
                name: "root".into(),
                apparent_size: 7,
                allocated_size: 8,
                file_count: 1,
                is_dir: true,
                synthetic: false,
                mtime_unix: 100,
                children: Vec::new(),
                parent: None,
            }],
            root: NodeId(0),
            scanned_at_unix,
            item_count: 1,
            skipped_errors: 0,
            hardlink_candidates: 0,
            hardlinks_deduped: 0,
            skipped_roots: Vec::new(),
            raw_root_bytes: None,
            raw_names: std::collections::HashMap::new(),
        }
    }

    fn temp_base(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "space-cache-{name}-{}-{unique}",
            std::process::id()
        ))
    }

    #[test]
    fn streaming_cache_round_trip_preserves_tree() {
        let base = temp_base("stream");
        let root = base.join("root");
        let cache_dir = base.join("cache");
        fs::create_dir_all(&root).unwrap();
        let store = CacheStore::with_dir(cache_dir).unwrap();
        let tree = sample_tree(&root, 123);

        store.save(&tree).unwrap();
        let loaded = store.load(&root).unwrap();
        assert_eq!(loaded.tree.root_path, tree.root_path);
        assert_eq!(loaded.tree.total_size(), 8);
        assert_eq!(loaded.tree.item_count, 1);
        assert_eq!(loaded.meta.scanned_at_unix, 123);
        assert!(!loaded.offline);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn corrupt_entry_is_auto_deleted_and_offline_root_flags_offline() {
        let base = temp_base("corrupt");
        let root = base.join("root");
        let cache_dir = base.join("cache");
        fs::create_dir_all(&root).unwrap();
        let store = CacheStore::with_dir(cache_dir).unwrap();
        store.save(&sample_tree(&root, now_unix())).unwrap();

        let (meta_path, bin_path) = store.paths(&root);
        fs::write(&bin_path, b"NOT_VALID_CACHE").unwrap();
        assert!(matches!(store.load(&root), Err(CacheError::Decode(_))));
        assert!(!meta_path.exists());
        assert!(!bin_path.exists());

        store.save(&sample_tree(&root, now_unix())).unwrap();
        fs::remove_dir_all(&root).unwrap();
        let loaded = store.load(&root).unwrap();
        assert!(loaded.offline);
        assert!(!loaded.stale);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn ttl_eviction_lru_and_wipe_all_work() {
        let base = temp_base("evict");
        let cache_dir = base.join("cache");
        let store = CacheStore::with_dir(cache_dir).unwrap();

        let r1 = base.join("r1");
        let r2 = base.join("r2");
        let r3 = base.join("r3");
        for r in [&r1, &r2, &r3] {
            fs::create_dir_all(r).unwrap();
        }
        store.save(&sample_tree(&r1, 1)).unwrap();
        store.save(&sample_tree(&r2, now_unix())).unwrap();
        store.save(&sample_tree(&r3, now_unix())).unwrap();

        assert!(matches!(store.load_with_ttl(&r1, 1), Err(CacheError::Miss)));
        assert_eq!(store.list_recent().unwrap().len(), 2);

        // Save r1 again as newest, then keep max 2 via LRU
        store.save(&sample_tree(&r1, now_unix() + 10)).unwrap();
        assert_eq!(store.evict_lru(2).unwrap(), 1);
        assert_eq!(store.list_recent().unwrap().len(), 2);

        assert_eq!(store.wipe_all().unwrap(), 2);
        assert!(store.list_recent().unwrap().is_empty());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn blake3_checksum_catches_payload_bitrot() {
        let base = temp_base("bitrot");
        let root = base.join("root");
        let cache_dir = base.join("cache");
        fs::create_dir_all(&root).unwrap();
        let store = CacheStore::with_dir(cache_dir).unwrap();
        let tree = sample_tree(&root, now_unix());
        let meta = store.save(&tree).unwrap();
        assert!(meta.payload_bytes > 12);
        assert_ne!(meta.checksum, [0u8; 32]);

        let (meta_path, bin_path) = store.paths(&root);
        let mut bytes = fs::read(&bin_path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        fs::write(&bin_path, &bytes).unwrap();

        assert!(matches!(store.load(&root), Err(CacheError::Decode(_))));
        assert!(!meta_path.exists());
        assert!(!bin_path.exists());

        // Appended trailing byte after a valid stream must also fail checksum + length validation.
        store.save(&tree).unwrap();
        let mut extended = fs::read(&bin_path).unwrap();
        extended.push(0xAA);
        fs::write(&bin_path, &extended).unwrap();
        assert!(matches!(store.load(&root), Err(CacheError::Decode(_))));
        assert!(!meta_path.exists());
        assert!(!bin_path.exists());

        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn save_never_evicts_just_written_entry_on_timestamp_tie_and_budget_evicts() {
        let base = temp_base("tie");
        let cache_dir = base.join("cache");
        let store = CacheStore::with_dir(cache_dir).unwrap();

        let future = now_unix() + 10_000;
        for i in 0..DEFAULT_MAX_CACHE_ENTRIES {
            let r = base.join(format!("r{i}"));
            fs::create_dir_all(&r).unwrap();
            store.save(&sample_tree(&r, future)).unwrap();
        }

        let target = base.join("just-saved");
        fs::create_dir_all(&target).unwrap();
        store.save(&sample_tree(&target, 100)).unwrap();

        assert!(store.peek_meta(&target).is_some());
        assert!(store.load(&target).is_ok());
        assert_eq!(
            store.list_recent().unwrap().len(),
            DEFAULT_MAX_CACHE_ENTRIES
        );

        let before_bytes = store.total_bytes().unwrap();
        assert!(before_bytes > 0);
        assert!(store.evict_to_budget(before_bytes / 2).unwrap() > 0);
        assert!(store.total_bytes().unwrap() <= before_bytes / 2);

        fs::remove_dir_all(base).unwrap();
    }
}
