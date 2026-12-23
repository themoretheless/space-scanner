use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use space_core::{rescan_subtree_cancellable, NodeId, ScanEvent, SizeMode, SpaceTree};

use crate::downloads;
use crate::largest_files::{InsightData, LargestRow};
use crate::tm_clean;
use crate::volumes;

use super::jobs::{begin, stopped};
use super::notices::Retry;
use super::{
    capture_rescan_paths, is_live_node, prune_deleted_from_tree, BasketItem, BgMsg, DeleteSource,
    SpaceApp, TrashOutcome,
};

pub(super) fn spawn_bg(name: &str, f: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .map(|_| ())
}

// Progress is advisory. Keep a delayed UI from accumulating one message
// per item, while terminal status and every individual failure stay lossless.
fn update_progress(tx: &crossbeam_channel::Sender<BgMsg>, event: BgMsg) {
    if tx.len() < 32 {
        let _ = tx.try_send(event);
    }
}

fn cache_summary(tree: &SpaceTree, mode: SizeMode, stale: bool, offline: bool) -> String {
    if offline {
        crate::tr!(
            "Offline disk · cached {} items · {}",
            tree.item_count,
            crate::i18n::bytes(tree.total_size_mode(mode))
        )
    } else if stale {
        crate::tr!(
            "Cached index (stale) · {} items · {} — Rescan recommended",
            tree.item_count,
            crate::i18n::bytes(tree.total_size_mode(mode))
        )
    } else {
        crate::tr!(
            "Loaded cache · {} items · {}",
            tree.item_count,
            crate::i18n::bytes(tree.total_size_mode(mode))
        )
    }
}

fn index_summary(tree: &SpaceTree, mode: SizeMode) -> String {
    let skip = tree.skipped_errors;
    let hl = tree.hardlinks_deduped;
    crate::tr!(
        "Indexed {} items · {}{}{}",
        tree.item_count,
        crate::i18n::bytes(tree.total_size_mode(mode)),
        if skip > 0 {
            crate::tr!(" · {} skipped", skip)
        } else {
            String::new()
        },
        if hl > 0 {
            crate::tr!(" · {} hardlinks deduped", hl)
        } else {
            String::new()
        }
    )
}

fn junk_summary(report: &space_clean::ScanReport) -> String {
    crate::tr!(
        "Junk · {} · {}",
        crate::i18n::bytes(report.total_bytes),
        crate::widgets::count_noun(report.findings.len(), "item")
    )
}

fn with_skipped(mut message: String, skipped: u64) -> String {
    if skipped > 0 {
        message.push_str(&crate::tr!(" · {} skipped", skipped));
    }
    message
}

impl TrashOutcome {
    // File sizes describe the operation. Snapshots, clones and hard links can
    // all prevent a corresponding increase in available volume capacity.
    pub(super) fn summary(&self) -> String {
        let n = self.deleted_paths.len().saturating_sub(self.already_gone);
        let summary = match (self.method, self.errors.is_empty()) {
            (space_clean::DeleteMethod::Permanent, true) => crate::tr!(
                "Deleted {} permanently · item size {}",
                crate::widgets::count_noun(n, "item"),
                crate::i18n::bytes(self.freed_bytes)
            ),
            (space_clean::DeleteMethod::Permanent, false) => crate::tr!(
                "Deleted {} permanently · {} failed",
                crate::widgets::count_noun(n, "item"),
                self.errors.len()
            ),
            (space_clean::DeleteMethod::Trash, true) => crate::tr!(
                "Moved {} to Trash · {}",
                crate::widgets::count_noun(n, "item"),
                crate::i18n::bytes(self.processed_bytes)
            ),
            (space_clean::DeleteMethod::Trash, false) => {
                crate::tr!(
                    "Moved {} · {} failed",
                    crate::widgets::count_noun(n, "item"),
                    self.errors.len()
                )
            }
        };
        if self.already_gone == 0 {
            summary
        } else {
            crate::tr!("{} · Already gone: {}", summary, self.already_gone)
        }
    }
}

impl SpaceApp {
    pub(super) fn refresh_volumes_async(&mut self) {
        self.start_volume_refresh(Duration::from_secs(10), volumes::list_volumes);
    }

