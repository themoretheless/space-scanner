//! A filesystem identity independent of the user-visible mount path.
//! Store just a digest so exported trees never expose the volume UUID or serial.
use std::path::Path;

fn digest(namespace: &[u8], id: &[u8]) -> [u8; 16] {
    let mut h = blake3::Hasher::new();
    h.update(namespace);
    h.update(id);
    h.finalize().as_bytes()[..16].try_into().unwrap()
}

#[cfg(target_os = "macos")]
fn uuid(path: &Path) -> Option<[u8; 16]> {
    use std::os::unix::ffi::OsStrExt;
    let cpath = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: 0,
        volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_UUID,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    // getattrlist packs a u32 length followed by the 16 bytes of uuid_t.
    let mut result = [0u8; 20];
    // SAFETY: cpath is terminated, attrs is the platform structure, and the
    // output buffer has exactly the byte length passed to getattrlist.
    let rc = unsafe {
        libc::getattrlist(
            cpath.as_ptr(),
            (&raw mut attrs).cast(),
            result.as_mut_ptr().cast(),
            result.len(),
            0,
        )
    };
    if rc != 0 || u32::from_ne_bytes(result[..4].try_into().ok()?) != 20 {
        return None;
    }
    let id: [u8; 16] = result[4..].try_into().ok()?;
    (id != [0; 16]).then_some(id)
}

#[cfg(unix)]
pub fn identify(path: &Path) -> Option<[u8; 16]> {
    use std::os::unix::fs::MetadataExt;
    #[cfg(target_os = "macos")]
    if let Some(id) = uuid(path) {
        return Some(digest(b"uuid", &id));
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let cpath = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut buf = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: the successful statvfs call initializes the provided object.
        if unsafe { libc::statvfs(cpath.as_ptr(), buf.as_mut_ptr()) } == 0 {
            let id = unsafe { buf.assume_init() }.f_fsid;
            if id != 0 {
                return Some(digest(b"fsid", &id.to_ne_bytes()));
            }
        }
    }
    Some(digest(b"dev", &path.metadata().ok()?.dev().to_ne_bytes()))
}

#[cfg(windows)]
pub fn identify(path: &Path) -> Option<[u8; 16]> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetVolumeInformationByHandleW, FILE_FLAG_BACKUP_SEMANTICS,
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    let mut serial = 0u32;
    // SAFETY: file remains open, only the serial output is requested.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    (ok != 0).then(|| digest(b"serial", &serial.to_le_bytes()))
}

#[cfg(not(any(unix, windows)))]
pub fn identify(_path: &Path) -> Option<[u8; 16]> {
    None
}

#[cfg(all(test, target_os = "macos"))]
#[test]
#[ignore = "requires macOS temporary directory on APFS"]
fn host_volume_reports_a_real_uuid() {
    let dir = std::env::temp_dir();
    assert!(uuid(&dir).is_some());
    assert_eq!(identify(&dir), identify(dir.parent().unwrap()));
}
