use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use space_core::{scan_path_with_options, NodeId, ScanProgress, SizeMode, SpaceTree};

use crate::anim::{TransKind, Transition};
use crate::review;
use crate::views::ViewMode;
use crate::volumes;

use super::workers::spawn_bg;
use super::{
    find_path, live_nodes, BasketItem, BgMsg, DeleteSource, Mode, RescanSavedPaths, SpaceApp,
};

pub(super) const HISTORY_LIMIT: usize = 256;

fn remember(history: &mut Vec<NodeId>, focus: NodeId) {
    if history.len() >= HISTORY_LIMIT {
        history.drain(..=history.len() - HISTORY_LIMIT);
    }
    history.push(focus);
}

impl SpaceApp {
    pub(super) fn folder_options(&self) -> space_core::ScanOptions {
        let mut options = self.settings.scan_options();
        if self.settings.checkpoint {
            options.checkpoint_dir = self.cache.as_ref().map(|store| store.dir().to_path_buf());
        }
        options
    }

    pub(super) fn invalidate_largest(&mut self) {
        super::jobs::stop(self.jobs.insights.take());
        super::jobs::stop(self.jobs.comparing.take());
        self.largest.invalidate();
        self.geom = None;
    }

    pub(super) fn remember_folder(&mut self) {
        if let Some(tree) = self.tree.as_deref().filter(|_| !self.cache_offline) {
            crate::locations::capture(&mut self.settings, tree, self.focus, &self.volumes);
        }
    }

    pub(super) fn start_scan(&mut self, path: PathBuf, force: bool) {
        if self.busy && self.jobs.folder.is_none() {
            return;
        }
        self.discard_retry(|r| {
            matches!(
                r,
                super::notices::Retry::Scan(_) | super::notices::Retry::Subtree(..)
            )
        });
        super::jobs::stop(self.jobs.folder.take());
        self.announcements.scan = None;
        self.mode = Mode::Explore;
        self.choosing_target = false;
        if let Some(scan) = self.scan.take() {
            scan.cancel();
        }

        self.remember_folder();
        self.cacheable_scan = self.folder_options().uses_default_index();
        #[cfg(target_os = "macos")]
        self.scoped_folder.release_unrelated(&path);
        let stop = super::jobs::begin(&mut self.jobs.folder);
        if !force
            && self.cacheable_scan
            && self.cache.is_some()
            && self.enqueue_index(super::IndexTask::Load(
                path.clone(),
                self.settings.cache_ttl_days,
                stop,
            ))
        {
            self.busy = true;
            self.status = crate::tr!("Loading cache for {}…", path.display());
            self.tree = None;
            self.progress = None;
            self.caches.invalidate_all();
            self.invalidate_largest();
            return;
        }

        self.begin_filesystem_scan(path);
    }

    pub(super) fn begin_filesystem_scan(&mut self, path: PathBuf) {
        self.jobs.folder = None;
        self.from_cache = false;
        self.cache_stale = false;
        self.cache_offline = false;
        self.skipped_expanded = false;
        self.busy = false;
        self.tree = None;
        self.review.clear();
        self.history_back.clear();
        self.history_fwd.clear();
        self.reset_tree_view_state();
        self.caches.invalidate_all();
        self.invalidate_largest();
        let mut options = self.folder_options();
        self.cacheable_scan = options.uses_default_index();
        if self.cacheable_scan {
            options.expected_items = self
                .recent
                .iter()
                .find(|meta| std::path::Path::new(&meta.root_path) == path)
                .and_then(|meta| meta.file_count)
                .filter(|n| *n > 0);
        }
        self.progress = Some(ScanProgress {
            resumed_dirs: 0,
            elapsed: Duration::ZERO,
            expected_items: options.expected_items,
            files_seen: 0,
            bytes_seen: 0,
            current_path: path.display().to_string(),
            skipped_errors: 0,
        });
        self.status = crate::tr!("Scanning {}…", path.display());
        self.scan = Some(scan_path_with_options(path, options));
    }

    pub(super) fn rescan_current(&mut self) {
        let Some(tree) = &self.tree else { return };
        let path = tree.root_fs_path();
        self.start_scan(path, true);
    }

