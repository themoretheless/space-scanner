//! One opt-in, local macOS bookmark for a user-selected directory.
//! No pin, cache entry, launch URL or settings import can grant access.
use super::{FileAction, SpaceApp};
use crate::{
    i18n::t,
    widgets::{caption, secondary},
};
use objc2::{rc::Retained, runtime::Bool};
use objc2_foundation::{
    NSData, NSURLBookmarkCreationOptions as Create, NSURLBookmarkResolutionOptions as Resolve,
    NSURL,
};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

struct Access {
    url: Retained<NSURL>,
    root: PathBuf,
}
impl Drop for Access {
    fn drop(&mut self) {
        // SAFETY: only constructed after one successful start on this URL.
        unsafe {
            self.url.stopAccessingSecurityScopedResource();
        }
    }
}

#[derive(Default)]
pub(super) struct Store {
    file: Option<PathBuf>,
    present: bool,
    active: Option<Access>,
}

impl Store {
    pub(super) fn local() -> Self {
        let file = crate::settings::settings_path().map(|p| p.with_file_name("folder.bookmark"));
        Self::at(file)
    }
    pub(super) fn at(file: Option<PathBuf>) -> Self {
        let present = file.as_ref().is_some_and(|p| p.exists());
        Self {
            file,
            present,
            active: None,
        }
    }

    fn file(&self) -> io::Result<&Path> {
        self.file
            .as_deref()
            .ok_or_else(|| io::Error::other("Settings directory unavailable"))
    }

    fn save(&mut self, path: &Path) -> io::Result<()> {
        if !path.is_absolute() || !path.is_dir() {
            return Err(invalid());
        }
        let url = NSURL::from_directory_path(path).ok_or_else(invalid)?;
        let data = url
            .bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
                Create::WithSecurityScope | Create::SecurityScopeAllowOnlyReadAccess,
                None,
                None,
            )
            .map_err(|e| io::Error::other(e.localizedDescription().to_string()))?;
        let dest = self.file()?;
        let dir = dest.parent().ok_or_else(invalid)?;
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&data.to_vec())?;
        tmp.as_file().sync_all()?;
        tmp.persist(dest)?;
        self.present = true;
        self.active = None;
        Ok(())
    }

    pub(super) fn open(&mut self) -> io::Result<PathBuf> {
        use std::os::unix::fs::OpenOptionsExt;
        const MAX: u64 = 1024 * 1024;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.file()?)?;
        if !file.metadata()?.is_file() {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        file.take(MAX + 1).read_to_end(&mut bytes)?;
        if bytes.is_empty() || bytes.len() as u64 > MAX {
            return Err(invalid());
        }
        let mut stale = Bool::NO;
        // SAFETY: stale is live and writable for this synchronous call.
        let url = unsafe {
            NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
                &NSData::with_bytes(&bytes),
                Resolve::WithSecurityScope | Resolve::WithoutMounting | Resolve::WithoutUI,
                None,
                &mut stale,
            )
        }
        .map_err(|_| invalid())?;
        if stale.as_bool() || !url.isFileURL() {
            return Err(invalid());
        }
        let root = url.to_file_path().ok_or_else(invalid)?;
        // SAFETY: this URL came from a resolved bookmark. Access owns the
        // balanced stop even on a directory validation failure.
        if !unsafe { url.startAccessingSecurityScopedResource() } {
            return Err(invalid());
        }
        let access = Access {
            url,
            root: root.clone(),
        };
        if !root.is_dir() {
            return Err(invalid());
        }
        self.active = Some(access);
        Ok(root)
    }

    pub(super) fn release_unrelated(&mut self, path: &Path) {
        if self
            .active
            .as_ref()
            .is_some_and(|a| !path.starts_with(&a.root))
        {
            self.active = None;
        }
    }

    pub(super) fn forget(&mut self) -> io::Result<()> {
        self.active = None;
        match fs::remove_file(self.file()?) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => self.present = false,
        }
        Ok(())
    }
}

fn invalid() -> io::Error {
    io::Error::other(t("Select this folder again to renew access.").to_owned())
}

impl SpaceApp {
    pub(super) fn remember_access(&mut self, path: &Path) {
        match self.scoped_folder.save(path) {
            Ok(()) => self.status = t("Folder access saved").into(),
            Err(err) => self.show_error(crate::tr!("Folder access failed · {}", err)),
        }
    }
    pub(super) fn access_controls(&mut self, ui: &mut egui::Ui) {
        ui.label(caption("Optionally save a read-only bookmark for one folder on this Mac. Choosing another replaces it."));
        let enabled = !self.busy && self.scan.is_none() && self.file_dialog.is_none();
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.add(secondary("Remember access…")).clicked() {
                    self.request_file_dialog(FileAction::RememberFolder);
                }
                if self.scoped_folder.present {
                    if ui.add(secondary("Open saved folder")).clicked() {
                        match self.scoped_folder.open() {
                            Ok(path) => {
                                self.close_settings();
                                self.start_scan(path, true);
                            }
                            Err(err) => {
                                self.show_error(crate::tr!("Folder access failed · {}", err))
                            }
                        }
                    }
                    if ui.add(secondary("Forget access")).clicked() {
                        match self.scoped_folder.forget() {
                            Ok(()) => self.status = t("Folder access forgotten").into(),
                            Err(err) => {
                                self.show_error(crate::tr!("Folder access failed · {}", err))
                            }
                        }
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_folder_roundtrip_stops_on_switch_and_rejects_invalid_or_missing_data() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        const CHECK: &str = "SPACE_TEST_VERIFY_SCOPED_FIXTURE";
        if let Some(dir) = std::env::var_os(CHECK) {
            let dir = PathBuf::from(dir);
            let mut restored = Store::at(Some(dir.join("access.bookmark")));
            let root = restored.open().unwrap();
            assert_eq!(root, dir.join("example").canonicalize().unwrap());
            assert_eq!(fs::read_to_string(root.join("test")).unwrap(), "readable");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("example");
        let file = dir.path().join("access.bookmark");
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        fs::write(root.join("test"), "readable").unwrap();
        let mut store = Store::at(Some(file.clone()));
        store.save(&root).unwrap();
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
        drop(store);
        // Exercise the native bookmark across a process boundary.
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHECK, dir.path())
            .status()
            .unwrap();
        assert!(status.success());
        let mut reopened = Store::at(Some(file.clone()));
        assert!(reopened.present && reopened.active.is_none());
        let selected = reopened.open().unwrap();
        assert_eq!(selected, root);
        assert_eq!(
            fs::read_to_string(selected.join("test")).unwrap(),
            "readable"
        );
        reopened.release_unrelated(&root.join("child"));
        assert!(reopened.active.is_some());
        reopened.release_unrelated(dir.path());
        assert!(reopened.active.is_none());
        reopened.open().unwrap();
        reopened.forget().unwrap();
        assert!(reopened.active.is_none() && !file.exists() && !reopened.present);
        assert!(reopened.open().is_err());
        fs::write(&file, "invalid").unwrap();
        assert!(reopened.open().is_err());
        fs::remove_file(&file).unwrap();
        symlink(root.join("test"), &file).unwrap();
        assert!(reopened.open().is_err());
        assert!(reopened.active.is_none());
    }
}
