//! Check for locks at the destructive boundary without reading file contents.

use std::{fs, path::Path};

/// Skip the entire selected item if it contains a locked or uninspectable
/// descendant. This is a preflight, not a reservation of names or a guarantee
/// against locks acquired later. The deletion routines still validate identity.
pub fn check_removal_locks(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("cannot inspect {}: {e}", path.display()))?;
    check_tree(path, &meta)
}

pub(crate) fn check_tree(path: &Path, meta: &fs::Metadata) -> Result<(), String> {
    check_entry(path, meta)?;
    if !meta.is_dir() {
        return Ok(());
    }
    for entry in walkdir::WalkDir::new(path)
        .follow_root_links(false)
        .follow_links(false)
        .min_depth(1)
    {
        let entry = entry.map_err(|e| format!("cannot check descendants for locks: {e}"))?;
        let meta = entry
            .metadata()
            .map_err(|e| format!("cannot check descendant for locks: {e}"))?;
        check_entry(entry.path(), &meta)?;
    }
    Ok(())
}

pub(crate) fn check_entry(path: &Path, meta: &fs::Metadata) -> Result<(), String> {
    if crate::is_placeholder(meta) {
        return Err(format!(
            "refused: offline cloud placeholder {}",
            path.display()
        ));
    }
    match is_locked(path, meta) {
        Ok(true) => Err(format!("skipped locked item {}", path.display())),
        Ok(false) => Ok(()),
        Err(e) => Err(format!("cannot check lock on {}: {e}", path.display())),
    }
}

#[cfg(unix)]
fn is_locked(path: &Path, meta: &fs::Metadata) -> std::io::Result<bool> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    #[cfg(target_os = "macos")]
    {
        const LOCKED: u32 =
            libc::UF_IMMUTABLE | libc::SF_IMMUTABLE | libc::UF_APPEND | libc::SF_APPEND;
        if std::os::macos::fs::MetadataExt::st_flags(meta) & LOCKED != 0 {
            return Ok(true);
        }
    }
    if !meta.is_file() && !meta.is_dir() {
        return Ok(false);
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let opened = file.metadata()?;
    if (meta.dev(), meta.ino()) != (opened.dev(), opened.ino()) {
        return Err(std::io::Error::other(
            "identity changed while checking locks",
        ));
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let mut flags: libc::c_long = 0;
        // SAFETY: live descriptor and an aligned writable buffer large enough
        // for the native FS_IOC_GETFLAGS result.
        if unsafe { libc::ioctl(file.as_raw_fd(), libc::FS_IOC_GETFLAGS, &mut flags) } == 0 {
            const FS_IMMUTABLE_FL: libc::c_long = 0x10;
            const FS_APPEND_FL: libc::c_long = 0x20;
            if flags & (FS_IMMUTABLE_FL | FS_APPEND_FL) != 0 {
                return Ok(true);
            }
        } else {
            let err = std::io::Error::last_os_error();
            if !matches!(err.raw_os_error(), Some(libc::ENOTTY | libc::EOPNOTSUPP)) {
                return Err(err);
            }
        }
    }
    match file.try_lock() {
        // Release explicitly. A concurrent fork may briefly keep a duplicate
        // descriptor alive even after this process closes its own handle.
        Ok(()) => file.unlock().map(|()| false),
        Err(fs::TryLockError::WouldBlock) => Ok(true),
        Err(fs::TryLockError::Error(err)) => Err(err),
    }
}

#[cfg(windows)]
fn is_locked(path: &Path, _meta: &fs::Metadata) -> std::io::Result<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::{
        Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION},
        Storage::FileSystem::{
            DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE,
        },
    };
    // Ask for the right to delete, without deleting or changing attributes.
    match fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(_) => Ok(false),
        Err(e)
            if matches!(
                e.raw_os_error().map(|n| n as u32),
                Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
            ) =>
        {
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

#[cfg(not(any(unix, windows)))]
fn is_locked(_path: &Path, _meta: &fs::Metadata) -> std::io::Result<bool> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use crate::{permanent_delete_fast, trash_paths_batch};
    use std::fs;

    #[test]
    #[cfg(unix)]
    fn open_lock_preserves_the_entire_selected_directory_and_allows_later_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("cache");
        fs::create_dir(&dir).unwrap();
        let locked = dir.join("locked");
        let sibling = dir.join("sibling");
        fs::write(&locked, b"held").unwrap();
        fs::write(&sibling, b"untouched").unwrap();
        let handle = fs::File::open(&locked).unwrap();
        handle.try_lock().unwrap();
        let err = permanent_delete_fast(&dir).unwrap_err();
        assert!(err.contains("locked"), "{err}");
        assert!(trash_paths_batch(std::slice::from_ref(&dir))[0]
            .as_ref()
            .unwrap_err()
            .contains("locked"));
        assert_eq!(fs::read(&sibling).unwrap(), b"untouched");
        assert_eq!(fs::read(&locked).unwrap(), b"held");
        handle.unlock().unwrap();
        drop(handle);
        assert_eq!(permanent_delete_fast(&dir).unwrap().files_deleted, 2);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finder_locked_flag_is_kept_on_files_and_nested_entries() {
        struct Locked(std::path::PathBuf);
        impl Drop for Locked {
            fn drop(&mut self) {
                let _ = std::process::Command::new("/usr/bin/chflags")
                    .arg("nouchg")
                    .arg(&self.0)
                    .status();
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("held");
        fs::write(&file, b"must stay here").unwrap();
        let _guard = Locked(file.clone());
        assert!(std::process::Command::new("/usr/bin/chflags")
            .arg("uchg")
            .arg(&file)
            .status()
            .unwrap()
            .success());
        assert!(permanent_delete_fast(&file).unwrap_err().contains("locked"));
        assert!(trash_paths_batch(&[file.clone(), tmp.path().to_owned()])
            .iter()
            .all(|r| r.as_ref().unwrap_err().contains("locked")));
        assert_eq!(fs::read(&file).unwrap(), b"must stay here");
        use std::os::macos::fs::MetadataExt;
        assert_ne!(
            fs::metadata(&file).unwrap().st_flags() & libc::UF_IMMUTABLE,
            0
        );
    }

    #[cfg(windows)]
    #[test]
    fn denied_delete_sharing_preserves_a_locked_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("held");
        fs::write(&file, b"keep").unwrap();
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert!(permanent_delete_fast(&file).unwrap_err().contains("locked"));
        assert!(trash_paths_batch(std::slice::from_ref(&file))[0].is_err());
        drop(handle);
        assert_eq!(fs::read(&file).unwrap(), b"keep");
    }
}