    pub(super) fn navigate(&mut self, id: NodeId, push_history: bool) {
        let Some(tree) = &self.tree else { return };
        if let Some(target_node) = tree.try_node(id) {
            if !target_node.is_dir {
                return;
            }
            if id == self.focus {
                return;
            }
            let zoom_in = tree.path_to(id).contains(&self.focus) && id != self.focus;
            // Child of current focus → zoom in; otherwise zoom out / sideways.
            let kind = if zoom_in || target_node.parent.is_some_and(|p| p == self.focus) {
                TransKind::ZoomIn
            } else {
                TransKind::ZoomOut
            };
            if push_history {
                remember(&mut self.history_back, self.focus);
                self.history_fwd.clear();
            }
            self.focus = id;
            self.clear_selection();
            self.hovered = None;
            self.transition = if self.settings.reduce_motion {
                None
            } else {
                Some(Transition::start(kind))
            };
            self.invalidate_largest();
            self.schedule_largest();
        }
    }

    pub(super) fn set_view(&mut self, mode: ViewMode) {
        if self.view != mode {
            self.view = mode;
            self.geom = None;
            self.transition = if self.settings.reduce_motion {
                None
            } else {
                Some(Transition::start(TransKind::ViewSwitch))
            };
        }
    }

    pub(super) fn copy_focus_path(&mut self, ctx: &egui::Context) {
        let id = self.selected.or(self.hovered).unwrap_or(self.focus);
        self.copy_node_path(ctx, id);
    }

    pub(super) fn copy_node_path(&mut self, ctx: &egui::Context, id: NodeId) {
        let Some(tree) = &self.tree else { return };
        let Some(node) = tree.try_node(id) else {
            return;
        };
        let target = if node.synthetic {
            node.parent.unwrap_or(tree.root)
        } else {
            id
        };
        let Ok(path) = tree.fs_path(target).into_os_string().into_string() else {
            self.show_error(crate::i18n::t("This path cannot be copied as text.").into());
            return;
        };
        self.status = crate::tr!("Copied {}", path);
        ctx.copy_text(path);
    }

    pub(super) fn percent_of_parent(&self, id: NodeId) -> Option<f32> {
        let tree = self.tree.as_ref()?;
        let node = tree.try_node(id)?;
        let parent = node.parent?;
        let psize = tree.try_node(parent)?.size(self.size_mode).max(1);
        Some((node.size(self.size_mode) as f32 / psize as f32) * 100.0)
    }

    pub(super) fn apply_filter_debounce(&mut self) {
        let ms = self.settings.flags.debounce_filter_ms;
        if let Some(at) = self.filter_edited_at {
            if at.elapsed() >= Duration::from_millis(ms) {
                self.commit_filter_text();
            }
        }
    }

    pub(super) fn persist_settings_from_viewport(&mut self, ctx: &egui::Context) {
        if self.review_path.is_some() {
            return;
        }
        let zoom = ctx.zoom_factor();
        ctx.input(|i| {
            let viewport = i.viewport();
            if viewport.minimized == Some(true)
                || viewport.maximized == Some(true)
                || viewport.fullscreen == Some(true)
            {
                return;
            }
            if let Some(rect) = viewport.inner_rect {
                let size = rect.size() * zoom;
                if size.is_finite()
                    && size.x >= crate::MIN_WINDOW[0]
                    && size.y >= crate::MIN_WINDOW[1]
                {
                    self.settings.window_width = size.x;
                    self.settings.window_height = size.y;
                }
            }
        });
        self.settings.default_view = self.view;
        self.settings.default_size_mode = self.size_mode;
    }

    pub(super) fn parent_target(&self) -> Option<NodeId> {
        self.tree
            .as_ref()?
            .try_node(self.selected.unwrap_or(self.focus))?
            .parent
    }

    pub(super) fn select_parent(&mut self) {
        let Some(parent) = self.parent_target() else {
            return;
        };
        if self
            .tree
            .as_ref()
            .is_some_and(|t| !t.path_to(parent).contains(&self.focus))
        {
            self.navigate(parent, true);
        }
        self.select_single(parent);
    }

    pub(super) fn go_up(&mut self) {
        if let Some(tree) = &self.tree {
            if let Some(parent) = tree.try_node(self.focus).and_then(|n| n.parent) {
                self.navigate(parent, true);
            }
        }
    }

    pub(super) fn go_back(&mut self) {
        if let Some(prev) = self.history_back.pop() {
            remember(&mut self.history_fwd, self.focus);
            self.focus = prev;
            self.clear_selection();
            self.invalidate_largest();
            self.schedule_largest();
        }
    }

