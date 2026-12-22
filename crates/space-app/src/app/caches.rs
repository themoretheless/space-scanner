use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use eframe::egui::Color32;
use space_core::{NodeId, SizeMode, SpaceTree};

use crate::downloads::DownloadsState;
use crate::junk_panel::JunkPanelState;
use crate::largest_files::{InsightTab, LargestFiles};
use crate::review;
use crate::theme::{self, MUTED};
use crate::views::{self, ViewFilter};

use super::{basket_total_bytes, live_nodes, BasketItem};

/// Materialize at most this many styled rows, independent of the number
/// of navigable items. A tall viewport reserves two rows of scroll overscan.
pub(super) const MAX_TREE_ROWS: usize = 120;

pub(super) struct TreeRow {
    pub(super) id: NodeId,
    pub(super) depth: usize,
    pub(super) color: Color32,
    pub(super) percent: String,
    pub(super) size_text: String,
    /// Share of the parent folder, 0..=1.
    pub(super) share: f32,
    pub(super) has_kids: bool,
    pub(super) open: bool,
    /// For each ancestor level: does a later sibling follow (draw a guide)?
    pub(super) guides: Vec<bool>,
}

pub(super) struct ContentsListing {
    pub(super) histogram: Option<Box<crate::largest_files::Histogram>>,
    pub(super) ids: Rc<Vec<NodeId>>,
    pub(super) before: usize,
    pub(super) row_ids: Rc<Vec<NodeId>>,
    focus: NodeId,
    flat: bool,
    mode: SizeMode,
    top_colors: std::collections::HashMap<NodeId, Color32>,
    window: RefCell<RowWindow>,
}

#[derive(Default)]
struct RowWindow {
    start: usize,
    rows: Vec<TreeRow>,
}

pub(super) struct ReviewSets {
    pub(super) queued: HashSet<NodeId>,
    pub(super) partial: HashSet<NodeId>,
    pub(super) bytes: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BasketKey {
    tree_ptr: usize,
    tree_epoch: u64,
    size_mode: SizeMode,
    review_sig: u64,
    junk_ver: u64,
    downloads_ver: u64,
}

struct BasketEntry {
    key: BasketKey,
    items: Vec<BasketItem>,
    total_bytes: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ReviewKey {
    tree_ptr: usize,
    tree_epoch: u64,
    size_mode: SizeMode,
    review_sig: u64,
}

struct ReviewEntry {
    key: ReviewKey,
    sets: Rc<ReviewSets>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ContentsKey {
    tree_ptr: usize,
    tree_epoch: u64,
    focus: NodeId,
    size_mode: SizeMode,
    filter_hash: u64,
    flat: bool,
    show_largest: bool,
    insight_tab: Option<InsightTab>,
    largest_gen: u64,
    largest_ready: bool,
    expanded_sig: u64,
    theme_bits: u64,
    units: (crate::i18n::Lang, crate::settings::ByteUnit),
}

struct ContentsEntry {
    key: ContentsKey,
    listing: Rc<ContentsListing>,
}

/// Per-frame memoized derivations for the UI thread, keyed by state versions
/// so unchanged frames perform zero cloning, sorting, or tree walking.
#[derive(Default)]
pub(super) struct AppCaches {
    tree_epoch: Cell<u64>,
    title: Cell<Option<(usize, u64, NodeId)>>,
    basket: RefCell<Option<Rc<BasketEntry>>>,
    review: RefCell<Option<ReviewEntry>>,
    contents: RefCell<Option<ContentsEntry>>,
}

impl AppCaches {
    pub(super) fn changed_title(
        &self,
        tree: Option<&Arc<SpaceTree>>,
        focus: NodeId,
    ) -> Option<String> {
        let key = tree.map(|t| (Arc::as_ptr(t) as usize, self.tree_epoch.get(), focus));
        if self.title.replace(key) == key {
            return None;
        }
        Some(match tree {
            Some(tree) => format!("Space Scanner — {}", tree.path_string(focus)),
            None => "Space Scanner".to_owned(),
        })
    }

    pub(super) fn bump_tree_epoch(&self) {
        self.tree_epoch.set(self.tree_epoch.get().wrapping_add(1));
    }

    pub(super) fn invalidate_all(&self) {
        self.bump_tree_epoch();
        *self.basket.borrow_mut() = None;
        *self.review.borrow_mut() = None;
        *self.contents.borrow_mut() = None;
    }