    pub(super) fn start_volume_refresh(
        &mut self,
        timeout: Duration,
        list: impl FnOnce(Instant) -> Vec<crate::volumes::VolumeInfo> + Send + 'static,
    ) {
        if self.volume_deadline.is_some() {
            if !self.volumes_loading {
                self.retryable_error(
                    crate::i18n::t("The previous disk check is still finishing.").into(),
                    Retry::Volumes,
                );
            }
            return;
        }
        self.discard_retry(|r| matches!(r, Retry::Volumes));
        let deadline = Instant::now() + timeout;
        self.volumes_loading = true;
        self.volume_deadline = Some(deadline);
        let tx = self.bg_tx.clone();
        if let Err(error) = spawn_bg("space-vols", move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| list(deadline)))
                .map_err(|_| std::io::Error::other("disk worker stopped"));
            let _ = tx.send(BgMsg::Volumes(result));
        }) {
            self.volumes_loading = false;
            self.volume_deadline = None;
            self.retryable_error(
                crate::tr!("Disk refresh failed · {}", error),
                Retry::Volumes,
            );
        }
    }

    fn check_volume_timeout(&mut self) {
        if self.volumes_loading
            && self
                .volume_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.volumes_loading = false;
            self.retryable_error(
                crate::i18n::t("Disk refresh timed out. Keeping the last list.").into(),
                Retry::Volumes,
            );
        }
    }

    pub(super) fn poll_bg(&mut self, ctx: &egui::Context) {
        self.check_volume_timeout();
        let mut got = false;
        let mut start_scan_path = None;
        while let Ok(msg) = self.bg_rx.try_recv() {
            got = true;
            match msg {
                BgMsg::UpdateChecked(result) => self.update_check = result,
                BgMsg::OpenError(err) => self.show_error(crate::tr!("Could not open · {}", err)),
                BgMsg::Volumes(result) => {
                    self.check_volume_timeout();
                    if self.volume_deadline.take().is_some() && !self.volumes_loading {
                        // A late response is stale. It cannot mark a current volume offline.
                        continue;
                    }
                    self.volumes_loading = false;
                    let v = match result {
                        Ok(v) => v,
                        Err(error) => {
                            self.retryable_error(
                                crate::tr!("Disk refresh failed · {}", error),
                                Retry::Volumes,
                            );
                            continue;
                        }
                    };
                    self.volumes = volumes::reconcile(&self.volumes, v);
                    if self.tree.as_ref().is_some_and(|tree| {
                        volumes::enclosing(&self.volumes, &tree.root_fs_path())
                            .is_some_and(|v| v.offline)
                    }) {
                        self.mark_offline();
                    }
                }
                BgMsg::Snapshots(s) => {
                    self.confirm_tm_clean = false;
                    self.tm_snapshots = s;
                    self.tm_loading = false;
                }
                BgMsg::Recent(r) => self.recent = r,
                BgMsg::CacheResult { stop, path, loaded } => {
                    if stopped(&stop) {
                        continue;
                    }
                    self.jobs.folder = None;
                    self.busy = false;
                    match loaded {
                        Some((mut tree, stale, offline)) => {
                            if self.size_mode != SizeMode::OnDisk {
                                Arc::make_mut(&mut tree).sort_children_by(self.size_mode);
                            }
                            self.focus =
                                crate::locations::restore(&self.settings, &tree, &self.volumes);
                            self.review.clear();
                            self.history_back.clear();
                            self.history_fwd.clear();
                            self.reset_tree_view_state();
                            self.cache_stale = stale;
                            self.cache_offline = offline;
                            self.from_cache = true;
                            self.skipped_expanded = false;
                            self.status = cache_summary(&tree, self.size_mode, stale, offline);
                            self.announcements.scan =
                                Some(with_skipped(self.status.clone(), tree.skipped_errors));
                            self.caches.invalidate_all();
                            self.tree = Some(tree);
                            self.progress = None;
                            self.invalidate_largest();
                            self.schedule_largest();
                        }
                        None => {
                            start_scan_path = Some(path);
                        }
                    }
                }
                BgMsg::CacheCleared(removed) => {
                    self.status = crate::tr!("Cleared {} cached scans", removed)
                }
                BgMsg::CacheError(e) => self.show_error(crate::tr!("Index error · {}", e)),
                BgMsg::DownloadsDone(stop, items) => {
                    if stopped(&stop) {
                        continue;
                    }
                    self.jobs.downloads = None;
                    self.downloads.set_items(items);
                }
                BgMsg::RescanDone(stop, _, Ok((tree, saved))) => {
                    if stopped(&stop) {
                        continue;
                    }
                    self.jobs.folder = None;
                    self.busy = false;
                    self.restore_rescan_tree(tree, saved);
                    self.announcements.scan = Some(self.status.clone());
                }
                BgMsg::RescanDone(stop, target_id, Err(e)) => {
                    if stopped(&stop) {
                        continue;
                    }
                    self.jobs.folder = None;
                    self.busy = false;
                    self.retryable_error(
                        crate::tr!("Incremental rescan failed: {}", e),
                        Retry::Subtree(
                            self.tree.as_ref().map(Arc::downgrade).unwrap_or_default(),
                            target_id,
                        ),
                    );
                    self.announcements.scan = Some(self.status.clone());
                }
                BgMsg::DeleteProgress(progress) => {
                    self.delete_progress = Some(progress);
                }
                #[cfg(target_os = "macos")]
                BgMsg::TrashSelection(selection) => {
                    self.recovery.pending = false;
                    self.status = selection.show();
                }
                BgMsg::DeleteDone(Ok(outcome)) => {
                    self.jobs.delete = None;
                    self.busy = false;
                    self.delete_progress = None;
                    self.delete_started = None;
                    self.confirm_delete = false;
                    self.delete_method = space_clean::DeleteMethod::Trash;
                    self.delete_source = DeleteSource::default();
                    if outcome.errors.is_empty() {
                        self.status = outcome.summary()
                    } else {
                        self.show_error(outcome.summary())
                    }
                    self.delete_report.record(&self.status, outcome.errors);
                    #[cfg(target_os = "macos")]
                    {
                        self.recovery.items = outcome.receipts.into();
                    }
                    // The live regions outlast the scan. Keep the visible cleanup result in
                    // status and only update summaries whose underlying rows changed.
                    let previous_report = self.junk.report_version();
                    self.junk.remove_paths(&outcome.deleted_paths);
                    if self.junk.report_version() != previous_report {
                        self.announcements.quick_clean = self.junk.report().map(|report| {
                            with_skipped(junk_summary(report), report.skipped_roots.len() as u64)
                        });
                    }
                    self.downloads.remove_paths(&outcome.deleted_paths);
                    if let Some(tree_arc) = &mut self.tree {
                        let tree_mut = Arc::make_mut(tree_arc);
                        let previous_count = tree_mut.item_count;
                        prune_deleted_from_tree(tree_mut, &outcome.deleted_paths);
                        if tree_mut.item_count != previous_count {
                            self.announcements.scan = Some(if self.from_cache {
                                with_skipped(
                                    cache_summary(
                                        tree_mut,
                                        self.size_mode,
                                        self.cache_stale,
                                        self.cache_offline,
                                    ),
                                    tree_mut.skipped_errors,
                                )
                            } else {
                                index_summary(tree_mut, self.size_mode)
                            });
                        }
                        while !is_live_node(tree_mut, self.focus) {
                            let Some(parent) = tree_mut.try_node(self.focus).and_then(|n| n.parent)
                            else {
                                self.focus = tree_mut.root;
                                break;
                            };
                            self.focus = parent;
                        }
                        let mut live = super::live_nodes(
                            tree_mut,
                            self.review.len() + self.expanded.len() + self.selected_set.len(),
                        );
                        self.review.retain(|&id| live(id));
                        self.expanded.retain(|&id| live(id));
                        self.history_back.retain(|&id| live(id) && id != self.focus);
                        self.history_fwd.retain(|&id| live(id) && id != self.focus);
                        self.selected = self.selected.filter(|&id| live(id));
                        self.selected_set.retain(|&id| live(id));
                        self.selection_anchor = self.selection_anchor.filter(|&id| live(id));
                        self.hovered = self.hovered.filter(|&id| live(id));
                        self.tree_revealed = self.tree_revealed.filter(|&id| live(id));
                        self.geom = None;
                        self.caches.invalidate_all();
                    }
                    self.invalidate_largest();
                    self.schedule_largest();
                    if let Some(tree) = self.tree.clone() {
                        self.save_cache_async(tree);
                    }
                    self.refresh_volumes_async();
                }
                BgMsg::DeleteDone(Err(e)) => {
                    self.jobs.delete = None;
                    self.busy = false;
                    self.delete_progress = None;
                    self.delete_started = None;
                    self.confirm_delete = false;
                    let method = self.delete_method;
                    self.delete_method = space_clean::DeleteMethod::Trash;
                    self.delete_source = DeleteSource::default();
                    self.show_error(match method {
                        space_clean::DeleteMethod::Permanent => {
                            crate::tr!("Delete failed: {}", e.len())
                        }
                        space_clean::DeleteMethod::Trash => crate::tr!("Trash failed: {}", e.len()),
                    });
                    self.delete_report.record(&self.status, e);
                }
                BgMsg::TmCleanDone(report) => {
                    let cancelled = self.jobs.snapshots.take().as_ref().is_some_and(stopped);
                    self.tm_cleaning = false;
                    self.confirm_tm_clean = false;
                    if cancelled && report.errors.is_empty() {
                        self.status = crate::tr!("Stopped · {} snapshots deleted", report.deleted);
                    } else if report.deleted == 0 && report.errors.is_empty() {
                        self.status = crate::tr!(
                            "Snapshots: nothing to remove ({}/{} kept)",
                            report.kept,
                            report.before
                        );
                    } else if report.errors.is_empty() {
                        self.status = crate::tr!(
                            "Removed {} snapshot(s), kept {} · reclaiming APFS space…",
                            report.deleted,
                            report.kept
                        );
                        self.show_tm_panel = false;
                    } else {
                        self.show_error(crate::tr!(
                            "Snapshot cleanup: deleted {} of {}, {} error(s)",
                            report.deleted,
                            report.before,
                            report.errors.len()
                        ));
                    }
                    self.refresh_volumes_async();
                    self.refresh_snapshots();
                }
                BgMsg::RuleManagerLoaded(result) => {
                    self.rule_mgr_loading = false;
                    match result {
                        Ok((manager, present)) => {
                            self.rules.set_present(Arc::clone(&manager.pack), present);
                            self.rule_mgr = Some(manager);
                            self.rules.error = None;
                        }
                        Err(error) => {
                            self.show_error(error.clone());
                            self.rules.error = Some(error);
                        }
                    }
                }
                BgMsg::JunkScanProgress { gen, progress } => {
                    if self.junk.loading && gen == self.junk_scan_gen {
                        self.junk.progress = progress;
                    }
                }
                BgMsg::JunkScanDone {
                    gen,
                    result: Ok(report),
                } => {
                    if gen == self.junk_scan_gen {
                        self.jobs.junk = None;
                        self.junk.set_report(report);
                        if let Some(report) = self.junk.report() {
                            self.status = junk_summary(report);
                            self.announcements.quick_clean = Some(with_skipped(
                                crate::tr!("Quick clean finished · {}", self.status),
                                report.skipped_roots.len() as u64,
                            ));
                        }
                    }
                }
                BgMsg::JunkScanDone {
                    gen,
                    result: Err(e),
                } => {
                    if gen == self.junk_scan_gen {
                        self.jobs.junk = None;
                        self.junk.loading = false;
                        self.junk.scan_started = None;
                        self.junk.error = Some(e.clone());
                        self.retryable_error(crate::tr!("Junk scan failed: {}", e), Retry::Junk);
                        self.announcements.quick_clean = Some(self.status.clone());
                    }
                }
                BgMsg::Compared(token, result) => {
                    if stopped(&token)
                        || !self
                            .jobs
                            .comparing
                            .as_ref()
                            .is_some_and(|t| Arc::ptr_eq(t, &token))
                    {
                        continue;
                    }
                    self.jobs.comparing = None;
                    self.largest.set_checked(Some(result));
                }
                BgMsg::Largest { request, data } => {
                    self.largest.complete_data(request, data);
                }
            }
        }
        if let Some(path) = start_scan_path {
            self.begin_filesystem_scan(path);
        }
        #[cfg(target_os = "macos")]
        if self.recovery.pending {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.volumes_loading
            || self.tm_loading
            || self.tm_cleaning
            || self.busy
            || self.scan.is_some()
            || self.junk.loading
            || self.downloads.loading
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.largest.is_loading() || self.jobs.comparing.is_some() {
            // Don't spin the UI at 20fps while a background walk finishes.
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if got {
            ctx.request_repaint();
        }
    }

    pub(super) fn compare_candidates(&mut self) {
        if self.cache_offline
            || self.busy
            || !self.show_largest
            || self.insight_tab != crate::largest_files::InsightTab::Duplicates
            || self.largest.checked.is_some()
            || self.largest.is_loading()
            || self.jobs.comparing.is_some()
        {
            return;
        }
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let listed: std::collections::HashSet<_> = self.listed_ids().iter().copied().collect();
        let groups: Vec<Vec<NodeId>> = self
            .largest
            .data()
            .duplicates
            .iter()
            .map(|(_, _, nodes)| {
                nodes
                    .iter()
                    .copied()
                    .filter(|id| listed.contains(id))
                    .collect::<Vec<_>>()
            })
            .filter(|nodes| nodes.len() > 1)
            .collect();
        if groups.is_empty() {
            self.status = crate::i18n::t("No visible pairs to compare.").into();
            return;
        }
        let tx = self.bg_tx.clone();
        let stop = begin(&mut self.jobs.comparing);
        if let Err(e) = spawn_bg("space-compare", move || {
            if let Some(matches) = tree.check_candidates(&groups, &stop) {
                let _ = tx.send(BgMsg::Compared(stop, matches));
            }
        }) {
            self.jobs.comparing = None;
            self.show_error(crate::tr!("Could not start comparison: {}", e));
        }
    }

    pub(super) fn schedule_largest(&mut self) {
        if !self.show_largest {
            return;
        }
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let focus = self.focus;
        let mode = self.size_mode;
        let limit = self.settings.largest_limit.clamp(10, 500);
        let minimum = self.largest.minimum;
        let siblings = self.largest.siblings;
        let Some(request) = self.largest.begin_with_limit(focus, mode, limit) else {
            return;
        };
        super::jobs::stop(self.jobs.comparing.take());
        let tx = self.bg_tx.clone();
        let stop = begin(&mut self.jobs.insights);
        let result = spawn_bg("space-largest", move || {
            let to_rows = |ids: Vec<NodeId>| -> Vec<LargestRow> {
                ids.into_iter()
                    .filter_map(|id| {
                        let n = tree.try_node(id)?;
                        (n.size(mode) >= minimum && (minimum == 0 || !n.synthetic))
                            .then(|| (id, n.name.clone(), n.size(mode)))
                    })
                    .collect()
            };
            if stopped(&stop) {
                return;
            }
            let files = to_rows(tree.largest_files_bounded(focus, mode, limit, 8_000));
            if stopped(&stop) {
                return;
            }
            let folders = to_rows(tree.largest_dirs_bounded(focus, mode, limit, 8_000));
            if stopped(&stop) {
                return;
            }
            let mut oldest_ids = tree.oldest_large_files(focus, mode, minimum.max(1 << 20), limit);
            if minimum == 0 && oldest_ids.is_empty() {
                oldest_ids = tree.oldest_large_files(focus, mode, 1, limit);
            }
            let oldest = oldest_ids
                .into_iter()
                .filter_map(|id| {
                    let n = tree.try_node(id)?;
                    Some((id, n.name.clone(), n.size(mode), n.mtime_unix))
                })
                .collect();
            if stopped(&stop) {
                return;
            }
            let duplicates = if siblings {
                tree.duplicate_siblings(focus, mode, minimum, limit)
            } else {
                tree.duplicate_name_size(focus, mode, minimum.max(1), limit)
            }
            .into_iter()
            .map(|g| (g.name, g.size, g.nodes))
            .collect();
            if stopped(&stop) {
                return;
            }
            let extensions = tree.extension_index_at_least(focus, 150_000, mode, minimum);
            let types = extensions
                .groups(mode, limit)
                .into_iter()
                .map(|g| (g.ext, g.total_bytes, g.file_count))
                .collect();
            if stopped(&stop) {
                return;
            }
            let data = InsightData {
                extensions,
                consumers: tree
                    .top_children(focus, mode, limit)
                    .into_iter()
                    .filter(|&id| tree.node(id).size(mode) >= minimum)
                    .collect(),
                files,
                folders,
                oldest,
                duplicates,
                types,
            };
            let _ = tx.send(BgMsg::Largest { request, data });
        });
        if let Err(error) = result {
            self.largest.failed(request);
            self.show_error(format!("Could not start largest-file search: {error}"));
        }
    }

    pub(super) fn incremental_rescan_focus(&mut self) {
        self.incremental_rescan_dir(self.focus);
    }

    pub(super) fn incremental_rescan_dir(&mut self, target_id: NodeId) {
        self.discard_retry(|r| matches!(r, Retry::Subtree(..)));
        let Some(tree) = self.tree.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        let target_name = tree
            .try_node(target_id)
            .map(|n| n.name.clone())
            .unwrap_or_default();
        self.busy = true;
        self.status = crate::tr!("Incremental rescan of {}…", target_name);
        self.announcements.scan = None;
        let mut saved = capture_rescan_paths(
            &tree,
            self.focus,
            self.selected,
            &self.expanded,
            &self.review,
            &self.history_back,
            &self.history_fwd,
        );
        saved.selected_set = self
            .selected_set
            .iter()
            .map(|&id| tree.fs_path(id))
            .collect();
        let opts = self.folder_options();
        self.cacheable_scan &= opts.uses_default_index();
        let tx = self.bg_tx.clone();
        let stop = begin(&mut self.jobs.folder);
        if let Err(err) = spawn_bg("space-rescan", move || {
            let result = rescan_subtree_cancellable(tree.as_ref(), target_id, opts, stop.clone())
                .map(|t| (Arc::new(t), saved));
            let _ = tx.send(BgMsg::RescanDone(stop, target_id, result));
        }) {
            self.jobs.folder = None;
            self.busy = false;
            self.retryable_error(
                crate::tr!("Incremental rescan failed: {}", err),
                Retry::Subtree(
                    self.tree.as_ref().map(Arc::downgrade).unwrap_or_default(),
                    target_id,
                ),
            );
        }
    }

    pub(super) fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(scan) = &self.scan else { return };
        let mut done_tree = None;
        let mut err = None;
        let mut cancelled = false;
        let mut last_prog = None;

        while let Ok(ev) = scan.events.try_recv() {
            match ev {
                ScanEvent::Progress(p) => last_prog = Some(p),
                ScanEvent::Done(t) => done_tree = Some(t),
                ScanEvent::Cancelled => cancelled = true,
                ScanEvent::Error(e) => err = Some(e),
            }
        }

        if let Some(p) = last_prog {
            self.status = crate::tr!(
                "Scanning… {} · {}{}",
                crate::i18n::bytes(p.bytes_seen),
                p.files_seen,
                if p.skipped_errors > 0 {
                    crate::tr!(" · {} skipped", p.skipped_errors)
                } else {
                    String::new()
                }
            );
            self.progress = Some(p);
        }

        if cancelled {
            self.status = crate::i18n::t("Scan cancelled.").into();
            self.announcements.scan = Some(self.status.clone());
            self.scan = None;
            self.progress = None;
            return;
        }

        if let Some(e) = err {
            self.retryable_error(
                crate::tr!("Scan error: {}", e),
                Retry::Scan(scan.requested_root().to_owned()),
            );
            self.announcements.scan = Some(self.status.clone());
            self.scan = None;
            self.progress = None;
            return;
        }

        if let Some(mut tree) = done_tree {
            if self.size_mode != SizeMode::OnDisk {
                tree.sort_children_by(self.size_mode);
            }
            self.status = index_summary(&tree, self.size_mode);
            self.announcements.scan = Some(crate::tr!("Scan finished · {}", self.status));
            self.focus = crate::locations::restore(&self.settings, &tree, &self.volumes);
            self.review.clear();
            self.history_back.clear();
            self.history_fwd.clear();
            self.reset_tree_view_state();
            self.from_cache = false;
            self.cache_stale = false;
            self.cache_offline = false;
            self.skipped_expanded = false;
            let arc = Arc::new(*tree);
            self.save_cache_async(arc.clone());
            self.caches.invalidate_all();
            self.tree = Some(arc);
            self.scan = None;
            self.progress = None;
            self.invalidate_largest();
            self.schedule_largest();
        } else {
            ctx.request_repaint();
        }
    }

    pub(super) fn refresh_snapshots(&mut self) {
        self.confirm_tm_clean = false;
        self.tm_loading = true;
        let tx = self.bg_tx.clone();
        let _ = spawn_bg("space-snaps", move || {
            let _ = tx.send(BgMsg::Snapshots(tm_clean::list_local_snapshots()));
        });
    }

    pub(super) fn apply_tm_clean(&mut self) {
        if self.tm_cleaning || self.tm_loading || !self.confirm_tm_clean || !self.show_tm_panel {
            return;
        }
        self.tm_cleaning = true;
        self.status = crate::i18n::t("Deleting old Time Machine snapshots…").into();
        let tx = self.bg_tx.clone();
        let stop = begin(&mut self.jobs.snapshots);
        let confirmed = self.tm_snapshots.clone();
        if let Err(error) = spawn_bg("space-tm-clean", move || {
            let report = tm_clean::delete_old_tm_locals(&confirmed, &stop);
            let _ = tx.send(BgMsg::TmCleanDone(report));
        }) {
            self.tm_cleaning = false;
            self.jobs.snapshots = None;
            self.show_error(error.to_string());
        }
    }

    pub(super) fn start_rule_mgr_load(&mut self) {
        if self.rule_mgr.is_some() || self.rule_mgr_loading {
            return;
        }
        self.rule_mgr_loading = true;
        let flags = self.settings.flags.clone();
        let tx = self.bg_tx.clone();
        if let Err(error) = spawn_bg("space-rule-load", move || {
            let result = space_clean::RuleManager::load_for_host()
                .map(|mut mgr| {
                    flags.apply_to_rule_prefs(&mut mgr.prefs);
                    let present = space_clean::rules_present_on_disk(
                        mgr.index()
                            .host_positions()
                            .iter()
                            .map(|&pos| &mgr.pack.rules[pos]),
                    );
                    (mgr, present)
                })
                .map_err(|error| error.to_string());
            let _ = tx.send(BgMsg::RuleManagerLoaded(result));
        }) {
            self.rule_mgr_loading = false;
            self.rules.error = Some(error.to_string());
            self.show_error(error.to_string());
        }
    }

    pub(crate) fn start_downloads_scan(&mut self) {
        self.discard_retry(|r| matches!(r, Retry::Downloads));
        self.downloads.loading = true;
        let tx = self.bg_tx.clone();
        let stop = begin(&mut self.jobs.downloads);
        if let Err(err) = spawn_bg("space-downloads", move || {
            let items = downloads::scan_default_downloads(&stop);
            if !stopped(&stop) {
                let _ = tx.send(BgMsg::DownloadsDone(stop, items));
            }
        }) {
            self.jobs.downloads = None;
            self.downloads.loading = false;
            self.retryable_error(crate::tr!("Scan error: {}", err), Retry::Downloads);
        }
    }

    pub(super) fn start_junk_scan(&mut self) {
        self.discard_retry(|r| matches!(r, Retry::Junk));
        let cancel = begin(&mut self.jobs.junk);
        self.junk_scan_gen = self.junk_scan_gen.wrapping_add(1);
        let gen = self.junk_scan_gen;
        self.junk.loading = true;
        self.announcements.quick_clean = None;
        self.junk.error = None;
        self.junk.progress = space_clean::JunkScanProgress::default();
        self.junk.scan_started = Some(Instant::now());
        let prefs = self.rule_mgr.as_ref().map(|m| m.prefs.clone());
        let flags = self.settings.flags.clone();
        let tx = self.bg_tx.clone();
        if let Err(err) = spawn_bg("space-junk-scan", move || {
            if stopped(&cancel) {
                return;
            }
            let mut prefs = prefs.unwrap_or_else(space_clean::RulePrefs::load);
            let cancel_check = Arc::clone(&cancel);
            let result = (|| {
                let dirs = space_clean::default_rules_dirs();
                prefs.migrate_catalog_aliases(&dirs)?;
                flags.apply_to_rule_prefs(&mut prefs);
                // Only the selected rules: the full catalog is for the Rules window.
                let rules = space_clean::load_scan_set(&dirs, &prefs)?;
                let opts = space_clean::ScanOptions {
                    categories: Vec::new(),
                    include_disabled: false,
                    min_age_override: None,
                    prefs_min_age: prefs.min_age,
                    cancel: Some(cancel),
                };
                let progress_tx = tx.clone();
                space_clean::scan_rules_with_progress(&rules, &opts, move |progress| {
                    update_progress(&progress_tx, BgMsg::JunkScanProgress { gen, progress });
                })
            })()
            .map_err(|e| e.to_string());
            if !stopped(&cancel_check) {
                let _ = tx.send(BgMsg::JunkScanDone { gen, result });
            }
        }) {
            self.jobs.junk = None;
            self.junk.loading = false;
            self.junk.scan_started = None;
            self.retryable_error(crate::tr!("Junk scan failed: {}", err), Retry::Junk);
        }
    }

    /// Single-batch deletion worker across Quick clean, Downloads, Folders, or direct targets.
    pub(crate) fn apply_basket(&mut self) {
        if self.busy || self.delete_source.review_only {
            return;
        }
        let items = std::mem::take(&mut self.delete_source.items);
        if items.is_empty() {
            self.confirm_delete = false;
            self.delete_source = DeleteSource::default();
            return;
        }
        let method = self.delete_method;
        self.busy = true;
        self.confirm_delete = true;
        let bytes_total = items
            .iter()
            .fold(0u64, |sum, item| sum.saturating_add(item.bytes));
        self.delete_progress = Some(space_clean::CleanProgress {
            items_total: items.len(),
            bytes_total,
            ..Default::default()
        });
        self.delete_started = Some(Instant::now());
        self.status = match method {
            space_clean::DeleteMethod::Trash => crate::i18n::t("Moving to Trash…").into(),
            space_clean::DeleteMethod::Permanent => crate::i18n::t("Deleting permanently…").into(),
        };
        let tx = self.bg_tx.clone();
        let thread_name = match method {
            space_clean::DeleteMethod::Trash => "space-trash",
            space_clean::DeleteMethod::Permanent => "space-perm-delete",
        };
        let stop = begin(&mut self.jobs.delete);
        let volume = self.delete_source.volume.clone();
        if let Err(error) = spawn_bg(thread_name, move || {
            let result = if volume.is_some_and(|v| !v.matches()) {
                Err(vec![crate::i18n::t(super::volume_watch::NOTICE).to_owned()])
            } else {
                run_delete_cancellable(items, method, &tx, &stop)
            };
            let _ = tx.send(BgMsg::DeleteDone(result));
        }) {
            let _ = self
                .bg_tx
                .send(BgMsg::DeleteDone(Err(vec![error.to_string()])));
        }
    }
}