    pub(super) fn go_forward(&mut self) {
        if let Some(next) = self.history_fwd.pop() {
            remember(&mut self.history_back, self.focus);
            self.focus = next;
            self.clear_selection();
            self.invalidate_largest();
            self.schedule_largest();
        }
    }

    pub(super) fn reset_tree_view_state(&mut self) {
        self.clear_selection();
        self.hovered = None;
        self.expanded.clear();
        self.tree_rows = Default::default();
        self.tree_revealed = None;
        self.tree_scroll = None;
        self.geom = None;
        self.caches.bump_tree_epoch();
    }

    pub(super) fn select_single(&mut self, id: NodeId) {
        self.selected = Some(id);
        self.selected_set.clear();
        self.selected_set.insert(id);
        self.selection_anchor = Some(id);
    }

    pub(super) fn select_many(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        self.selected_set = ids.into_iter().collect();
        self.selected = self.selected_set.first().copied();
        self.selection_anchor = self.selected;
    }

    pub(super) fn select_visible(&mut self) {
        let ids = self.listed_ids();
        self.select_many(ids.iter().copied());
        self.compact_map = false;
    }

    pub(super) fn clear_selection(&mut self) {
        self.selected = None;
        self.selected_set.clear();
        self.selection_anchor = None;
    }

    pub(super) fn toggle_select_node(&mut self, id: NodeId) {
        if self.selected_set.shift_remove(&id) {
            if self.selected == Some(id) {
                self.selected = self.selected_set.last().copied();
            }
        } else {
            self.selected_set.insert(id);
            self.selected = Some(id);
        }
        self.selection_anchor = self.selected;
    }

    pub(super) fn select_range_in_rows(&mut self, to: NodeId) {
        let anchor = self.selection_anchor.or(self.selected);
        if let Some(a) = anchor {
            if let (Some(i0), Some(i1)) = (
                self.tree_rows.iter().position(|&x| x == a),
                self.tree_rows.iter().position(|&x| x == to),
            ) {
                let (lo, hi) = if i0 <= i1 { (i0, i1) } else { (i1, i0) };
                self.selected_set = self.tree_rows[lo..=hi].iter().copied().collect();
                self.selected = Some(to);
                return;
            }
        }
        self.select_single(to);
    }

    pub(super) fn reset_filters(&mut self) {
        self.filter.clear();
        self.filter_draft.clear();
        self.ext_draft.clear();
        self.min_mb_draft.clear();
        self.max_mb_draft.clear();
        self.filter_edited_at = None;
        self.geom = None;
    }

    pub(super) fn ring_step(&mut self, key: egui::Key) {
        use egui::Key;
        let (
            Some(tree),
            Some(crate::views::GeomCache::Sunburst {
                key: geom_key,
                hits,
                ..
            }),
        ) = (&self.tree, &self.geom)
        else {
            return;
        };
        if geom_key.focus != self.focus {
            return;
        }
        let current = self
            .selected
            .and_then(|id| hits.iter().position(|hit| hit.id == Some(id)));
        let target = match (key, current) {
            (Key::ArrowUp, _) => self
                .selected
                .and_then(|id| tree.try_node(id)?.parent)
                .filter(|parent| {
                    *parent == self.focus || hits.iter().any(|hit| hit.id == Some(*parent))
                }),
            (Key::ArrowDown, Some(index)) => hits
                .iter()
                .filter_map(|hit| hit.id)
                .find(|&id| tree.node(id).parent == hits[index].id),
            (Key::ArrowLeft | Key::ArrowRight, Some(index)) => (1..=hits.len()).find_map(|step| {
                let pos = if key == Key::ArrowLeft {
                    index + hits.len() - step
                } else {
                    index + step
                };
                let hit = &hits[pos % hits.len()];
                (hit.inner == hits[index].inner).then_some(hit.id).flatten()
            }),
            (_, None) => hits.iter().find_map(|hit| hit.id),
            _ => None,
        };
        if let Some(id) = target {
            self.select_single(id);
        }
    }