    fn basket_entry(
        &self,
        tree: Option<&Arc<SpaceTree>>,
        mode: SizeMode,
        review: &[NodeId],
        junk: &JunkPanelState,
        downloads: &DownloadsState,
    ) -> Rc<BasketEntry> {
        let key = BasketKey {
            tree_ptr: tree.map_or(0, |t| Arc::as_ptr(t) as usize),
            tree_epoch: self.tree_epoch.get(),
            size_mode: mode,
            review_sig: review::signature(review),
            junk_ver: junk.selection_version(),
            downloads_ver: downloads.selection_version(),
        };
        if let Some(entry) = self.basket.borrow().as_ref() {
            if entry.key == key {
                return Rc::clone(entry);
            }
        }
        let items = compute_basket_items(tree.map(|t| t.as_ref()), mode, review, junk, downloads);
        let total_bytes = basket_total_bytes(&items);
        let entry = Rc::new(BasketEntry {
            key,
            items,
            total_bytes,
        });
        *self.basket.borrow_mut() = Some(Rc::clone(&entry));
        entry
    }

    pub(super) fn basket_items(
        &self,
        tree: Option<&Arc<SpaceTree>>,
        mode: SizeMode,
        review: &[NodeId],
        junk: &JunkPanelState,
        downloads: &DownloadsState,
    ) -> Vec<BasketItem> {
        self.basket_entry(tree, mode, review, junk, downloads)
            .items
            .clone()
    }

    pub(super) fn basket_len(
        &self,
        tree: Option<&Arc<SpaceTree>>,
        mode: SizeMode,
        review: &[NodeId],
        junk: &JunkPanelState,
        downloads: &DownloadsState,
    ) -> usize {
        self.basket_entry(tree, mode, review, junk, downloads)
            .items
            .len()
    }

    pub(super) fn basket_bytes(
        &self,
        tree: Option<&Arc<SpaceTree>>,
        mode: SizeMode,
        review: &[NodeId],
        junk: &JunkPanelState,
        downloads: &DownloadsState,
    ) -> u64 {
        self.basket_entry(tree, mode, review, junk, downloads)
            .total_bytes
    }