#[cfg(test)]
fn run_delete_batch(
    items: Vec<BasketItem>,
    method: space_clean::DeleteMethod,
    tx: &crossbeam_channel::Sender<BgMsg>,
) -> Result<TrashOutcome, Vec<String>> {
    run_delete_cancellable(items, method, tx, &false.into())
}

fn run_delete_cancellable(
    items: Vec<BasketItem>,
    method: space_clean::DeleteMethod,
    tx: &crossbeam_channel::Sender<BgMsg>,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<TrashOutcome, Vec<String>> {
    let mut already_gone = 0;
    #[cfg(target_os = "macos")]
    let mut receipts = Vec::new();
    let mut deleted_paths = Vec::new();
    let mut errors = Vec::new();
    let bytes_total = items
        .iter()
        .fold(0u64, |sum, item| sum.saturating_add(item.bytes));
    let mut progress = space_clean::CleanProgress {
        items_total: items.len(),
        bytes_total,
        ..Default::default()
    };
    update_progress(tx, BgMsg::DeleteProgress(progress.clone()));
    let mut candidates = Vec::new();
    for item in items {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        progress.current_path = item.path.clone();
        if space_clean::safety::is_never_touch(&item.path) {
            errors.push(format!("Protected: {}", item.path.display()));
            progress.items_done += 1;
            progress.error_count = errors.len();
            update_progress(tx, BgMsg::DeleteProgress(progress.clone()));
            continue;
        }
        let (rule_root, min_age_days) = match &item.origin {
            super::BasketOrigin::QuickClean {
                root, min_age_days, ..
            } => (root.as_deref(), *min_age_days),
            _ => (None, 0),
        };
        match space_clean::revalidate_path(&item.path, item.is_dir, rule_root, min_age_days, false)
        {
            Ok(true) => {}
            Ok(false) => {
                deleted_paths.push(item.path);
                already_gone += 1;
                progress.items_done += 1;
                update_progress(tx, BgMsg::DeleteProgress(progress.clone()));
                continue;
            }
            Err(reason) => {
                errors.push(format!("{}: {reason}", item.path.display()));
                progress.items_done += 1;
                progress.error_count = errors.len();
                update_progress(tx, BgMsg::DeleteProgress(progress.clone()));
                continue;
            }
        }
        candidates.push(item);
    }

    let mut freed_bytes = 0_u64;
    let mut processed_bytes = 0_u64;
    match method {
        space_clean::DeleteMethod::Trash => {
            candidates.sort_by(|a, b| {
                a.path
                    .parent()
                    .cmp(&b.path.parent())
                    .then_with(|| a.path.cmp(&b.path))
            });
            for chunk in candidates.chunks(space_clean::TRASH_BATCH_SIZE) {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                if let Some(first) = chunk.first() {
                    progress.current_path = first.path.clone();
                    update_progress(tx, BgMsg::DeleteProgress(progress.clone()));
                }
                let paths: Vec<PathBuf> = chunk.iter().map(|item| item.path.clone()).collect();
                #[cfg(target_os = "macos")]
                let references = paths
                    .iter()
                    .map(|p| super::recovery::Receipt::capture(p))
                    .collect::<Vec<_>>();
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let outcomes = space_clean::trash_paths_batch(&paths);
                #[cfg(target_os = "macos")]
                receipts.extend(
                    references
                        .into_iter()
                        .zip(&outcomes)
                        .filter_map(|(r, result)| result.is_ok().then_some(r)),
                );
                for (item, outcome) in chunk.iter().cloned().zip(outcomes) {
                    progress.current_path = item.path.clone();
                    match outcome {
                        Ok(()) => {
                            deleted_paths.push(item.path);
                            progress.items_done += 1;
                            progress.bytes_processed =
                                progress.bytes_processed.saturating_add(item.bytes);
                            if item.is_dir {
                                progress.folders_done += 1;
                            } else {
                                progress.files_done += 1;
                            }
                        }
                        Err(e) => {
                            errors.push(format!("{}: {e}", item.path.display()));
                            progress.items_done += 1;
                            progress.error_count = errors.len();
                        }
                    }
                }
                update_progress(tx, BgMsg::DeleteProgress(progress.clone()));
            }
            processed_bytes = progress.bytes_processed;
        }
        space_clean::DeleteMethod::Permanent => {
            let perm_candidates: Vec<space_clean::DeleteCandidate> = candidates
                .iter()
                .map(|item| space_clean::DeleteCandidate {
                    path: item.path.clone(),
                    bytes: item.bytes,
                    is_dir: item.is_dir,
                })
                .collect();
            let outcomes = space_clean::delete_candidates_until_cancelled(
                &perm_candidates,
                progress.clone(),
                stop,
                |p| {
                    progress = p.clone();
                    update_progress(tx, BgMsg::DeleteProgress(p));
                },
            );
            for (item, outcome) in candidates.into_iter().zip(outcomes) {
                match outcome {
                    Ok(stats) => {
                        deleted_paths.push(item.path);
                        if stats.already_gone {
                            already_gone += 1;
                        } else {
                            processed_bytes = processed_bytes.saturating_add(item.bytes);
                            freed_bytes = freed_bytes.saturating_add(item.bytes);
                        }
                    }
                    Err(e) => errors.push(format!("{}: {e}", item.path.display())),
                }
            }
            processed_bytes = processed_bytes.max(progress.bytes_processed);
            freed_bytes = freed_bytes.max(progress.bytes_freed);
        }
    }
    let remaining = progress.items_total.saturating_sub(progress.items_done);
    if remaining > 0 && stop.load(std::sync::atomic::Ordering::Relaxed) {
        errors.push(crate::tr!("Stopped · {} items left untouched", remaining));
    }
    if deleted_paths.is_empty() && !errors.is_empty() {
        return Err(errors);
    }

    Ok(TrashOutcome {
        already_gone,
        #[cfg(target_os = "macos")]
        receipts,
        deleted_paths,
        processed_bytes,
        freed_bytes,
        method,
        errors,
    })
}

#[cfg(test)]
mod permanent_delete_tests {
    use super::*;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("space-app-{label}-{}-{nanos}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn progress_backlog_does_not_hide_completion() {
        let (tx, rx) = crossbeam_channel::unbounded();
        for _ in 0..10_000 {
            update_progress(&tx, BgMsg::DeleteProgress(Default::default()));
        }
        tx.send(BgMsg::DeleteDone(Err(vec!["failed".into()])))
            .unwrap();
        assert_eq!(rx.len(), 33);
        assert!(matches!(
            rx.try_iter().last(),
            Some(BgMsg::DeleteDone(Err(_)))
        ));
    }

    #[test]
    fn stopped_delete_does_not_touch_pending_files() {
        let dir = TestDir::new("cancel");
        let target = dir.path().join("keep");
        fs::write(&target, b"safe").unwrap();
        let (tx, _rx) = crossbeam_channel::unbounded();
        for method in [
            space_clean::DeleteMethod::Permanent,
            space_clean::DeleteMethod::Trash,
        ] {
            let result = run_delete_cancellable(
                vec![BasketItem {
                    path: target.clone(),
                    bytes: 4,
                    is_dir: false,
                    origin: crate::app::BasketOrigin::Folder,
                }],
                method,
                &tx,
                &true.into(),
            );
            assert!(result.is_err());
            assert_eq!(fs::read(&target).unwrap(), b"safe");
        }
        let stop = std::sync::atomic::AtomicBool::new(false);
        let first = dir.path().join("first");
        fs::write(&first, b"gone").unwrap();
        let candidates = [first.clone(), target.clone()].map(|path| space_clean::DeleteCandidate {
            path,
            bytes: 4,
            is_dir: false,
        });
        let results = space_clean::delete_candidates_until_cancelled(
            &candidates,
            Default::default(),
            &stop,
            |_| stop.store(true, std::sync::atomic::Ordering::Relaxed),
        );
        assert_eq!(results.len(), 1);
        assert!(results[0].is_ok());
        assert!(!first.exists());
        assert_eq!(fs::read(&target).unwrap(), b"safe");
    }

    #[test]
    fn run_delete_batch_permanent_removes_readonly_tree_and_preserves_symlink_target() {
        let dir = TestDir::new("perm-delete");
        let outside = dir.path().join("outside.txt");
        fs::write(&outside, b"keep").unwrap();

        let target = dir.path().join("victim");
        let nested = target.join("sub");
        fs::create_dir_all(&nested).unwrap();
        let ro_file = nested.join("ro.bin");
        fs::write(&ro_file, vec![7_u8; 64]).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, nested.join("link")).unwrap();
            fs::set_permissions(&ro_file, fs::Permissions::from_mode(0o444)).unwrap();
            fs::set_permissions(&nested, fs::Permissions::from_mode(0o555)).unwrap();
        }

        let (tx, rx) = crossbeam_channel::unbounded();
        let outcome = run_delete_batch(
            vec![BasketItem {
                path: target.clone(),
                bytes: 64,
                is_dir: true,
                origin: crate::app::BasketOrigin::Folder,
            }],
            space_clean::DeleteMethod::Permanent,
            &tx,
        )
        .expect("permanent batch succeeds");

        assert!(!target.exists());
        assert!(outside.exists());
        assert_eq!(outcome.deleted_paths, vec![target]);
        assert_eq!(outcome.freed_bytes, 64);
        assert_eq!(outcome.method, space_clean::DeleteMethod::Permanent);
        assert!(outcome.errors.is_empty());
        let progress_msgs: Vec<_> = rx
            .try_iter()
            .filter(|m| matches!(m, BgMsg::DeleteProgress(_)))
            .collect();
        assert!(!progress_msgs.is_empty());
    }

    #[test]
    fn partial_report_distinguishes_missing_from_success_and_keeps_every_error() {
        let dir = TestDir::new("partial-report");
        let valid = dir.path().join("only-target");
        fs::write(&valid, b"ok").unwrap();
        let item = |name: &str, is_dir: bool| BasketItem {
            path: dir.path().join(name),
            is_dir,
            bytes: 2,
            origin: crate::app::BasketOrigin::Folder,
        };
        let mut items = vec![item("only-target", false), item("gone", false)];
        for i in 0..21 {
            let bad = item(&format!("keep-{i:02}"), true);
            fs::write(&bad.path, b"no").unwrap();
            items.push(bad);
        }
        let (tx, _rx) = crossbeam_channel::unbounded();
        let out = run_delete_batch(items, space_clean::DeleteMethod::Permanent, &tx).unwrap();
        assert_eq!(out.processed_bytes, 2);
        assert_eq!(out.already_gone, 1);
        assert_eq!(out.errors.len(), 21);
        assert!(!valid.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 21);
        let mut report = super::super::DeleteReport::default();
        report.record(&out.summary(), out.errors);
        assert!(report.open);
        let text = report.text();
        for i in 0..21 {
            assert!(text.contains(&format!("keep-{i:02}")));
        }
        report.record("OK", vec![]);
        assert!(!report.open && report.errors.is_empty());
    }

    #[test]
    fn basket_item_from_finding_preserves_rule_guard() {
        let finding = space_clean::Finding {
            rule_id: "r1".into(),
            category: "Caches".into(),
            risk: "safe".into(),
            path: PathBuf::from("/tmp/example-cache"),
            bytes: 128,
            is_dir: true,
            report_only: false,
            root: Some(PathBuf::from("/tmp")),
            min_age_days: 7,
            modified_unix: None,
        };
        let item = SpaceApp::basket_item_from_finding(&finding);
        assert!(item.is_dir);
        assert_eq!(item.bytes, 128);
        assert_eq!(
            item.origin,
            crate::app::BasketOrigin::QuickClean {
                root: Some(PathBuf::from("/tmp")),
                min_age_days: 7,
                category: "Caches".into(),
                caution: false,
            }
        );
    }

    #[test]
    fn run_delete_batch_trash_revalidates_age_and_symlink_swap() {
        let dir = TestDir::new("trash-revalidate");
        let fresh_file = dir.path().join("modified.bin");
        fs::write(&fresh_file, b"updated").unwrap();

        let (tx, _rx) = crossbeam_channel::unbounded();
        let err = run_delete_batch(
            vec![BasketItem {
                path: fresh_file.clone(),
                bytes: 7,
                is_dir: false,
                origin: crate::app::BasketOrigin::QuickClean {
                    root: Some(dir.path().to_path_buf()),
                    min_age_days: 3,
                    category: "cache".into(),
                    caution: false,
                },
            }],
            space_clean::DeleteMethod::Trash,
            &tx,
        )
        .unwrap_err();
        assert_eq!(err.len(), 1);
        assert!(err[0].contains("modified"), "unexpected: {err:?}");
        assert!(fresh_file.exists(), "fresh file must not be trashed");

        #[cfg(unix)]
        {
            let link = dir.path().join("swapped-link");
            std::os::unix::fs::symlink(&fresh_file, &link).unwrap();
            let swap_err = run_delete_batch(
                vec![BasketItem {
                    path: link.clone(),
                    bytes: 7,
                    is_dir: false,
                    origin: crate::app::BasketOrigin::Folder,
                }],
                space_clean::DeleteMethod::Trash,
                &tx,
            )
            .unwrap_err();
            assert_eq!(swap_err.len(), 1);
            assert!(swap_err[0].contains("symlink"), "unexpected: {swap_err:?}");
            assert!(link.symlink_metadata().is_ok());
        }
    }
}
