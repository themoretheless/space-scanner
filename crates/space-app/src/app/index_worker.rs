//! Serialize cache operations so an older background write cannot undo a removal.
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use crossbeam_channel::{bounded, Sender};
use eframe::egui;
use space_core::{CacheError, CacheStore, SpaceTree};

use super::{BgMsg, SpaceApp};

pub(super) enum IndexTask {
    Init(u32),
    Load(PathBuf, u32, super::Stop),
    Save(Arc<SpaceTree>, u8),
    Remove(PathBuf),
    Clear,
}

pub(super) struct IndexWorker {
    tasks: Option<Sender<IndexTask>>,
    thread: Option<JoinHandle<()>>,
}

impl IndexWorker {
    pub(super) fn new(
        store: CacheStore,
        tx: Sender<BgMsg>,
        ctx: egui::Context,
    ) -> std::io::Result<Self> {
        let (tasks, rx) = bounded(4);
        let thread = thread::Builder::new()
            .name("space-index".into())
            .spawn(move || {
                for task in rx {
                    if let Err(err) = process(&store, &tx, task) {
                        let _ = tx.send(BgMsg::CacheError(err.to_string()));
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            tasks: Some(tasks),
            thread: Some(thread),
        })
    }

    pub(super) fn send(&self, task: IndexTask) -> Result<(), ()> {
        self.tasks
            .as_ref()
            .ok_or(())?
            .try_send(task)
            .map_err(|_| ())
    }
}

impl Drop for IndexWorker {
    fn drop(&mut self) {
        self.tasks.take();
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                eprintln!("Index writer failed during shutdown");
            }
        }
    }
}

fn process(store: &CacheStore, tx: &Sender<BgMsg>, task: IndexTask) -> Result<(), CacheError> {
    match task {
        IndexTask::Init(days) => {
            store.prune_ttl(days)?;
        }
        IndexTask::Load(path, ttl, stop) => {
            if super::jobs::stopped(&stop) {
                return Ok(());
            }
            let loaded = store
                .load_with_ttl(&path, ttl)
                .ok()
                .map(|entry| (Arc::new(entry.tree), entry.stale, entry.offline));
            let _ = tx.send(BgMsg::CacheResult { stop, path, loaded });
            return Ok(());
        }
        IndexTask::Save(tree, level) => {
            store.clone().with_compression_level(level).save(&tree)?;
        }
        IndexTask::Remove(root) => store.invalidate(&root)?,
        IndexTask::Clear => {
            let _ = tx.send(BgMsg::CacheCleared(store.wipe_all()?));
        }
    }
    let _ = tx.send(BgMsg::Recent(store.list_recent()?));
    Ok(())
}

impl SpaceApp {
    pub(super) fn enqueue_index(&mut self, task: IndexTask) -> bool {
        if self
            .index_worker
            .as_ref()
            .is_some_and(|w| w.send(task).is_ok())
        {
            return true;
        }
        self.show_error(crate::i18n::t("Index queue unavailable. Please retry.").to_owned());
        false
    }

    pub(super) fn save_cache_async(&mut self, tree: Arc<SpaceTree>) {
        if self.cacheable_scan && self.cache.is_some() {
            self.enqueue_index(IndexTask::Save(tree, self.settings.cache_level));
        }
    }

    pub(crate) fn clear_all_cache(&mut self) {
        self.enqueue_index(IndexTask::Clear);
    }
    pub(crate) fn remove_cache_entry(&mut self, root: &std::path::Path) {
        self.enqueue_index(IndexTask::Remove(root.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quit_flushes_the_last_snapshot_without_resurrecting_removed_entries() {
        let root = std::env::temp_dir().join(format!("space-index-worker-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let store = CacheStore::with_dir(root.with_extension("idx")).unwrap();
        let (tx, _rx) = crossbeam_channel::unbounded();
        let tree = Arc::new(space_core::scan_path(root.clone()).wait().unwrap());
        for remove in [false, true] {
            let worker =
                IndexWorker::new(store.clone(), tx.clone(), egui::Context::default()).unwrap();
            worker.send(IndexTask::Save(tree.clone(), 3)).unwrap();
            if remove {
                worker.send(IndexTask::Remove(root.clone())).unwrap();
            }
            drop(worker);
            assert_eq!(store.load(&root).is_ok(), !remove);
        }
        std::fs::remove_dir_all(store.dir()).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