    pub(super) fn cycle_map_child(&mut self, forward: bool) {
        let Some(tree) = &self.tree else { return };
        let kids: Vec<NodeId> = if !self.filter.is_active() {
            tree.children(self.focus).to_vec()
        } else {
            tree.children(self.focus)
                .iter()
                .copied()
                .filter(|&cid| {
                    let n = tree.node(cid);
                    self.filter.matches_node(n, self.size_mode)
                })
                .collect()
        };
        if kids.is_empty() {
            return;
        }
        let next = match self
            .selected
            .and_then(|s| kids.iter().position(|&c| c == s))
        {
            Some(i) if forward => kids[(i + 1) % kids.len()],
            Some(i) => kids[(i + kids.len() - 1) % kids.len()],
            None if forward => kids[0],
            None => kids[kids.len() - 1],
        };
        self.select_single(next);
    }

    pub(super) fn restore_rescan_tree(
        &mut self,
        mut tree: Arc<SpaceTree>,
        saved: RescanSavedPaths,
    ) {
        if self.size_mode != SizeMode::OnDisk {
            Arc::make_mut(&mut tree).sort_children_by(self.size_mode);
        }
        self.focus = find_path(&tree, &saved.focus).unwrap_or(tree.root);
        self.selected = saved.selected.as_deref().and_then(|p| find_path(&tree, p));
        self.selected_set = saved
            .selected_set
            .iter()
            .filter_map(|p| find_path(&tree, p))
            .collect();
        if self.selected_set.is_empty() {
            self.selected_set.extend(self.selected);
        }
        self.selection_anchor = self.selected;
        self.expanded = saved
            .expanded
            .iter()
            .filter_map(|p| find_path(&tree, p))
            .collect();
        self.review.clear();
        for p in &saved.review {
            if let Some(id) = find_path(&tree, p) {
                if tree.can_review(id) {
                    self.review.push(id);
                }
            }
        }
        self.history_back = saved
            .history_back
            .iter()
            .filter_map(|p| find_path(&tree, p))
            .filter(|&id| id != self.focus)
            .collect();
        self.history_fwd = saved
            .history_fwd
            .iter()
            .filter_map(|p| find_path(&tree, p))
            .filter(|&id| id != self.focus)
            .collect();
        self.hovered = None;
        self.tree_rows = Default::default();
        self.tree_revealed = None;
        self.tree_scroll = None;
        self.geom = None;
        self.cache_stale = false;
        self.from_cache = false;
        self.status = crate::tr!(
            "Rescanned · {} items · {}",
            tree.item_count,
            crate::i18n::bytes(tree.total_size_mode(self.size_mode))
        );
        self.caches.invalidate_all();
        self.tree = Some(tree);
        self.invalidate_largest();
        self.schedule_largest();
        if let Some(tree) = self.tree.clone() {
            self.save_cache_async(tree);
        }
    }

    /// A rule path (may start with `~` or contain a glob): select it in Folders
    /// when the open scan indexed it, otherwise reveal it in Finder.
    pub(super) fn reveal_rule_path(&mut self, raw: &str) {
        let mut path = raw.to_owned();
        if let (Some(rest), Some(home)) = (path.strip_prefix('~'), std::env::var_os("HOME")) {
            path = format!("{}{rest}", home.to_string_lossy());
        }
        // Stop at the first glob component: that folder is what exists.
        let path: PathBuf = PathBuf::from(&path)
            .components()
            .take_while(|c| !c.as_os_str().to_string_lossy().contains(['*', '?', '[']))
            .collect();
        if let Some(id) = self.tree.as_ref().and_then(|t| find_path(t, &path)) {
            let parent = self
                .tree
                .as_ref()
                .and_then(|t| t.try_node(id))
                .and_then(|n| n.parent);
            if let Some(parent) = parent {
                self.navigate(parent, true);
            }
            self.select_single(id);
            self.rules.open = false;
            self.choosing_target = false;
            self.mode = Mode::Explore;
            return;
        }
        crate::widgets::reveal_in_os(&path);
        self.status = crate::tr!("Not in this scan — opened {} in Finder", path.display());
    }

    pub(super) fn open_path(&mut self, ctx: &egui::Context, path: PathBuf, directory: bool) {
        let tx = self.bg_tx.clone();
        let ctx = ctx.clone();
        if let Err(error) = spawn_bg("space-open", move || {
            let result = (|| -> std::io::Result<()> {
                let status = crate::widgets::open_target(&path, directory)?.status()?;
                if !status.success() && !cfg!(target_os = "windows") {
                    return Err(std::io::Error::other(format!(
                        "{} ({status})",
                        path.display()
                    )));
                }
                Ok(())
            })();
            if let Err(err) = result {
                let _ = tx.send(BgMsg::OpenError(err.to_string()));
                ctx.request_repaint();
            }
        }) {
            self.show_error(crate::tr!("Could not open · {}", error));
        }
    }

