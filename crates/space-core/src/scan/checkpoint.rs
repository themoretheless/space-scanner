//! Opt-in directory enumeration journal. Completed listings can survive process
//! exit, but file metadata and all traversal policy always come from this scan.
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};

const SIGNATURE: &[u8] = b"SpaceScanner listings 1\n";
const MAX_BYTES: u64 = 128 << 20;
const MAX_DIR_BYTES: usize = 8 << 20;
const MAX_RECORDS: usize = 250_000;
type Key = [u8; 32];

pub(super) struct Journal {
    path: PathBuf,
    listings: Mutex<HashMap<Key, String>>,
    writer: Mutex<Writer>,
    pub reused: AtomicU64,
}

struct Writer {
    file: File,
    offset: u64,
    records: usize,
    error: Option<String>,
}

fn stamp(dir: &Path) -> Option<Key> {
    let meta = dir.symlink_metadata().ok()?;
    if !meta.is_dir() {
        return None;
    }
    let mut h = blake3::Hasher::new();
    // Never accept a listing created by the old, metadata-only key.
    h.update(b"dir-stamp-v2\0");
    h.update(dir.as_os_str().as_encoded_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        for n in [
            meta.dev(),
            meta.ino(),
            meta.mtime() as u64,
            meta.mtime_nsec() as u64,
            meta.ctime() as u64,
            meta.ctime_nsec() as u64,
        ] {
            h.update(&n.to_le_bytes());
        }
    }
    #[cfg(not(unix))]
    for t in [meta.created().ok()?, meta.modified().ok()?] {
        h.update(
            &t.duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_nanos()
                .to_le_bytes(),
        );
    }
    // Filesystems may give a directory multiple identical timestamps within
    // one tick. For fresh directories, guard against additions and renames
    // even when the inode, size and both timestamps stayed the same. Crossing
    // the freshness window is a cache miss, never a stale replay.
    let now = std::time::SystemTime::now();
    let fresh = !now
        .duration_since(meta.modified().ok()?)
        .is_ok_and(|d| d.as_secs() >= 3);
    #[cfg(unix)]
    let fresh = {
        use std::os::unix::fs::MetadataExt;
        let seconds = now.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        fresh || seconds.saturating_sub(meta.ctime() as u64) < 3
    };
    if fresh {
        hash_recent_names(dir, &mut h)?;
    }
    Some(h.finalize().into())
}

fn hash_recent_names(dir: &Path, h: &mut blake3::Hasher) -> Option<()> {
    h.update(b"\0recent\0");
    // A very large, changing directory should just use the interruptible
    // reader. Enumeration order changes can only force a fresh scan.
    for (index, entry) in fs::read_dir(dir).ok()?.enumerate() {
        if index >= 8192 {
            return None;
        }
        let name = entry.ok()?.file_name();
        h.update(name.as_encoded_bytes());
        h.update(&[0]);
    }
    Some(())
}

fn checksum(key: &Key, text: &[u8]) -> Key {
    let mut h = blake3::Hasher::new();
    h.update(key);
    h.update(text);
    h.finalize().into()
}

fn valid_names(names: &str) -> bool {
    let mut unique = HashSet::new();
    (names.is_empty() || names.ends_with('\0'))
        && names.split_terminator('\0').all(|n| {
            !n.is_empty()
                && n.len() <= 1024
                && Path::new(n).file_name() == Some(n.as_ref())
                && unique.len() < MAX_RECORDS
                && unique.insert(n)
        })
}

fn read_record(file: &mut File) -> io::Result<(Key, String)> {
    let mut key = [0; 32];
    let mut size = [0; 4];
    let mut digest = [0; 32];
    file.read_exact(&mut key)?;
    file.read_exact(&mut size)?;
    file.read_exact(&mut digest)?;
    let size = u32::from_le_bytes(size) as usize;
    if size > MAX_DIR_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; size];
    file.read_exact(&mut data)?;
    if checksum(&key, &data) != digest {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let names = String::from_utf8(data).map_err(|_| io::ErrorKind::InvalidData)?;
    if !valid_names(&names) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((key, names))
}

