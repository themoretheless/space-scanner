//! Finder owns Put Back. Never issue a global Undo or guess by basename:
//! the next operation in Finder can be unrelated, and names may collide.
use super::{BgMsg, SpaceApp};
use objc2::rc::Retained;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSString, NSURL};
use std::{fs, os::unix::fs::MetadataExt, path::Path, sync::Arc};

#[derive(Default)]
pub(super) struct Recovery {
    pub(super) items: Arc<[Option<Receipt>]>,
    pub(super) pending: bool,
}

#[derive(Debug)]
pub(super) struct Receipt {
    reference: Retained<NSURL>,
    identity: (u64, u64),
}

impl Receipt {
    pub(super) fn capture(path: &Path) -> Option<Self> {
        let meta = fs::symlink_metadata(path).ok()?;
        if meta.is_symlink() || (!meta.is_dir() && meta.nlink() != 1) {
            return None;
        }
        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
        Some(Self {
            reference: url.fileReferenceURL()?,
            identity: (meta.dev(), meta.ino()),
        })
    }

    fn locate(&self) -> Option<Retained<NSURL>> {
        let url = self.reference.filePathURL()?;
        let name = url.path()?.to_string();
        let path = Path::new(&name);
        let parent = path.parent()?;
        let in_trash = parent.ends_with(".Trash")
            || (parent.parent().is_some_and(|p| p.ends_with(".Trashes"))
                && parent.file_name()?.to_str()?.parse::<u32>().is_ok());
        if !in_trash {
            return None;
        }
        let m = fs::symlink_metadata(path).ok()?;
        (!m.is_symlink() && (m.dev(), m.ino()) == self.identity).then_some(url)
    }
}

pub(super) struct Selection {
    urls: Vec<Retained<NSURL>>,
    total: usize,
}

impl Selection {
    pub(super) fn show(self) -> String {
        if self.urls.is_empty() {
            return crate::i18n::t("No moved items could be located. Check Trash in Finder.")
                .into();
        }
        let items = NSArray::from_retained_slice(&self.urls);
        NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&items);
        crate::tr!(
            "In Finder, choose File → Put Back for the selected items ({}/{}).",
            self.urls.len(),
            self.total
        )
    }
}

impl SpaceApp {
    pub(super) fn select_trashed_items(&mut self) {
        let items = self.recovery.items.clone();
        let tx = self.bg_tx.clone();
        match super::workers::spawn_bg("space-restore", move || {
            let urls = items.iter().flatten().filter_map(Receipt::locate).collect();
            let _ = tx.send(BgMsg::TrashSelection(Selection {
                urls,
                total: items.len(),
            }));
        }) {
            Ok(()) => self.recovery.pending = true,
            Err(e) => self.show_error(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a Finder session and permission to move an isolated fixture to Trash"]
    fn real_finder_move_preserves_a_recoverable_reference() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("space-recovery-{id}"));
        fs::create_dir(&dir).unwrap();
        let file = dir.join(format!("space-recovery-{id}.txt"));
        let payload = id.to_string();
        fs::write(&file, &payload).unwrap();
        let receipt = Receipt::capture(&file).expect("file reference");
        let result = space_clean::trash_paths_batch(std::slice::from_ref(&file));
        assert!(result[0].is_ok(), "{result:?}");
        assert!(!file.exists());
        let found = receipt
            .locate()
            .expect("reference still points to the Trash item");
        let moved = found.path().unwrap().to_string();
        assert_eq!(fs::read_to_string(&moved).unwrap(), payload);
        fs::rename(moved, &file).unwrap();
        assert!(receipt.locate().is_none());
        assert_eq!(fs::read_to_string(&file).unwrap(), payload);
        fs::remove_file(&file).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn finder_reference_tracks_a_rename_and_rejects_replacements() {
        let dir = std::env::temp_dir().join(format!(
            "space-restore-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let trash = dir.join(".Trash");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&trash).unwrap();
        let source = dir.join("пример.txt");
        fs::write(&source, b"own").unwrap();
        let reference = Receipt::capture(&source).unwrap();
        assert!(reference.locate().is_none());
        let original = trash.join("пример.txt");
        let renamed = trash.join("пример 2.txt");
        fs::write(&original, b"other").unwrap();
        fs::rename(&source, &renamed).unwrap();
        let found = reference.locate().expect("moved file");
        assert_eq!(fs::read(found.path().unwrap().to_string()).unwrap(), b"own");
        fs::rename(&renamed, &source).unwrap();
        fs::write(&renamed, b"unrelated").unwrap();
        assert!(reference.locate().is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