    pub(super) fn review_sets(
        &self,
        tree: &Arc<SpaceTree>,
        review: &[NodeId],
        mode: SizeMode,
    ) -> Rc<ReviewSets> {
        let key = ReviewKey {
            tree_ptr: Arc::as_ptr(tree) as usize,
            tree_epoch: self.tree_epoch.get(),
            size_mode: mode,
            review_sig: review::signature(review),
        };
        if let Some(entry) = self.review.borrow().as_ref() {
            if entry.key == key {
                return Rc::clone(&entry.sets);
            }
        }
        let queued: HashSet<NodeId> = review
            .iter()
            .copied()
            .filter(|&id| tree.try_node(id).is_some())
            .collect();
        let mut partial = HashSet::new();
        for &qid in &queued {
            let mut parent = tree.try_node(qid).and_then(|n| n.parent);
            while let Some(pid) = parent {
                if !partial.insert(pid) {
                    // Ancestor chain from this point up was already inserted.
                    break;
                }
                parent = tree.try_node(pid).and_then(|n| n.parent);
            }
        }
        let bytes = review::queue_bytes(tree, review, mode);
        let sets = Rc::new(ReviewSets {
            queued,
            partial,
            bytes,
        });
        *self.review.borrow_mut() = Some(ReviewEntry {
            key,
            sets: Rc::clone(&sets),
        });
        sets
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn contents_listing(
        &self,
        tree: &Arc<SpaceTree>,
        focus: NodeId,
        mode: SizeMode,
        filter: &ViewFilter,
        expanded: &HashSet<NodeId>,
        flat: bool,
        show_largest: bool,
        insight_tab: InsightTab,
        largest: &LargestFiles,
    ) -> Rc<ContentsListing> {
        let (largest_gen, largest_ready) = if show_largest {
            largest.state_token()
        } else {
            (0, false)
        };
        let key = ContentsKey {
            tree_ptr: Arc::as_ptr(tree) as usize,
            tree_epoch: self.tree_epoch.get(),
            focus,
            size_mode: mode,
            filter_hash: filter.hash64(),
            flat,
            show_largest,
            insight_tab: show_largest.then_some(insight_tab),
            largest_gen,
            largest_ready,
            expanded_sig: if flat { 0 } else { expanded_sig(expanded) },
            theme_bits: views::theme_bits(),
            units: (crate::i18n::get(), crate::i18n::byte_unit()),
        };
        if let Some(entry) = self.contents.borrow().as_ref() {
            if entry.key == key {
                return Rc::clone(&entry.listing);
            }
        }
        let listing = Rc::new(build_contents_listing(
            tree,
            focus,
            mode,
            filter,
            expanded,
            flat,
            show_largest,
            insight_tab,
            largest,
        ));
        *self.contents.borrow_mut() = Some(ContentsEntry {
            key,
            listing: Rc::clone(&listing),
        });
        listing
    }
}

#[inline]
fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

pub(super) fn expanded_sig(expanded: &HashSet<NodeId>) -> u64 {
    let mut xor_acc = 0_u64;
    let mut sum_acc = 0_u64;
    for &id in expanded {
        let z = mix64(id.0 as u64);
        xor_acc ^= z;
        sum_acc = sum_acc.wrapping_add(z);
    }
    let mixed = mix64(expanded.len() as u64) ^ mix64(xor_acc.rotate_left(17) ^ sum_acc);
    mix64(mixed)
}

fn compute_basket_items(
    tree: Option<&SpaceTree>,
    size_mode: SizeMode,
    review: &[NodeId],
    junk: &JunkPanelState,
    downloads: &DownloadsState,
) -> Vec<BasketItem> {
    let mut items = Vec::new();
    // The path sort in coalesce_nested_paths is stable. For identical paths
    // the finding must win so a second selection cannot discard its rule.
    // Use the cached finding.is_dir flag here instead of per-frame lstat syscalls;
    // deletion workers revalidate paths on the background thread right before acting.
    items.extend(
        junk.selected_findings()
            .into_iter()
            .map(|finding| BasketItem {
                path: finding.path,
                bytes: finding.bytes,
                is_dir: finding.is_dir,
                origin: super::BasketOrigin::QuickClean {
                    root: finding.root,
                    min_age_days: finding.min_age_days,
                },
            }),
    );
    if let Some(tree) = tree {
        let mut live = live_nodes(tree, review.len());
        items.extend(
            review
                .iter()
                .copied()
                .filter(|&id| tree.can_review(id) && live(id))
                .filter_map(|id| {
                    let node = tree.try_node(id)?;
                    Some(BasketItem {
                        path: tree.fs_path(id),
                        bytes: node.size(size_mode),
                        is_dir: node.is_dir,
                        origin: super::BasketOrigin::Folder,
                    })
                }),
        );
    }
    items.extend(
        downloads
            .selected_items()
            .into_iter()
            .map(|item| BasketItem {
                path: item.path,
                bytes: item.bytes,
                is_dir: item.is_dir,
                origin: super::BasketOrigin::Download,
            }),
    );
    let mut coalesced = space_clean::coalesce_nested_paths(items, |item| item.path.as_path());
    coalesced.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    coalesced
}

#[allow(clippy::too_many_arguments)]
fn build_contents_listing(
    tree: &SpaceTree,
    focus: NodeId,
    mode: SizeMode,
    filter: &ViewFilter,
    expanded: &HashSet<NodeId>,
    flat: bool,
    show_largest: bool,
    insight_tab: InsightTab,
    largest: &LargestFiles,
) -> ContentsListing {
    let mut histogram = None;
    let mut ids: Vec<NodeId> = if show_largest {
        let data = largest.data();
        match insight_tab {
            InsightTab::Files => data.files.iter().map(|row| row.0).collect(),
            InsightTab::Folders => data.folders.iter().map(|row| row.0).collect(),
            InsightTab::Oldest => data.oldest.iter().map(|row| row.0).collect(),
            InsightTab::Duplicates if largest.checked.is_some() => largest
                .checked
                .iter()
                .flat_map(|r| r.groups.iter().flatten().copied())
                .collect(),
            InsightTab::Duplicates => data
                .duplicates
                .iter()
                .flat_map(|(_, _, nodes)| nodes.iter().copied())
                .collect(),
            InsightTab::Sizes => {
                if let Some(bucket) = largest.bucket {
                    data.extensions
                        .files()
                        .filter(|&id| {
                            crate::largest_files::size_bucket(tree.node(id).size(mode)) == bucket
                        })
                        .collect()
                } else {
                    let mut h = Box::<crate::largest_files::Histogram>::default();
                    for id in data.extensions.files() {
                        h.indexed += 1;
                        let node = tree.node(id);
                        if filter.matches_node(node, mode) {
                            let bytes = node.size(mode);
                            let b = crate::largest_files::size_bucket(bytes);
                            h.bytes[b] += bytes as u128;
                            h.counts[b] += 1;
                        }
                    }
                    histogram = Some(h);
                    Vec::new()
                }
            }
            InsightTab::Types => Vec::new(),
            InsightTab::Consumers => data.consumers.clone(),
        }
    } else {
        tree.children(focus).to_vec()
    };
    let before = ids.len();
    ids.retain(|&c| {
        let Some(n) = tree.try_node(c) else {
            return false;
        };
        filter.matches_node(n, mode)
    });
    if !show_largest || !matches!(insight_tab, InsightTab::Oldest | InsightTab::Duplicates) {
        ids.sort_by_key(|&c| std::cmp::Reverse(tree.node(c).size(mode)));
    }
    let items: Vec<_> = ids
        .iter()
        .take(MAX_TREE_ROWS)
        .map(|&id| {
            let node = tree.node(id);
            (node.name.as_str(), node.is_dir)
        })
        .collect();
    let top_colors = ids
        .iter()
        .copied()
        .zip(theme::sibling_palette(&items))
        .collect();
    let ids = Rc::new(ids);
    let row_ids = if flat || expanded.is_empty() {
        Rc::clone(&ids)
    } else {
        // The index stores children in active size order. A stack of slice
        // iterators uses O(depth) extra space, including in very wide folders.
        let mut visible = Vec::with_capacity(ids.len());
        let mut stack = vec![ids.iter()];
        while let Some(level) = stack.last_mut() {
            let Some(&id) = level.next() else {
                stack.pop();
                continue;
            };
            visible.push(id);
            if expanded.contains(&id) && !tree.children(id).is_empty() {
                stack.push(tree.children(id).iter());
            }
        }
        Rc::new(visible)
    };
    ContentsListing {
        ids,
        histogram,
        before,
        row_ids,
        focus,
        flat,
        mode,
        top_colors,
        window: RefCell::default(),
    }
}

impl ContentsListing {
    pub(super) fn rows(
        &self,
        tree: &SpaceTree,
        expanded: &HashSet<NodeId>,
        range: std::ops::Range<usize>,
    ) -> std::cell::Ref<'_, [TreeRow]> {
        let end = range
            .end
            .min(range.start.saturating_add(MAX_TREE_ROWS))
            .min(self.row_ids.len());
        let start = range.start.min(end);
        {
            let mut window = self.window.borrow_mut();
            if window.start > start || window.start + window.rows.len() < end {
                let pad = (MAX_TREE_ROWS - (end - start)) / 2;
                window.start = start.saturating_sub(pad);
                let upper = (window.start + MAX_TREE_ROWS).min(self.row_ids.len());
                let ids = &self.row_ids[window.start..upper];
                window.rows.clear();
                window
                    .rows
                    .extend(ids.iter().map(|&id| self.row(tree, expanded, id)));
            }
        }
        std::cell::Ref::map(self.window.borrow(), |window| {
            &window.rows[start - window.start..end - window.start]
        })
    }