impl Journal {
    pub fn open(root: &Path, cache: &Path, excluded: &mut HashSet<PathBuf>) -> io::Result<Self> {
        let folder = cache.join("checkpoints-v1");
        fs::create_dir_all(&folder)?;
        if !folder.symlink_metadata()?.is_dir() {
            return Err(io::Error::other("expected a private checkpoint directory"));
        }
        let root_path = root.canonicalize()?;
        let storage = folder.canonicalize()?;
        if root_path.starts_with(&storage) {
            return Err(io::Error::other("cannot checkpoint the journal itself"));
        }
        if let Ok(rel) = storage.strip_prefix(&root_path) {
            excluded.insert(root.join(rel));
        }
        let key = blake3::hash(root_path.as_os_str().as_encoded_bytes());
        let path = storage.join(format!("{}.journal", key.to_hex()));
        if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
            return Err(io::Error::other("expected a regular checkpoint file"));
        }
        let mut opts = OpenOptions::new();
        opts.read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let mut file = opts.create(true).truncate(false).open(&path)?;
        file.try_lock().map_err(io::Error::from)?;
        let meta = file.metadata()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
                return Err(io::Error::other(
                    "checkpoint must be a private file with one link",
                ));
            }
        }
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if meta.len() == 0 {
            file.write_all(SIGNATURE)?;
        } else {
            let mut header = [0; SIGNATURE.len()];
            file.read_exact(&mut header)?;
            if header != SIGNATURE {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        let mut listings = HashMap::new();
        let mut offset = SIGNATURE.len() as u64;
        let mut records = 0;
        while offset < meta.len() && records < MAX_RECORDS {
            match read_record(&mut file) {
                Ok((key, names)) => {
                    listings.insert(key, names);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidData
                    ) =>
                {
                    // Discard a torn write and anything beyond it. Re-enumerate the rest.
                    file.set_len(offset)?;
                    file.seek(io::SeekFrom::Start(offset))?;
                    break;
                }
                Err(e) => return Err(e),
            }
            offset = file.stream_position()?;
            records += 1;
        }
        Ok(Self {
            path,
            listings: Mutex::new(listings),
            writer: Mutex::new(Writer {
                file,
                offset,
                records,
                error: None,
            }),
            reused: AtomicU64::new(0),
        })
    }

    pub fn begin(&self, dir: &Path) -> (Option<Key>, Option<String>) {
        let key = stamp(dir);
        let cached = key.and_then(|key| self.listings.lock().unwrap().remove(&key));
        if cached.is_some() {
            self.reused.fetch_add(1, Ordering::Relaxed);
        }
        (key, cached)
    }

    pub fn record(&self, dir: &Path, key: Option<Key>, names: &str) {
        let Some(key) = key else { return };
        if names.len() > MAX_DIR_BYTES || stamp(dir) != Some(key) {
            return;
        }
        let bytes = names.as_bytes();
        let size = (bytes.len() as u32).to_le_bytes();
        let digest = checksum(&key, bytes);
        let mut w = self.writer.lock().unwrap();
        if w.error.is_some()
            || w.records >= MAX_RECORDS
            || w.offset + 68 + bytes.len() as u64 > MAX_BYTES
        {
            return;
        }
        for part in [key.as_slice(), &size, &digest, bytes] {
            if let Err(e) = w.file.write_all(part) {
                w.error = Some(e.to_string());
                return;
            }
            w.offset += part.len() as u64;
        }
        w.records += 1;
    }

    pub fn finish(&self) -> io::Result<()> {
        // Exclusive file lock remains held until the scan worker exits.
        let expected = self.writer.lock().unwrap().file.metadata()?;
        let current = self.path.symlink_metadata()?;
        if !current.is_file() || current.len() != expected.len() {
            return Err(io::Error::other("checkpoint replaced during scan"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (expected.dev(), expected.ino()) != (current.dev(), current.ino()) {
                return Err(io::Error::other("checkpoint replaced during scan"));
            }
        }
        fs::remove_file(&self.path)
    }

    pub fn write_failure(&self) -> Option<String> {
        self.writer.lock().unwrap().error.clone()
    }
}

pub(super) fn append(list: &mut Option<String>, name: &std::ffi::OsStr) {
    let Some(names) = list else { return };
    if let Some(n) = name
        .to_str()
        .filter(|n| names.len() + n.len() < MAX_DIR_BYTES)
    {
        names.push_str(n);
        names.push('\0');
    } else {
        *list = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scan_path_with_options, ScanOptions};

    #[test]
    fn resume_after_interruption_rechecks_files_and_policy() {
        let base = std::env::temp_dir().join(format!("space-resume-{}", std::process::id()));
        let root = base.join("data");
        let cache = base.join("cache");
        fs::create_dir_all(root.join("folder")).unwrap();
        fs::write(root.join("file"), b"before").unwrap();
        fs::write(root.join("ignored"), b"skip").unwrap();
        let journal = Journal::open(&root, &cache, &mut HashSet::new()).unwrap();
        assert!(Journal::open(&root, &cache, &mut HashSet::new()).is_err());
        let key = journal.begin(&root).0;
        journal.record(&root, key, "file\0folder\0ignored\0");
        let folder = root.join("folder");
        let stale = journal.begin(&folder).0;
        journal.record(&folder, stale, "");
        let path = journal.path.clone();
        drop(journal);
        // Last record stopped mid-write. Completed records must remain usable.
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(&[7; 54])
            .unwrap();
        fs::write(root.join("file"), b"now").unwrap();
        fs::write(folder.join("new"), b"added").unwrap();
        assert_ne!(stamp(&folder), stale);
        let options = ScanOptions {
            checkpoint_dir: Some(cache),
            small_file_threshold: 0,
            exclude_names: vec!["ignored".to_owned()],
            ..Default::default()
        };
        assert!(!options.uses_default_index());
        let mut resumed = 0;
        let tree = scan_path_with_options(&root, options)
            .wait_with(|p| resumed = p.resumed_dirs)
            .unwrap();
        assert_eq!(resumed, 1);
        assert_eq!(tree.node(tree.root).file_count, 2);
        assert_eq!(tree.node(tree.root).apparent_size, 8);
        assert!(tree.find_path(&folder.join("new")).is_some());
        assert!(!path.exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn recent_listing_disambiguates_same_tick_renames_and_additions() {
        let path = std::env::temp_dir().join(format!("space-same-tick-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        let fingerprint = || {
            let mut h = blake3::Hasher::new();
            hash_recent_names(&path, &mut h).unwrap();
            h.finalize()
        };
        let empty = fingerprint();
        fs::write(path.join("a"), "a").unwrap();
        let initial = fingerprint();
        assert_ne!(initial, empty);
        fs::rename(path.join("a"), path.join("b")).unwrap();
        let renamed = fingerprint();
        assert_ne!(initial, renamed);
        fs::write(path.join("c"), "c").unwrap();
        assert_ne!(renamed, fingerprint());
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn corruption_traversal_and_duplicate_names_never_replay() {
        for invalid in ["..\0", "a/b\0", "/tmp\0", ".\0", "a\0a\0", "foo", "\0"] {
            assert!(!valid_names(invalid), "{invalid:?}");
        }
        assert!(valid_names("猫\0foo\0"));
        let base = std::env::temp_dir().join(format!("space-cp-integrity-{}", std::process::id()));
        let root = base.join("root");
        fs::create_dir_all(&root).unwrap();
        let cache = base.join("cache");
        let journal = Journal::open(&root, &cache, &mut HashSet::new()).unwrap();
        journal.record(&root, journal.begin(&root).0, "a\0");
        let path = journal.path.clone();
        drop(journal);
        let mut bytes = fs::read(&path).unwrap();
        bytes[SIGNATURE.len() + 38] ^= 1;
        fs::write(&path, bytes).unwrap();
        let journal = Journal::open(&root, &cache, &mut HashSet::new()).unwrap();
        assert_eq!(journal.begin(&root).1, None);
        journal.finish().unwrap();
        drop(journal);
        #[cfg(unix)]
        {
            let other = base.join("other");
            fs::write(&other, b"keep").unwrap();
            std::os::unix::fs::symlink(&other, &path).unwrap();
            assert!(Journal::open(&root, &cache, &mut HashSet::new()).is_err());
            assert_eq!(fs::read(other).unwrap(), b"keep");
        }
        fs::remove_dir_all(base).unwrap();
    }
}
