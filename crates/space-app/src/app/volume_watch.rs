//! Detect a detached or replaced volume without polling the filesystem on
//! the UI thread. An offline snapshot stays read-only until explicitly rescanned.
use super::{workers::spawn_bg, SpaceApp};
use crossbeam_channel::{bounded, Receiver, TryRecvError};
use space_core::SpaceTree;
use std::{
    path::PathBuf,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

const PROBE_INTERVAL: Duration = Duration::from_secs(5);
pub(super) const NOTICE: &str =
    "The scanned disk is unavailable or changed. Rescan before removing files.";

#[derive(Debug, Clone)]
pub(super) struct ScanVolume {
    root: PathBuf,
    key: [u8; 16],
}
impl ScanVolume {
    pub(super) fn from_tree(tree: &SpaceTree) -> Option<Self> {
        Some(Self {
            key: tree.volume_key?,
            root: tree.root_fs_path(),
        })
    }
    pub(super) fn matches(&self) -> bool {
        space_core::volume_identity(&self.root) == Some(self.key)
    }
}

#[derive(Default)]
pub(super) struct VolumeWatch {
    tree: Weak<SpaceTree>,
    last: Option<Instant>,
    pending: Option<Receiver<bool>>,
}

impl SpaceApp {
    pub(super) fn mark_offline(&mut self) {
        if self.cache_offline {
            return;
        }
        self.cache_offline = true;
        super::jobs::stop(self.jobs.comparing.take());
        if self.delete_source.volume.is_some() {
            if let Some(stop) = &self.jobs.delete {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            } else {
                self.confirm_delete = false;
                self.delete_source = Default::default();
            }
        }
        self.show_error(crate::i18n::t(NOTICE).to_owned());
    }

    pub(super) fn poll_volume_watch(&mut self, ctx: &eframe::egui::Context) {
        let Some(tree) = self
            .tree
            .as_ref()
            .filter(|t| t.volume_key.is_some() && !self.cache_offline)
        else {
            self.volume_watch = Default::default();
            return;
        };
        let state = &mut self.volume_watch;
        if state.tree.as_ptr() != Arc::as_ptr(tree) {
            *state = VolumeWatch {
                tree: Arc::downgrade(tree),
                last: Some(Instant::now()),
                pending: None,
            };
        }
        if let Some(rx) = &state.pending {
            match rx.try_recv() {
                Ok(false) => {
                    self.mark_offline();
                    return;
                }
                Ok(true) | Err(TryRecvError::Disconnected) => state.pending = None,
                Err(TryRecvError::Empty) => {
                    if state.last.is_some_and(|at| at.elapsed() >= PROBE_INTERVAL) {
                        self.mark_offline();
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(500));
                    }
                    return;
                }
            }
        }
        let until = state.last.map_or(Duration::ZERO, |t| {
            PROBE_INTERVAL.saturating_sub(t.elapsed())
        });
        if !until.is_zero() {
            ctx.request_repaint_after(until);
            return;
        }
        let Some(volume) = ScanVolume::from_tree(tree) else {
            return;
        };
        let (tx, rx) = bounded(1);
        state.last = Some(Instant::now());
        let wake = ctx.clone();
        if spawn_bg("space-volume-check", move || {
            let _ = tx.send(volume.matches());
            wake.request_repaint();
        })
        .is_ok()
        {
            state.pending = Some(rx);
        }
        ctx.request_repaint_after(PROBE_INTERVAL);
    }
}