    pub(super) fn reveal_target(&self) -> Option<PathBuf> {
        let tree = self.tree.as_ref()?;
        let id = self.selected.unwrap_or(self.focus);
        let node = tree.try_node(id)?;
        let target = if node.synthetic { node.parent? } else { id };
        Some(tree.fs_path(target))
    }

    pub(super) fn reveal_selected(&self) {
        if let Some(path) = self.reveal_target() {
            crate::widgets::reveal_in_os(&path);
        }
    }

    pub(super) fn quick_look_selected(&self) {
        let Some(tree) = &self.tree else { return };
        let id = self.selected.or(self.hovered).unwrap_or(self.focus);
        if let Some(n) = tree.try_node(id) {
            if !n.synthetic {
                let path = tree.fs_path(id);
                crate::widgets::quick_look(&path);
            }
        }
    }

    pub(super) fn open_terminal_selected(&self) {
        let Some(tree) = &self.tree else { return };
        let id = self.selected.or(self.hovered).unwrap_or(self.focus);
        if let Some(n) = tree.try_node(id) {
            if !n.synthetic {
                let path = tree.fs_path(id);
                crate::widgets::open_in_terminal(&path);
            }
        }
    }

    pub(super) fn toggle_selected_in_basket(&mut self) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let ids = self.selected_deletable_nodes();
        if let [id] = ids.as_slice() {
            review::toggle_in_tree(&tree, &mut self.review, *id);
        } else if ids.len() > 1 && review::add_many(&tree, &mut self.review, ids) == 0 {
            // All covered. Remove explicitly selected roots only.
            self.review
                .retain(|id| !self.selected_set.contains(id) && Some(*id) != self.selected);
        }
    }

    pub(super) fn open_goto_dialog(&mut self) {
        self.show_goto = true;
        self.focus_goto = true;
        if self.goto_draft.is_empty() {
            if let Some(tree) = &self.tree {
                self.goto_draft = tree.path_string(self.focus);
            }
        }
    }

    pub(super) fn any_modal_open(&self) -> bool {
        self.confirm_delete
            || self.confirm_tm_clean
            || self.delete_report.open
            || self.show_settings
            || self.show_about
            || self.show_shortcuts
            || self.show_goto
            || self.palette.is_some()
            || self.rules.open
            || self.show_tm_panel
    }

    pub(super) fn open_tm_panel(&mut self) {
        self.show_tm_panel = true;
        self.refresh_snapshots();
    }

    pub(super) fn open_rules_panel(&mut self) {
        self.rules.open = true;
        self.rules.error = None;
        self.start_rule_mgr_load();
    }

    pub(super) fn open_junk_panel(&mut self) {
        self.mode = Mode::Clean;
        if !self.junk.loading && !self.downloads.loading {
            self.start_quick_clean_scan();
        }
    }

    pub(crate) fn start_quick_clean_scan(&mut self) {
        self.junk.open_and_scan();
        self.start_junk_scan();
        self.start_downloads_scan();
    }

    pub(super) fn set_mode(&mut self, mode: Mode) {
        if mode == Mode::Clean {
            self.junk.open = true;
            if self.junk.report().is_none() && !self.junk.loading {
                self.start_quick_clean_scan();
            }
        }
        self.mode = mode;
    }

    pub(super) fn review_bytes(&self) -> u64 {
        self.tree
            .as_ref()
            .map(|t| {
                self.caches
                    .review_sets(t, &self.review, self.size_mode)
                    .bytes
            })
            .unwrap_or(0)
    }

    /// Unified Trash queue combining Quick clean, Downloads, and Folders selections.
    pub(crate) fn basket_items(&self) -> Vec<BasketItem> {
        self.caches.basket_items(
            self.tree.as_ref(),
            self.size_mode,
            &self.review,
            &self.junk,
            &self.downloads,
        )
    }

    pub(crate) fn basket_len(&self) -> usize {
        self.caches.basket_len(
            self.tree.as_ref(),
            self.size_mode,
            &self.review,
            &self.junk,
            &self.downloads,
        )
    }

    pub(crate) fn basket_bytes(&self) -> u64 {
        self.caches.basket_bytes(
            self.tree.as_ref(),
            self.size_mode,
            &self.review,
            &self.junk,
            &self.downloads,
        )
    }

    /// "N not in this scan · K snapshots" when the volume holds more than the scan saw.
    pub(super) fn scan_gap_label(&self) -> Option<String> {
        let tree = self.tree.as_ref()?;
        let vol = volumes::match_volume(&self.volumes, &tree.root_path)?;
        if tree.root_path != vol.mount {
            return None;
        }
        let indexed = tree.total_size_mode(self.size_mode);
        let gap = vol.used().checked_sub(indexed.saturating_add(64 << 20))?;
        let snaps = if self.tm_snapshots.is_empty() {
            vol.snapshot_count as usize
        } else {
            self.tm_snapshots.len()
        };
        Some(if snaps > 0 {
            crate::tr!(
                "{} not in this scan · {} snapshots",
                crate::i18n::bytes(gap + (64 << 20)),
                snaps
            )
        } else {
            crate::tr!("{} not in this scan", crate::i18n::bytes(gap + (64 << 20)))
        })
    }

    fn remove_from_basket(&mut self, paths: &[PathBuf]) {
        self.junk.exclude_paths(paths);
        self.downloads.exclude_paths(paths);
        if let Some(tree) = &self.tree {
            let removed: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
            let inside = |path: &Path| path.ancestors().any(|dir| removed.contains(dir));
            self.review.retain(|&id| {
                !inside(&tree.fs_path(id)) && !inside(Path::new(&tree.path_string(id)))
            });
        }
    }

    pub(crate) fn is_direct_delete(&self) -> bool {
        self.delete_source.direct
    }

    pub(crate) fn review_basket(&mut self) {
        if self.busy || self.scan.is_some() || self.any_modal_open() {
            return;
        }
        let items = self.basket_items();
        if items.is_empty() {
            return;
        }
        self.delete_source = DeleteSource {
            items,
            review_only: true,
            ..Default::default()
        };
        self.confirm_delete = true;
    }

    /// Leave the frozen review without applying it. Lookup uses the raw path,
    /// since labels of two distinct entries can normalize to the same text.
    pub(crate) fn show_queued_item(&mut self, path: &std::path::Path) {
        if !self.confirm_delete || self.busy || self.delete_progress.is_some() {
            return;
        }
        let Some(item) = self
            .active_delete_items()
            .iter()
            .find(|item| item.path == path)
        else {
            return;
        };
        let is_finding = matches!(item.origin, super::BasketOrigin::QuickClean { .. });
        let target = self.tree.as_ref().and_then(|tree| {
            let id = tree.find_path(path)?;
            let n = tree.try_node(id)?;
            (tree.fs_path(id) == path && !n.synthetic).then_some((id, n.parent?))
        });
        let download = self.downloads.items().iter().position(|d| d.path == path);
        self.confirm_delete = false;
        self.delete_source = Default::default();
        self.downloads.jump = Default::default();
        self.junk.jump = Default::default();
        if is_finding && self.junk.show_finding(path) {
            self.mode = Mode::Clean;
        } else if let Some(index) =
            download.filter(|&i| self.downloads.is_selected(i) || target.is_none())
        {
            self.mode = Mode::Clean;
            self.downloads.open = true;
            self.downloads.jump = crate::widgets::RowJump::to(index);
        } else if let Some((id, _)) = target {
            self.show_node_in_folders(id);
        } else {
            self.show_error(crate::i18n::t("This row is no longer in the scan.").to_owned());
            return;
        }
        self.status = crate::tr!("Selected {}", path.display());
    }

    /// Open the parent in Folders with the entry selected, dropping a filter that hides it.
    pub(super) fn show_node_in_folders(&mut self, id: NodeId) {
        let Some(parent) = self
            .tree
            .as_ref()
            .and_then(|tree| tree.try_node(id))
            .and_then(|node| node.parent)
        else {
            return;
        };
        self.mode = Mode::Explore;
        self.choosing_target = false;
        self.show_largest = false;
        self.compact_map = false;
        self.navigate(parent, true);
        if self.filter_edited_at.is_some() {
            self.commit_filter_text();
        }
        if self
            .tree
            .as_ref()
            .is_some_and(|tree| !self.filter.matches_node(tree.node(id), self.size_mode))
        {
            self.reset_filters();
        }
        self.select_single(id);
        self.tree_scroll = Some(id);
    }

    pub(crate) fn set_review_order(&mut self, by_path: bool) {
        if self.delete_source.by_path == by_path {
            return;
        }
        self.delete_source.by_path = by_path;
        self.delete_source.regroup();
        if by_path {
            self.delete_source.items.sort_by(|a, b| a.path.cmp(&b.path));
        } else {
            self.delete_source
                .items
                .sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
        }
    }

    pub(crate) fn active_delete_items(&self) -> &[BasketItem] {
        &self.delete_source.items
    }

    pub(crate) fn remove_from_active_delete(&mut self, paths: &[PathBuf]) {
        let removed: HashSet<&PathBuf> = paths.iter().collect();
        self.delete_source
            .items
            .retain(|item| !removed.contains(&item.path));
        self.delete_source.regroup();
        if !self.is_direct_delete() {
            self.remove_from_basket(paths);
        }
    }

    pub(super) fn selected_deletable_nodes(&self) -> Vec<NodeId> {
        self.deletable_selection().collect()
    }

    pub(super) fn deletable_selection(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.tree.iter().flat_map(|tree| {
            let mut live = live_nodes(tree, self.selected_set.len());
            self.selected
                .into_iter()
                .chain(
                    self.selected_set
                        .iter()
                        .copied()
                        .filter(|&id| Some(id) != self.selected),
                )
                .filter(move |&id| tree.can_review(id) && live(id))
        })
    }

    fn confirm_setting_for(&self, method: space_clean::DeleteMethod) -> bool {
        match method {
            space_clean::DeleteMethod::Trash => self.settings.confirm_trash,
            space_clean::DeleteMethod::Permanent => self.settings.confirm_permanent_delete,
        }
    }

    fn request_delete(
        &mut self,
        method: space_clean::DeleteMethod,
        direct: Option<Vec<BasketItem>>,
    ) {
        if self.busy || self.confirm_delete {
            return;
        }
        let mut source = DeleteSource {
            direct: direct.is_some(),
            items: direct.unwrap_or_else(|| self.basket_items()),
            ..Default::default()
        };
        if source.items.is_empty() {
            return;
        }
        if let Some(tree) = &self.tree {
            let root = tree.root_fs_path();
            if source.items.iter().any(|item| item.path.starts_with(&root)) {
                if self.cache_offline {
                    self.show_error(crate::i18n::t(super::volume_watch::NOTICE).to_owned());
                    return;
                }
                source.volume = super::volume_watch::ScanVolume::from_tree(tree);
            }
        }
        self.delete_method = method;
        self.delete_source = source;
        if self.confirm_setting_for(method) {
            self.confirm_delete = true;
        } else {
            self.apply_basket();
        }
    }

    pub(crate) fn request_trash(&mut self) {
        self.request_delete(space_clean::DeleteMethod::Trash, None);
    }

    pub(crate) fn request_permanent_basket(&mut self) {
        self.request_delete(space_clean::DeleteMethod::Permanent, None);
    }

    pub(crate) fn request_delete_nodes(
        &mut self,
        ids: &[NodeId],
        method: space_clean::DeleteMethod,
    ) {
        let Some(tree) = &self.tree else {
            return;
        };
        let mut live = live_nodes(tree, ids.len());
        let raw: Vec<BasketItem> = ids
            .iter()
            .copied()
            .filter(move |&id| tree.can_review(id) && live(id))
            .filter_map(|id| {
                let node = tree.try_node(id)?;
                Some(BasketItem {
                    path: tree.fs_path(id),
                    bytes: node.size(self.size_mode),
                    is_dir: node.is_dir,
                    origin: super::BasketOrigin::Folder,
                })
            })
            .collect();
        self.request_delete_direct(raw, method);
    }

    pub(crate) fn request_delete_direct(
        &mut self,
        items: Vec<BasketItem>,
        method: space_clean::DeleteMethod,
    ) {
        let mut coalesced = space_clean::coalesce_nested_paths(items, |item| item.path.as_path());
        coalesced.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
        self.request_delete(method, Some(coalesced));
    }

    pub(crate) fn basket_item_from_finding(finding: &space_clean::Finding) -> BasketItem {
        BasketItem {
            path: finding.path.clone(),
            bytes: finding.bytes,
            is_dir: finding.is_dir,
            origin: super::BasketOrigin::QuickClean {
                root: finding.root.clone(),
                min_age_days: finding.min_age_days,
                category: finding.category.clone(),
                caution: !crate::junk_panel::is_safe_finding(finding),
            },
        }
    }
}
