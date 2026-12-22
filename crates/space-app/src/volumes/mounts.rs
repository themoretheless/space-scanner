//! Discover mounted shares that sysinfo excludes from its disk list.
//! Only expose the local mount path, never the server or its credentials.
#[cfg(any(target_os = "macos", windows))]
use super::{PathBuf, VolumeInfo};

pub(super) fn network_fs(kind: &str) -> bool {
    matches!(
        kind.to_ascii_lowercase().as_str(),
        "smbfs"
            | "smb3"
            | "cifs"
            | "afpfs"
            | "nfs"
            | "nfs4"
            | "sshfs"
            | "fuse.sshfs"
            | "webdav"
            | "davfs"
            | "davfs2"
            | "fuse.davfs"
    )
}

#[cfg(target_os = "macos")]
fn mount_info(entry: &libc::statfs) -> Option<VolumeInfo> {
    use std::os::unix::ffi::OsStringExt as _;
    let bytes = |field: &[libc::c_char]| {
        field
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| *c as u8)
            .collect::<Vec<_>>()
    };
    let mount = PathBuf::from(std::ffi::OsString::from_vec(bytes(&entry.f_mntonname)));
    if !mount.is_absolute() || super::should_skip_mount(&mount) {
        return None;
    }
    let name = mount.file_name()?.to_string_lossy().into_owned();
    let network = network_fs(&String::from_utf8_lossy(&bytes(&entry.f_fstypename)));
    // The full local refresh only lists browsable disks. Including hidden
    // system volumes here would turn them into disconnected disks on refresh.
    if !network && entry.f_flags & libc::MNT_DONTBROWSE as u32 != 0 {
        return None;
    }
    let block = u64::from(entry.f_bsize);
    Some(VolumeInfo {
        mount,
        name,
        network,
        external: false,
        offline: false,
        total: entry.f_blocks.saturating_mul(block),
        available: entry.f_bavail.saturating_mul(block),
        apfs_consumed: None,
        snapshot_count: 0,
    })
}

#[cfg(target_os = "macos")]
pub(super) fn cached() -> Vec<VolumeInfo> {
    // SAFETY: a null buffer asks the kernel for the mount count only.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count <= 0 {
        return vec![];
    }
    let mut entries = Vec::<libc::statfs>::with_capacity((count as usize + 8).min(32768));
    let bytes = entries.capacity() * std::mem::size_of::<libc::statfs>();
    // SAFETY: the allocation fits `bytes` and the kernel initializes the
    // returned number of whole records. MNT_NOWAIT avoids contacting servers.
    unsafe {
        let n = libc::getfsstat(entries.as_mut_ptr(), bytes as libc::c_int, libc::MNT_NOWAIT);
        if n < 0 || n as usize > entries.capacity() {
            return vec![];
        }
        entries.set_len(n as usize);
    }
    entries.iter().filter_map(mount_info).collect()
}

#[cfg(windows)]
pub(super) fn mapped_drives() -> Vec<VolumeInfo> {
    use windows_sys::Win32::{
        Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
        System::WindowsProgramming::DRIVE_REMOTE,
    };
    // SAFETY: no arguments. A failed enumeration returns an empty mask.
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter_map(|i| {
            if (mask & (1 << i)) == 0 {
                return None;
            }
            let name = format!("{}:\\", char::from(b'A' + i));
            let root: Vec<_> = name.encode_utf16().chain([0]).collect();
            // SAFETY: the drive root ends with a backslash and a UTF-16 NUL.
            if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_REMOTE {
                return None;
            }
            Some(VolumeInfo {
                mount: PathBuf::from(&name),
                name,
                network: true,
                external: false,
                offline: false,
                total: 0,
                available: 0,
                apfs_consumed: None,
                snapshot_count: 0,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_volume_recognizes_shares_but_not_automounters() {
        for fs in ["SMBFS", "nfs4", "cifs", "afpfs", "fuse.sshfs", "webdav"] {
            assert!(network_fs(fs));
        }
        for fs in ["exfat", "apfs", "autofs", "fuse", "ext4", ""] {
            assert!(!network_fs(fs));
        }
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn cached_local_disks_respect_the_no_browse_flag() {
        // SAFETY: the kernel record contains only integers and arrays.
        let mut record: libc::statfs = unsafe { std::mem::zeroed() };
        for (slot, byte) in record.f_mntonname.iter_mut().zip(b"/Volumes/Recovery") {
            *slot = *byte as libc::c_char;
        }
        assert_eq!(mount_info(&record).unwrap().name, "Recovery");
        record.f_flags |= libc::MNT_DONTBROWSE as u32;
        assert!(mount_info(&record).is_none());
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn network_volume_uses_cached_mount_path_and_capacity() {
        // SAFETY: this C record consists only of integer fields and arrays.
        let mut record: libc::statfs = unsafe { std::mem::zeroed() };
        let copy = |dst: &mut [libc::c_char], src: &str| {
            for (c, b) in dst.iter_mut().zip(src.bytes()) {
                *c = b as libc::c_char;
            }
        };
        copy(&mut record.f_mntonname, "/Volumes/Team");
        copy(&mut record.f_mntfromname, "//account@example.test/remote");
        copy(&mut record.f_fstypename, "smbfs");
        record.f_bsize = 4096;
        record.f_blocks = 30;
        record.f_bavail = 2;
        let v = mount_info(&record).unwrap();
        assert!(v.network && !v.external);
        assert_eq!(v.name, "Team");
        assert_eq!(v.used(), 28 * 4096);
        assert_eq!(v.mount, PathBuf::from("/Volumes/Team"));
        assert!(!format!("{v:?}").contains("account"));
        assert!(!cached().iter().any(|v| v.mount.as_os_str().is_empty()));
    }
}
