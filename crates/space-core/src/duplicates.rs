//! On-demand content checks for user-selected candidate groups. Digests
//! live only for the current job and are never exported or cached.
use crate::{NodeId, SpaceTree};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    path::{Component, Path},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Default)]
pub struct ContentMatches {
    pub groups: Vec<Vec<NodeId>>,
    pub checked: usize,
    pub skipped: usize,
}

impl SpaceTree {
    pub fn check_candidates(
        &self,
        candidates: &[Vec<NodeId>],
        stop: &AtomicBool,
    ) -> Option<ContentMatches> {
        let mut result = ContentMatches::default();
        let mut buffer = vec![0; 256 * 1024];
        for group in candidates {
            let mut buckets: HashMap<blake3::Hash, Vec<NodeId>> = HashMap::new();
            for &id in group {
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
                if let Some(hash) = self.digest_candidate(id, stop, &mut buffer) {
                    result.checked += 1;
                    buckets.entry(hash).or_default().push(id);
                } else {
                    result.skipped += 1;
                }
            }
            let first = result.groups.len();
            result
                .groups
                .extend(buckets.into_values().filter(|matches| matches.len() > 1));
            result.groups[first..].sort_by_key(|g| g[0].0);
        }
        (!stop.load(Ordering::Relaxed)).then_some(result)
    }

    fn digest_candidate(
        &self,
        id: NodeId,
        stop: &AtomicBool,
        buf: &mut [u8],
    ) -> Option<blake3::Hash> {
        let node = self.try_node(id)?;
        if node.is_dir || node.synthetic || node.permission_denied {
            return None;
        }
        let root = self.root_fs_path();
        let path = self.fs_path(id);
        let relative = path.strip_prefix(&root).ok()?;
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|p| !matches!(p, Component::Normal(_)))
        {
            return None;
        }
        let mut file = open_regular(&root, relative)?;
        let before = file.metadata().ok()?;
        if !before.is_file() || crate::is_placeholder(&before) || before.len() != node.apparent_size
        {
            return None;
        }
        let modified = before.modified().ok()?;
        if modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs()
            != node.mtime_unix
        {
            return None;
        }
        let mut hash = blake3::Hasher::new();
        let mut remaining = before.len();
        while remaining > 0 {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let cap = remaining.min(buf.len() as u64) as usize;
            let n = file.read(&mut buf[..cap]).ok()?;
            if n == 0 {
                return None;
            }
            hash.update(&buf[..n]);
            remaining -= n as u64;
        }
        // A rename can leave the descriptor valid while the path now names
        // something else. Re-open with the same no-follow discipline.
        for after in [
            file.metadata().ok()?,
            open_regular(&root, relative)?.metadata().ok()?,
        ] {
            if after.len() != before.len() || after.modified().ok()? != modified || !after.is_file()
            {
                return None;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if (after.dev(), after.ino(), after.ctime(), after.ctime_nsec())
                    != (
                        before.dev(),
                        before.ino(),
                        before.ctime(),
                        before.ctime_nsec(),
                    )
                {
                    return None;
                }
            }
            #[cfg(windows)]
            if after.created().ok()? != before.created().ok()? {
                return None;
            }
        }
        Some(hash.finalize())
    }
}

#[cfg(unix)]
fn open_regular(root: &Path, relative: &Path) -> Option<File> {
    use std::os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    };
    if crate::is_placeholder(&root.symlink_metadata().ok()?) {
        return None;
    }
    let mut handle = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)
        .ok()?;
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        let name = std::ffi::CString::new(part.as_os_str().as_bytes()).ok()?;
        let mut entry = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: handle is open, name is a component and the output is writable.
        if unsafe {
            libc::fstatat(
                handle.as_raw_fd(),
                name.as_ptr(),
                entry.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return None;
        }
        // SAFETY: fstatat succeeded.
        let entry = unsafe { entry.assume_init() };
        let expected = if parts.peek().is_some() {
            libc::S_IFDIR
        } else {
            libc::S_IFREG
        };
        if entry.st_mode & libc::S_IFMT != expected {
            return None;
        }
        #[cfg(target_os = "macos")]
        if crate::cloud::is_dataless(entry.st_flags) {
            return None;
        }
        let mut flags =
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY;
        if parts.peek().is_some() {
            flags |= libc::O_DIRECTORY;
        }
        // SAFETY: valid parent descriptor and a single NUL-terminated component.
        let fd = unsafe { libc::openat(handle.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return None;
        }
        // SAFETY: openat returned an owned descriptor, transferred once.
        handle = unsafe { File::from_raw_fd(fd) };
    }
    Some(handle)
}

#[cfg(not(unix))]
fn open_regular(root: &Path, relative: &Path) -> Option<File> {
    use std::path::PathBuf;
    let mut path = PathBuf::from(root);
    for part in std::iter::once(std::ffi::OsStr::new("")).chain(relative.iter()) {
        if !part.is_empty() {
            path.push(part);
        }
        let meta = path.symlink_metadata().ok()?;
        if meta.is_symlink() || crate::is_placeholder(&meta) {
            return None;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                return None;
            }
        }
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching_bytes_split_candidates_and_links_or_changes_are_skipped() {
        let root = std::env::temp_dir().join(format!(
            "space-check-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let payload = vec![b'Y'; 1024 * 1024 + 7];
        for part in ["a", "b", "c", "d", "e"] {
            fs::create_dir_all(root.join(part)).unwrap();
            fs::write(root.join(part).join("copy.bin"), &payload).unwrap();
        }
        let mut distinct = payload.clone();
        *distinct.last_mut().unwrap() = b'N';
        fs::write(root.join("c/copy.bin"), distinct).unwrap();
        let tree = crate::scan_path(root.clone()).wait().unwrap();
        let ids: Vec<_> = ["a", "b", "c", "d", "e"]
            .map(|n| tree.find_path(&root.join(n).join("copy.bin")).unwrap())
            .into();
        fs::write(root.join("d/copy.bin"), b"changed").unwrap();
        fs::rename(root.join("e"), root.join("moved")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("a"), root.join("e")).unwrap();
        let groups = vec![ids.clone()];
        assert!(tree
            .check_candidates(&groups, &AtomicBool::new(true))
            .is_none());
        let result = tree
            .check_candidates(&groups, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(result.checked, 3);
        assert_eq!(result.skipped, 2);
        assert_eq!(result.groups, [&ids[..2]]);
        assert_eq!(fs::read(root.join("a/copy.bin")).unwrap(), payload);
        fs::remove_dir_all(root).unwrap();
    }
}
