//! Search actions always resolve the active listing. Cached rows from the last
//! frame may have belonged to a different query, scan or insight tab.
use super::SpaceApp;
use space_core::NodeId;
use std::rc::Rc;

impl SpaceApp {
    pub(super) fn apply_size_range(&mut self, min: u64, max: Option<u64>) {
        self.min_mb_draft = if min == 0 {
            String::new()
        } else {
            min.to_string()
        };
        self.max_mb_draft = max.map(|v| v.to_string()).unwrap_or_default();
        self.commit_size_fields();
    }

    pub(super) fn commit_size_fields(&mut self) {
        let bytes = |s: &str| -> Result<Option<u64>, ()> {
            let value = s.trim();
            if value.is_empty() {
                return Ok(None);
            }
            value
                .parse::<u64>()
                .ok()
                .and_then(|m| m.checked_mul(1 << 20))
                .map(Some)
                .ok_or(())
        };
        let (min, max) = match (bytes(&self.min_mb_draft), bytes(&self.max_mb_draft)) {
            (Ok(min), Ok(max)) => (min.unwrap_or(0), max),
            _ => (1, Some(0)),
        };
        self.filter.min_size = min;
        self.filter.max_size = max;
        self.geom = None;
    }

    pub(super) fn save_preset(&mut self) -> Result<(), &'static str> {
        self.commit_filter_text();
        let name = self.preset_name.trim();
        if name.is_empty()
            || name.chars().count() > 48
            || !self.filter.is_active()
            || self.filter.regex_invalid
            || self
                .filter
                .max_size
                .is_some_and(|max| max < self.filter.min_size)
        {
            return Err("Enter a name and choose a valid filter.");
        }
        if self
            .settings
            .filter_presets
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case(name))
        {
            return Err("A filter with this name already exists.");
        }
        if self.settings.filter_presets.len() >= 16 {
            return Err("Remove a saved filter before adding another.");
        }
        self.settings
            .filter_presets
            .push((name.to_string(), self.filter.clone()));
        self.preset_name.clear();
        Ok(())
    }

    pub(super) fn use_preset(&mut self, index: usize) {
        if let Some((_, filter)) = self.settings.filter_presets.get(index) {
            self.activate_filter(filter.clone());
        }
    }

    pub(super) fn record_search(&mut self) {
        self.commit_filter_text();
        if self.filter.regex_invalid
            || self.filter.query.trim().is_empty()
            || self.filter.query.len() > 4096
        {
            return;
        }
        let item = (self.filter.query.clone(), self.filter.use_regex);
        self.searches.retain(|old| *old != item);
        self.searches.insert(0, item);
        self.searches.truncate(12);
        if let Some(saved) = &mut self.settings.recent_queries {
            saved.clone_from(&self.searches);
        }
    }
    pub(super) fn replay_search(&mut self, query: String, regex: bool) {
        self.filter_draft = query;
        self.filter.use_regex = regex;
        self.filter.rebuild_regex();
        self.record_search();
        self.geom = None;
    }
    pub(super) fn clear_searches(&mut self) {
        self.searches.clear();
        if let Some(saved) = &mut self.settings.recent_queries {
            saved.clear();
        }
    }

    pub(super) fn activate_filter(&mut self, mut filter: crate::views::ViewFilter) {
        filter.rebuild_regex();
        self.filter_draft.clone_from(&filter.query);
        self.ext_draft.clear();
        self.min_mb_draft = if filter.min_size == 0 {
            String::new()
        } else {
            (filter.min_size >> 20).to_string()
        };
        self.max_mb_draft = filter
            .max_size
            .map(|bytes| (bytes >> 20).to_string())
            .unwrap_or_default();
        self.filter_edited_at = None;
        self.filter = filter;
        self.tree_scroll = None;
        self.geom = None;
    }

    pub(super) fn snapshot_filter(&mut self) {
        if self.settings.saved_filter.is_some() {
            if self.filter_edited_at.is_some() {
                self.commit_filter_text();
            }
            self.settings.saved_filter = Some(self.filter.clone());
        }
    }

    pub(super) fn restore_filter(&mut self) {
        self.searches = self.settings.recent_queries.clone().unwrap_or_default();
        if let Some(filter) = self.settings.saved_filter.clone() {
            self.activate_filter(filter);
        }
    }

    pub(super) fn commit_filter_text(&mut self) {
        if self.filter.query != self.filter_draft {
            self.filter.query.clone_from(&self.filter_draft);
            self.filter.rebuild_regex();
            self.geom = None;
        }
        self.filter_edited_at = None;
    }

    pub(super) fn listed_ids(&mut self) -> Rc<Vec<NodeId>> {
        if self.filter_edited_at.is_some() {
            self.commit_filter_text();
        }
        let Some(tree) = self.tree.as_ref() else {
            return Rc::default();
        };
        let listing = self.caches.contents_listing(
            tree,
            self.focus,
            self.size_mode,
            &self.filter,
            &self.expanded,
            self.show_largest || self.filter.is_active(),
            self.show_largest,
            self.insight_tab,
            &self.largest,
        );
        Rc::clone(&listing.row_ids)
    }

    pub(super) fn can_queue_filtered(&self) -> bool {
        !self.busy
            && !self.cache_offline
            && !self.any_modal_open()
            && self.tree.is_some()
            && self.filter.is_active()
            && !self.filter.regex_invalid
            && self.filter.active_count()
                > usize::from(self.filter.use_regex) + usize::from(self.filter.inverted)
            && self
                .filter
                .max_size
                .is_none_or(|m| m >= self.filter.min_size)
    }

    pub(super) fn queue_filtered(&mut self) {
        let ids = self.listed_ids();
        if !self.can_queue_filtered() {
            return;
        }
        let Some(tree) = &self.tree else {
            return;
        };
        // Folders kept for navigation when filtering by extension are never matches.
        let ext = self.filter.ext.is_some() || !self.filter.exts.is_empty();
        let matches = ids
            .iter()
            .copied()
            .filter(|&id| !ext || !tree.node(id).is_dir);
        let added = crate::review::add_many(tree, &mut self.review, matches);
        self.status = crate::tr!("Added to basket: {}", added);
    }

    /// A file selected via Insights may belong to a deeper directory. Restrict
    /// the operation to its actual siblings, even when the current view is flat.
    pub(super) fn queue_same_extension(&mut self, id: NodeId) {
        if self.busy || self.cache_offline || self.any_modal_open() {
            return;
        }
        if self.filter_edited_at.is_some() {
            self.commit_filter_text();
        }
        let Some(tree) = &self.tree else {
            return;
        };
        let Some(node) = tree.try_node(id) else {
            return;
        };
        let Some(parent) = node.parent else {
            return;
        };
        let ext = node.extension();
        if !tree.can_review(id) || ext.is_empty() || !super::is_live_node(tree, id) {
            return;
        }
        let matches = tree.children(parent).iter().copied().filter(|&sibling| {
            tree.try_node(sibling).is_some_and(|n| {
                n.parent == Some(parent)
                    && n.extension().eq_ignore_ascii_case(ext)
                    && self.filter.matches_node(n, self.size_mode)
            })
        });
        let added = crate::review::add_many(tree, &mut self.review, matches);
        self.status = crate::tr!("Added to basket: {}", added);
    }

    pub(super) fn jump_match(&mut self, previous: bool) {
        self.record_search();
        let ids = self.listed_ids();
        if !self.filter.is_active() {
            return;
        }
        if ids.is_empty() {
            self.tree_scroll = None;
            self.status = crate::i18n::t("Nothing matches").to_owned();
            return;
        }
        let index = self
            .selected
            .and_then(|old| ids.iter().position(|&id| id == old))
            .map_or_else(
                || if previous { ids.len() - 1 } else { 0 },
                |i| {
                    if previous {
                        i.checked_sub(1).unwrap_or(ids.len() - 1)
                    } else {
                        (i + 1) % ids.len()
                    }
                },
            );
        let target = ids[index];
        self.select_single(target);
        self.tree_scroll = Some(target);
        self.compact_map = false;
        self.status = crate::tr!("Match {} of {}", index + 1, ids.len());
    }
}
