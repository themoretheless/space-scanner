//! Share only a regular file explicitly exported by this app. A replaced
//! file must not silently become the subject of the next share request.
#[cfg(target_os = "macos")]
use objc2::{rc::Retained, runtime::AnyObject};
#[cfg(target_os = "macos")]
use objc2_foundation::{NSArray, NSString, NSURL};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(PartialEq)]
pub(super) struct SharedFile {
    pub(super) path: PathBuf,
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64),
}

impl SharedFile {
    pub(super) fn capture(path: PathBuf) -> Option<Self> {
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() {
            return None;
        }
        Some(Self {
            path,
            size: meta.len(),
            modified: meta.modified().ok()?,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino()),
        })
    }

    pub(super) fn current(&self) -> Option<&Path> {
        (&Self::capture(self.path.clone())? == self).then_some(&self.path)
    }
}

#[cfg(target_os = "macos")]
pub(super) fn items(file: &Path) -> Option<Retained<NSArray>> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(file.to_str()?));
    let object: Retained<AnyObject> = Retained::into_super(Retained::into_super(url));
    Some(NSArray::from_retained_slice(&[object]))
}

#[cfg(target_os = "macos")]
pub(super) fn present_airdrop(file: &Path) -> Option<Retained<AnyObject>> {
    use objc2_app_kit::{NSSharingService, NSSharingServiceNameSendViaAirDrop};
    let _main = objc2::MainThreadMarker::new()?;
    let items = items(file)?;
    // SAFETY: the AppKit constant is an immutable service name. The single
    // item is an NSURL implementing NSPasteboardWriting. The user chooses
    // the recipient in the system UI, with no default recipient or auto-send.
    let service =
        NSSharingService::sharingServiceNamed(unsafe { NSSharingServiceNameSendViaAirDrop })?;
    unsafe {
        if !service.canPerformWithItems(Some(&items)) {
            return None;
        }
        service.performWithItems(&items);
    }
    Some(Retained::into_super(Retained::into_super(service)))
}

#[test]
fn sharing_requires_the_original_unchanged_regular_export() {
    let dir = std::env::temp_dir().join(format!("space-shared-export-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    assert!(SharedFile::capture(dir.clone()).is_none());
    let p = dir.join("report 2.svg");
    std::fs::write(&p, "<svg/>").unwrap();
    let file = SharedFile::capture(p.clone()).unwrap();
    assert_eq!(file.current(), Some(p.as_path()));
    #[cfg(target_os = "macos")]
    {
        let urls = items(file.current().unwrap()).unwrap();
        assert_eq!(urls.count(), 1);
        let url = urls.objectAtIndex(0).downcast::<NSURL>().unwrap();
        assert_eq!(url.path().unwrap().to_string(), p.to_str().unwrap());
    }
    std::fs::write(&p, "changed").unwrap();
    assert!(file.current().is_none());
    std::fs::remove_file(&p).unwrap();
    assert!(file.current().is_none());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&dir, &p).unwrap();
        assert!(SharedFile::capture(p).is_none());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