    fn row(&self, tree: &SpaceTree, expanded: &HashSet<NodeId>, id: NodeId) -> TreeRow {
        let n = tree.node(id);
        let mut top = id;
        let mut guides = Vec::new();
        let mut depth = 0;
        if !self.flat {
            while let Some(parent) = tree.node(top).parent {
                if parent == self.focus || depth >= tree.nodes.len() {
                    break;
                }
                if guides.len() < 20 {
                    guides.push(tree.children(parent).last() != Some(&top));
                }
                top = parent;
                depth += 1;
            }
            guides.reverse();
        }
        let color = if n.synthetic {
            MUTED()
        } else {
            self.top_colors.get(&top).copied().unwrap_or_else(|| {
                let root = tree.node(top);
                theme::color_for(&root.name, root.is_dir)
            })
        };
        let has_kids = !self.flat && n.is_dir && !n.synthetic && !n.children.is_empty();
        let size = n.size(self.mode);
        let parent = n
            .parent
            .map(|p| tree.node(p).size(self.mode))
            .unwrap_or(0)
            .max(1);
        let share = size as f32 / parent as f32;
        let pct = (share * 100.0).round().clamp(0., 100.) as u32;
        let percent = if pct == 0 && share > 0.0 {
            "<1%".to_owned()
        } else {
            format!("{pct}%")
        };
        TreeRow {
            id,
            depth,
            color,
            percent,
            share,
            size_text: crate::i18n::bytes(size),
            has_kids,
            open: has_kids && expanded.contains(&id),
            guides,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::{DownloadItem, DownloadKind};
    use space_core::Node;
    use std::path::PathBuf;

    #[test]
    fn title_is_built_only_on_navigation_or_replacement() {
        let tree = sample_tree();
        let c = AppCaches::default();
        assert!(c.changed_title(None, tree.root).is_none());
        assert!(c.changed_title(Some(&tree), tree.root).is_some());
        assert!(c.changed_title(Some(&tree), tree.root).is_none());
        assert!(c
            .changed_title(Some(&tree), NodeId(1))
            .unwrap()
            .ends_with("sub"));
        c.bump_tree_epoch();
        assert!(c.changed_title(Some(&tree), NodeId(1)).is_some());
        assert_eq!(
            c.changed_title(None, tree.root).as_deref(),
            Some("Space Scanner")
        );
    }

    fn sample_tree() -> Arc<SpaceTree> {
        Arc::new(SpaceTree {
            nodes: vec![
                Node {
                    name: "root".into(),
                    apparent_size: 300,
                    allocated_size: 300,
                    file_count: 2,
                    is_dir: true,
                    synthetic: false,
                    permission_denied: false,
                    birthtime_unix: None,
                    mtime_unix: 1,
                    children: vec![NodeId(1)],
                    parent: None,
                },
                Node {
                    name: "sub".into(),
                    apparent_size: 300,
                    allocated_size: 300,
                    file_count: 2,
                    is_dir: true,
                    synthetic: false,
                    permission_denied: false,
                    birthtime_unix: None,
                    mtime_unix: 1,
                    children: vec![NodeId(2), NodeId(3)],
                    parent: Some(NodeId(0)),
                },
                Node {
                    name: "a.bin".into(),
                    apparent_size: 100,
                    allocated_size: 100,
                    file_count: 1,
                    is_dir: false,
                    synthetic: false,
                    permission_denied: false,
                    birthtime_unix: None,
                    mtime_unix: 1,
                    children: vec![],
                    parent: Some(NodeId(1)),
                },
                Node {
                    name: "b.bin".into(),
                    apparent_size: 200,
                    allocated_size: 200,
                    file_count: 1,
                    is_dir: false,
                    synthetic: false,
                    permission_denied: false,
                    birthtime_unix: None,
                    mtime_unix: 1,
                    children: vec![],
                    parent: Some(NodeId(1)),
                },
            ],
            root: NodeId(0),
            root_path: "/tmp/sample".into(),
            scanned_at_unix: 1,
            item_count: 4,
            skipped_errors: 0,
            hardlink_candidates: 0,
            hardlinks_deduped: 0,
            skipped_roots: Vec::new(),
            volume_key: None,
            max_depth: None,
            include_hidden: None,
            raw_root_bytes: None,
            raw_names: std::collections::HashMap::new(),
        })
    }

    #[test]
    fn sidebar_has_at_most_120_styled_rows_and_keeps_the_entire_navigation_order() {
        let mut tree = sample_tree();
        let inner = Arc::make_mut(&mut tree);
        let dir = NodeId(1);
        let file = inner.node(NodeId(2)).clone();
        let mut expected = inner.children(dir).to_vec();
        for i in 0..5000 {
            let id = NodeId(inner.nodes.len() as u32);
            inner.nodes.push(Node {
                name: format!("item-{i:04}"),
                parent: Some(dir),
                ..file.clone()
            });
            inner.node_mut(dir).children.push(id);
            expected.push(id);
        }
        let caches = AppCaches::default();
        let expanded = HashSet::from([dir]);
        let filter = ViewFilter::default();
        let largest = LargestFiles::default();
        let listing = caches.contents_listing(
            &tree,
            tree.root,
            SizeMode::OnDisk,
            &filter,
            &expanded,
            false,
            false,
            InsightTab::Files,
            &largest,
        );
        assert_eq!(listing.row_ids[0], dir);
        assert_eq!(&listing.row_ids[1..], expected.as_slice());
        for start in (0..listing.row_ids.len()).step_by(23) {
            let end = (start + 23).min(listing.row_ids.len());
            let rows = listing.rows(&tree, &expanded, start..end);
            assert_eq!(
                rows.iter().map(|r| r.id).collect::<Vec<_>>(),
                listing.row_ids[start..end]
            );
            assert!(listing.window.borrow().rows.len() <= 120);
        }
        assert_eq!(listing.rows(&tree, &expanded, 0..5000).len(), 120);
        let flat = caches.contents_listing(
            &tree,
            dir,
            SizeMode::OnDisk,
            &filter,
            &expanded,
            true,
            false,
            InsightTab::Files,
            &largest,
        );
        assert!(Rc::ptr_eq(&flat.ids, &flat.row_ids));
        assert!(flat.top_colors.len() <= 120);
        let last = flat.row_ids.len() - 1;
        assert_eq!(
            flat.rows(&tree, &expanded, last..last + 1)[0].id,
            flat.row_ids[last]
        );
    }

    #[test]
    fn expanded_sig_is_order_independent() {
        let mut a = HashSet::new();
        for n in [1_u32, 7, 42, 99] {
            a.insert(NodeId(n));
        }
        let mut b = HashSet::new();
        for n in [99_u32, 42, 1, 7] {
            b.insert(NodeId(n));
        }
        assert_eq!(expanded_sig(&a), expanded_sig(&b));
        b.remove(&NodeId(42));
        assert_ne!(expanded_sig(&a), expanded_sig(&b));
    }

    #[test]
    fn basket_cache_reuses_and_invalidates_on_selection_change() {
        let tree = sample_tree();
        let caches = AppCaches::default();
        let junk = JunkPanelState::default();
        let mut downloads = DownloadsState::default();
        downloads.set_items(vec![DownloadItem {
            path: PathBuf::from("/tmp/sample/dl.dmg"),
            name: "dl.dmg".into(),
            bytes: 50,
            is_dir: false,
            kind: DownloadKind::Installer,
            age_secs: None,
        }]);
        let mut review = vec![NodeId(2)];

        let p1 = Rc::as_ptr(&caches.basket_entry(
            Some(&tree),
            SizeMode::OnDisk,
            &review,
            &junk,
            &downloads,
        ));
        let p2 = Rc::as_ptr(&caches.basket_entry(
            Some(&tree),
            SizeMode::OnDisk,
            &review,
            &junk,
            &downloads,
        ));
        assert_eq!(p1, p2, "unchanged inputs should reuse cached Rc");
        assert_eq!(
            caches.basket_bytes(Some(&tree), SizeMode::OnDisk, &review, &junk, &downloads),
            100
        );

        downloads.set_selected(0, true);
        let p3 = Rc::as_ptr(&caches.basket_entry(
            Some(&tree),
            SizeMode::OnDisk,
            &review,
            &junk,
            &downloads,
        ));
        assert_ne!(p1, p3);
        assert_eq!(
            caches.basket_bytes(Some(&tree), SizeMode::OnDisk, &review, &junk, &downloads),
            150
        );

        review.push(NodeId(3));
        assert_eq!(
            caches.basket_bytes(Some(&tree), SizeMode::OnDisk, &review, &junk, &downloads),
            350
        );
    }

    #[test]
    fn review_set_cache_matches_queue_bytes() {
        let tree = sample_tree();
        let caches = AppCaches::default();
        let review = vec![NodeId(2)];
        let sets1 = caches.review_sets(&tree, &review, SizeMode::OnDisk);
        let sets2 = caches.review_sets(&tree, &review, SizeMode::OnDisk);
        assert_eq!(Rc::as_ptr(&sets1), Rc::as_ptr(&sets2));
        assert!(sets1.queued.contains(&NodeId(2)));
        assert!(sets1.partial.contains(&NodeId(1)));
        assert!(sets1.partial.contains(&NodeId(0)));
        assert_eq!(
            sets1.bytes,
            review::queue_bytes(&tree, &review, SizeMode::OnDisk)
        );
    }
}
