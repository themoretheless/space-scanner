//! Distinct, non-reusable cancellation tokens. Even a late result already
//! in the channel cannot replace the state of a subsequent job.
use super::{Mode, SpaceApp};
use crate::i18n::t;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub(super) type Stop = Arc<AtomicBool>;
#[derive(Default)]
pub(super) struct Jobs {
    pub(super) folder: Option<Stop>,
    pub(super) downloads: Option<Stop>,
    pub(super) junk: Option<Stop>,
    pub(super) insights: Option<Stop>,
    pub(super) comparing: Option<Stop>,
    pub(super) delete: Option<Stop>,
    pub(super) snapshots: Option<Stop>,
}

pub(super) fn begin(slot: &mut Option<Stop>) -> Stop {
    stop(slot.take());
    let token = Arc::new(AtomicBool::new(false));
    *slot = Some(token.clone());
    token
}
pub(super) fn stop(token: Option<Stop>) {
    if let Some(t) = token {
        t.store(true, Ordering::Relaxed);
    }
}
pub(super) fn stopped(token: &Stop) -> bool {
    token.load(Ordering::Relaxed)
}

impl Drop for Jobs {
    fn drop(&mut self) {
        stop(self.folder.take());
        stop(self.junk.take());
        stop(self.downloads.take());
        stop(self.insights.take());
        stop(self.comparing.take());
        stop(self.delete.take());
        stop(self.snapshots.take());
    }
}

impl SpaceApp {
    pub(super) fn cancel_comparison(&mut self) {
        stop(self.jobs.comparing.take());
        self.status = t("Comparison cancelled.").into();
    }
    pub(super) fn cancel_insights(&mut self) {
        self.show_largest = false;
        self.invalidate_largest();
        self.status = t("Scan cancelled.").into();
    }

    pub(super) fn cancel_folder(&mut self) {
        if let Some(handle) = self.scan.take() {
            handle.cancel()
        }
        if let Some(token) = self.jobs.folder.take() {
            stop(Some(token));
            self.busy = false;
        }
        self.progress = None;
        self.status = t("Scan cancelled.").into();
        self.announcements.scan = Some(self.status.clone());
    }
    pub(super) fn cancel_quick(&mut self) {
        self.junk_scan_gen = self.junk_scan_gen.wrapping_add(1);
        stop(self.jobs.junk.take());
        stop(self.jobs.downloads.take());
        self.junk.loading = false;
        self.junk.scan_started = None;
        self.downloads.loading = false;
        self.status = t("Quick clean cancelled.").into();
        self.announcements.quick_clean = Some(self.status.clone());
    }
    pub(super) fn stop_active_job(&mut self) -> bool {
        if let Some(token) = self.jobs.delete.as_ref().or(self.jobs.snapshots.as_ref()) {
            token.store(true, Ordering::Relaxed);
            return true;
        }
        if self.any_modal_open() {
            return false;
        }
        if self.jobs.comparing.is_some() {
            self.cancel_comparison();
            return true;
        }
        let quick = self.junk.loading || self.downloads.loading;
        let folder = self.scan.is_some() || self.jobs.folder.is_some();
        if quick && (matches!(self.mode, Mode::Home | Mode::Clean) || !folder) {
            self.cancel_quick();
        } else if folder {
            self.cancel_folder();
        } else if self.show_largest && self.mode == Mode::Explore && self.largest.is_loading() {
            self.cancel_insights();
        } else {
            return false;
        }
        true
    }
}

pub(super) fn stop_button(ui: &mut eframe::egui::Ui, token: &Stop) {
    let pending = stopped(token);
    let label = if pending {
        "Stopping…"
    } else {
        "Stop after current operation"
    };
    if ui
        .add_enabled(!pending, crate::widgets::secondary(label))
        .clicked()
    {
        token.store(true, Ordering::Relaxed);
    }
}
