use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use regex_automata::{meta::Regex, util::syntax};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SizeMode {
    Apparent,
    #[default]
    OnDisk,
}

// Use the actual ordered record fields for both serde and the cache fingerprint.
// Documentation, whitespace and default values do not affect the wire format.
macro_rules! cache_record {
    ($(#[$attr:meta])* pub struct $name:ident { $($(#[$field_attr:meta])* pub $field:ident: $ty:ty,)* })=>{
        $(#[$attr])*
        pub struct $name {
            $($(#[$field_attr])* pub $field:$ty,)*
        }

        impl $name {
            pub(crate) const WIRE_FIELDS:&'static str = concat!(stringify!($name),"{",$(stringify!($field),":",stringify!($ty),",",)*"}");
        }
    }
}

cache_record! {
    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct Node {
        pub name: String,
        /// Logical size (sum of file lengths / subtree).
        pub apparent_size: u64,
        /// Allocated on-disk size (st_blocks*512), hardlink-deduped in scan.
        pub allocated_size: u64,
        /// Descendant file count (dirs count nested files; files are 1).
        pub file_count: u64,
        pub is_dir: bool,
        /// Aggregated placeholder for small files, not a filesystem path.
        pub synthetic: bool,
        /// Access was denied somewhere in this directory. Totals can be incomplete.
        #[serde(default)]
        pub permission_denied: bool,
        #[serde(default)]
        pub mtime_unix: u64,
        /// Creation time where available. Unix ctime is a metadata-change time.
        #[serde(default)]
        pub birthtime_unix:Option<std::num::NonZeroU64>,
        /// Children pre-sorted by allocated_size desc at scan time.
        pub children: Vec<NodeId>,
        pub parent: Option<NodeId>,
    }
}

impl Node {
    pub fn extension(&self) -> &str {
        if self.is_dir || self.synthetic {
            ""
        } else {
            file_ext(&self.name)
        }
    }

    pub fn can_review(&self) -> bool {
        self.parent.is_some() && !self.synthetic && !self.permission_denied
    }

    pub fn size(&self, mode: SizeMode) -> u64 {
        match mode {
            SizeMode::Apparent => self.apparent_size,
            SizeMode::OnDisk => self.allocated_size,
        }
    }
}

cache_record! {
    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct SpaceTree {
        /// Digest of the scanned volume, used to reject stale asynchronous saves.
        #[serde(default)]
        pub volume_key:Option<[u8;16]>,
        /// Depth relative to the root. Directory totals are partial when limited.
        #[serde(default)]
        pub max_depth:Option<u16>,
        /// Whether the reader allowed dot-prefixed entries. Unknown for a
        /// legacy tree or a tree assembled under different policies.
        #[serde(default)]
        pub include_hidden:Option<bool>,
        pub root_path: String,
        pub nodes: Vec<Node>,
        pub root: NodeId,
        pub scanned_at_unix: u64,
        pub item_count: u64,
        pub skipped_errors: u64,
        /// Files encountered with link count > 1. Used to preserve exact
        /// allocated-size accounting during incremental subtree rescans.
        pub hardlink_candidates: u64,
        pub hardlinks_deduped: u64,
        /// Bounded sample of directories/subpaths skipped during scan.
        #[serde(default)]
        pub skipped_roots: Vec<String>,
        /// Exact raw filesystem bytes for `root` and any node whose `name` was
        /// NFC-normalized or lossily UTF-8 decoded. Sparse: empty on ASCII/NFC trees.
        #[serde(default)]
        pub raw_root_bytes: Option<Box<[u8]>>,
        #[serde(default)]
        pub raw_names: HashMap<u32, Box<[u8]>>,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub name: String,
    pub size: u64,
    pub nodes: Vec<NodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtGroup {
    pub ext: String,
    pub total_bytes: u64,
    pub file_count: u64,
}

/// An optional, snapshot-scoped side table. The interactive insights worker
/// retains it, while one-shot aggregate queries need not allocate member lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionIndex {
    buckets: HashMap<String, ExtensionBucket>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ExtensionBucket {
    ids: Vec<NodeId>,
    on_disk: u64,
    apparent: u64,
}

impl ExtensionIndex {
    /// All individual files in this snapshot, omitting synthetic aggregates.
    pub fn files(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.buckets.values().flat_map(|b| b.ids.iter().copied())
    }

    pub fn members(&self, ext: &str) -> &[NodeId] {
        let mut scratch = String::new();
        self.buckets
            .get(ascii_lowercase(ext.trim_start_matches('.'), &mut scratch))
            .map_or(&[], |b| b.ids.as_slice())
    }

    pub fn groups(&self, mode: SizeMode, limit: usize) -> Vec<ExtGroup> {
        if limit == 0 {
            return Vec::new();
        }
        let groups = self
            .buckets
            .iter()
            .map(|(ext, b)| ExtGroup {
                ext: ext.clone(),
                total_bytes: match mode {
                    SizeMode::OnDisk => b.on_disk,
                    SizeMode::Apparent => b.apparent,
                },
                file_count: b.ids.len() as u64,
            })
            .collect();
        rank_extensions(groups, limit)
    }
}

fn rank_extensions(mut groups: Vec<ExtGroup>, limit: usize) -> Vec<ExtGroup> {
    sort_prefix(&mut groups, limit, |a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| b.file_count.cmp(&a.file_count))
            .then_with(|| a.ext.cmp(&b.ext))
    });
    groups
}

#[derive(Debug, Clone, Default)]
pub struct FindQuery {
    pub name_pattern: Option<String>,
    pub use_regex: bool,
    pub exts: Vec<String>,
    pub min_bytes: Option<u64>,
    pub max_bytes: Option<u64>,
    pub dirs_only: bool,
    pub files_only: bool,
    pub min_age_days: Option<u64>,
    /// Visit cap; `0` means unbounded.
    pub max_visit: usize,
}

impl SpaceTree {
    /// A depth-limited scan cannot authorize deleting any directory subtree.
    pub fn can_review_node(&self, node: &Node) -> bool {
        node.can_review() && !(node.is_dir && self.max_depth.is_some())
    }
    pub fn can_review(&self, id: NodeId) -> bool {
        self.try_node(id).is_some_and(|n| self.can_review_node(n))
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0 as usize]
    }

    pub fn try_node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0 as usize)
    }

    pub fn try_node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(id.0 as usize)
    }

    /// Pre-sorted children (no clone).
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.try_node(id)
            .map_or(&[], |node| node.children.as_slice())
    }

    /// Compatibility: returns owned sorted list (already sorted).
    pub fn children_sorted(&self, id: NodeId) -> Vec<NodeId> {
        self.children(id).to_vec()
    }

    /// A non-overlapping partition of this directory, ranked by the requested
    /// mode even when the index was written using a different display mode.
    pub fn top_children(&self, id: NodeId, mode: SizeMode, limit: usize) -> Vec<NodeId> {
        let mut ids = self.children(id).to_vec();
        sort_prefix(&mut ids, limit, |&a, &b| {
            self.compare_nodes(a, b, mode).then_with(|| a.0.cmp(&b.0))
        });
        ids
    }

    pub fn path_to(&self, id: NodeId) -> Vec<NodeId> {
        let mut chain = Vec::new();
        let mut cur = Some(id);
        let limit = self.nodes.len();
        while let Some(n) = cur {
            if chain.len() >= limit {
                break;
            }
            let Some(node) = self.try_node(n) else {
                break;
            };
            chain.push(n);
            cur = node.parent;
        }
        chain.reverse();
        chain
    }

    pub fn breadcrumb_names(&self, id: NodeId) -> Vec<String> {
        self.path_to(id)
            .into_iter()
            .filter_map(|n| self.try_node(n).map(|node| node.name.clone()))
            .collect()
    }

    pub fn total_size(&self) -> u64 {
        self.try_node(self.root).map_or(0, |n| n.allocated_size)
    }

    pub fn total_size_mode(&self, mode: SizeMode) -> u64 {
        self.try_node(self.root).map_or(0, |n| n.size(mode))
    }

    /// Normalize names to NFC (macOS often stores NFD; UI fonts expect NFC).
    pub fn normalize_unicode_names(&mut self) {
        use unicode_normalization::UnicodeNormalization;
        if !self.root_path.is_ascii() {
            let nfc: String = self.root_path.nfc().collect();
            if self.raw_root_bytes.is_none() {
                self.raw_root_bytes = raw_name_if_distinct(OsStr::new(&self.root_path), &nfc);
            }
            self.root_path = nfc;
        }
        for (index, node) in self.nodes.iter_mut().enumerate() {
            if node.name.is_ascii() {
                continue;
            }
            let nfc: String = node.name.nfc().collect();
            if nfc != node.name {
                if index != self.root.0 as usize && !node.synthetic {
                    self.raw_names.entry(index as u32).or_insert_with(|| {
                        encode_raw_os_str(OsStr::new(&node.name)).into_boxed_slice()
                    });
                }
                node.name = nfc;
            }
        }
    }

    pub fn path_string(&self, id: NodeId) -> String {
        let chain = self.path_to(id);
        if chain.is_empty() {
            return self.root_path.clone();
        }
        let root = self.root_path.trim_end_matches('/');
        let capacity = root.len()
            + chain
                .iter()
                .skip(1)
                .filter_map(|&node| self.try_node(node).map(|n| n.name.len() + 1))
                .sum::<usize>();
        let mut path = String::with_capacity(capacity.max(1));
        path.push_str(root);
        for &node in chain.iter().skip(1) {
            if let Some(n) = self.try_node(node) {
                path.push('/');
                path.push_str(&n.name);
            }
        }
        if path.is_empty() && self.root_path.starts_with('/') {
            path.push('/');
        }
        path
    }

    /// Reconstructs the exact filesystem `PathBuf` for `id`, preserving raw
    /// NFD or non-UTF-8 component bytes recorded during scanning.
    pub fn fs_path(&self, id: NodeId) -> PathBuf {
        let chain = self.path_to(id);
        let mut out = self.root_fs_path();
        for &nid in chain.iter().skip(1) {
            if let Some(raw) = self.raw_names.get(&nid.0) {
                out.push(decode_raw_os_string(raw));
            } else if let Some(n) = self.try_node(nid) {
                out.push(&n.name);
            }
        }
        out
    }

    /// Exact `PathBuf` for the tree's root directory.
    pub fn root_fs_path(&self) -> PathBuf {
        if let Some(raw) = &self.raw_root_bytes {
            PathBuf::from(decode_raw_os_string(raw))
        } else {
            PathBuf::from(&self.root_path)
        }
    }

    /// Locates the `NodeId` for `path`, matching either exact raw filesystem
    /// bytes or NFC-normalized display names (e.g. macOS NFD vs NFC paths).
    pub fn find_path(&self, path: &Path) -> Option<NodeId> {
        use unicode_normalization::UnicodeNormalization;

        let root_fs = self.root_fs_path();
        let rel = path
            .strip_prefix(&root_fs)
            .or_else(|_| path.strip_prefix(&self.root_path))
            .ok()?;
        let mut id = self.root;
        for comp in rel.components() {
            let comp_os = comp.as_os_str();
            let comp_raw = encode_raw_os_str(comp_os);
            // NFC-equivalent names can coexist on byte-sensitive filesystems.
            // Prefer a byte match and only use a unique display-name fallback.
            let children = self.children(id);
            if let Some(exact) = children.iter().copied().find(|cid| {
                self.try_node(*cid).is_some_and(|n| {
                    !n.synthetic
                        && self.raw_names.get(&cid.0).map_or_else(
                            || OsStr::new(&n.name) == comp_os,
                            |raw| raw.as_ref() == comp_raw.as_slice(),
                        )
                })
            }) {
                id = exact;
                continue;
            }
            let comp_nfc: String = comp_os.to_str()?.nfc().collect();
            let mut by_display = children.iter().copied().filter(|cid| {
                self.try_node(*cid)
                    .is_some_and(|n| !n.synthetic && n.name == comp_nfc)
            });
            id = by_display.next()?;
            if by_display.next().is_some() {
                return None;
            }
        }
        Some(id)
    }

    /// Validate structural invariants after cache load or mutation.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.nodes.is_empty() {
            return Err("empty node table");
        }
        let len = self.nodes.len();
        let root_idx = self.root.0 as usize;
        if root_idx >= len {
            return Err("root index out of bounds");
        }
        if self.nodes[root_idx].parent.is_some() {
            return Err("root node must not have parent");
        }
        for (idx, node) in self.nodes.iter().enumerate() {
            if let Some(parent) = node.parent {
                let p_idx = parent.0 as usize;
                if p_idx >= len || p_idx == idx {
                    return Err("invalid parent reference");
                }
            }
            for &child in &node.children {
                if child.0 as usize >= len {
                    return Err("child index out of bounds");
                }
            }
        }
        let mut visited = vec![false; len];
        visited[root_idx] = true;
        let mut stack = vec![self.root];
        while let Some(nid) = stack.pop() {
            for &cid in &self.nodes[nid.0 as usize].children {
                let cidx = cid.0 as usize;
                if visited[cidx] {
                    return Err("cycle or duplicate edge in tree");
                }
                if self.nodes[cidx].parent != Some(nid) {
                    return Err("child parent mismatch");
                }
                visited[cidx] = true;
                stack.push(cid);
            }
        }
        Ok(())
    }

    /// Largest files under `id`, bounded walk (avoids UI freezes on huge trees).
    pub fn largest_files(&self, id: NodeId, mode: SizeMode, limit: usize) -> Vec<NodeId> {
        self.largest_files_bounded(id, mode, limit, 25_000)
    }

    pub fn largest_files_bounded(
        &self,
        id: NodeId,
        mode: SizeMode,
        limit: usize,
        max_visit: usize,
    ) -> Vec<NodeId> {
        // This query counts its starting node and includes synthetic files.
        self.ranked_nodes(std::slice::from_ref(&id), mode, limit, max_visit, |node| {
            !node.is_dir
        })
    }

    /// Largest descendant directories under `id`.
    pub fn largest_dirs(&self, id: NodeId, mode: SizeMode, limit: usize) -> Vec<NodeId> {
        self.largest_dirs_bounded(id, mode, limit, 50_000)
    }

    pub fn largest_dirs_bounded(
        &self,
        id: NodeId,
        mode: SizeMode,
        limit: usize,
        max_visit: usize,
    ) -> Vec<NodeId> {
        self.ranked_nodes(self.children(id), mode, limit, max_visit, |node| {
            node.is_dir && !node.synthetic
        })
    }

    /// Oldest non-synthetic files at or above `min_bytes` (requires known `mtime_unix > 0`).
    pub fn oldest_large_files(
        &self,
        id: NodeId,
        mode: SizeMode,
        min_bytes: u64,
        limit: usize,
    ) -> Vec<NodeId> {
        self.oldest_large_files_bounded(id, mode, min_bytes, limit, 100_000)
    }

    /// [`Self::oldest_large_files`] with an explicit visit budget (`usize::MAX` = whole subtree).
    pub fn oldest_large_files_bounded(
        &self,
        id: NodeId,
        mode: SizeMode,
        min_bytes: u64,
        limit: usize,
        max_visit: usize,
    ) -> Vec<NodeId> {
        if limit == 0 {
            return Vec::new();
        }
        let mut files = Vec::new();
        self.walk_bounded(self.children(id), max_visit, |child, node| {
            if !node.is_dir
                && !node.synthetic
                && node.mtime_unix > 0
                && node.size(mode) >= min_bytes
            {
                files.push(child);
            }
        });
        let compare = |&a: &NodeId, &b: &NodeId| {
            let (Some(na), Some(nb)) = (self.try_node(a), self.try_node(b)) else {
                return std::cmp::Ordering::Equal;
            };
            na.mtime_unix
                .cmp(&nb.mtime_unix)
                .then_with(|| nb.size(mode).cmp(&na.size(mode)))
                .then_with(|| na.name.cmp(&nb.name))
        };
        sort_prefix(&mut files, limit, compare);
        files
    }

    /// Groups non-synthetic files with identical `(name, size)` at or above `min_bytes`.
    pub fn duplicate_name_size(
        &self,
        id: NodeId,
        mode: SizeMode,
        min_bytes: u64,
        limit: usize,
    ) -> Vec<DuplicateGroup> {
        self.duplicate_name_size_bounded(id, mode, min_bytes, limit, 100_000)
    }

    /// [`Self::duplicate_name_size`] with an explicit visit budget (`usize::MAX` = whole subtree).
    pub fn duplicate_name_size_bounded(
        &self,
        id: NodeId,
        mode: SizeMode,
        min_bytes: u64,
        limit: usize,
        max_visit: usize,
    ) -> Vec<DuplicateGroup> {
        self.duplicate_groups(id, mode, min_bytes, limit, max_visit, |node| {
            (node.name.as_str(), node.size(mode))
        })
    }

    /// Same-directory copies normally have different names. Group by exact
    /// logical length within a single parent, then allow a content check.
    pub fn duplicate_siblings(
        &self,
        id: NodeId,
        mode: SizeMode,
        min_bytes: u64,
        limit: usize,
    ) -> Vec<DuplicateGroup> {
        self.duplicate_groups(id, mode, min_bytes, limit, 100_000, |node| {
            (node.parent, node.apparent_size)
        })
    }

    fn duplicate_groups<'a, K: std::hash::Hash + Eq>(
        &'a self,
        id: NodeId,
        mode: SizeMode,
        min_bytes: u64,
        limit: usize,
        max_visit: usize,
        key: impl Fn(&'a Node) -> (K, u64),
    ) -> Vec<DuplicateGroup> {
        if limit == 0 {
            return Vec::new();
        }
        // A unique file needs just a borrowed key and its first ID. Allocate a
        // result (including its owned name and members) only on the second hit.
        enum Seen {
            First(NodeId),
            Group(usize),
        }
        let mut seen = HashMap::new();
        let mut groups: Vec<DuplicateGroup> = Vec::new();
        self.walk_bounded(self.children(id), max_visit, |child, node| {
            if node.is_dir || node.synthetic || node.size(mode) < min_bytes {
                return;
            }
            let (key, size) = key(node);
            if size == 0 {
                return;
            }
            seen.entry((key, size))
                .and_modify(|entry| match *entry {
                    Seen::First(first) => {
                        *entry = Seen::Group(groups.len());
                        groups.push(DuplicateGroup {
                            name: node.name.clone(),
                            size,
                            nodes: vec![first, child],
                        });
                    }
                    Seen::Group(index) => groups[index].nodes.push(child),
                })
                .or_insert(Seen::First(child));
        });
        let compare = |a: &DuplicateGroup, b: &DuplicateGroup| {
            let a_wasted = (a.nodes.len() as u64 - 1).saturating_mul(a.size);
            let b_wasted = (b.nodes.len() as u64 - 1).saturating_mul(b.size);
            b_wasted
                .cmp(&a_wasted)
                .then_with(|| b.size.cmp(&a.size))
                .then_with(|| a.name.cmp(&b.name))
        };
        sort_prefix(&mut groups, limit, compare);
        for group in &mut groups {
            group.nodes.sort_unstable_by_key(|id| id.0);
        }
        groups
    }

    /// Build only for the focused subtree. The extra visit distinguishes a
    /// complete result at the exact limit from a budget-truncated index.
    pub fn extension_index(&self, id: NodeId, max_visit: usize) -> ExtensionIndex {
        self.extension_index_at_least(id, max_visit, SizeMode::Apparent, 0)
    }

    /// The size gate applies to each file before summing a type or range.
    pub fn extension_index_at_least(
        &self,
        id: NodeId,
        max_visit: usize,
        mode: SizeMode,
        minimum: u64,
    ) -> ExtensionIndex {
        let mut index = ExtensionIndex::default();
        let mut scratch = String::new();
        let mut visited = 0;
        self.walk_bounded(self.children(id), max_visit.saturating_add(1), |id, n| {
            if visited == max_visit {
                index.truncated = true;
                return;
            }
            visited += 1;
            if n.is_dir || n.synthetic || n.size(mode) < minimum {
                return;
            }
            let ext = ascii_lowercase(n.extension(), &mut scratch);
            let b = match index.buckets.get_mut(ext) {
                Some(b) => b,
                None => index.buckets.entry(ext.to_owned()).or_default(),
            };
            b.ids.push(id);
            b.on_disk = b.on_disk.saturating_add(n.allocated_size);
            b.apparent = b.apparent.saturating_add(n.apparent_size);
        });
        index
    }

    /// Aggregate non-synthetic files under `id` by lowercase extension (`""` for none).
    pub fn group_by_ext(&self, id: NodeId, mode: SizeMode, limit: usize) -> Vec<ExtGroup> {
        self.group_by_ext_bounded(id, mode, limit, 150_000)
    }

    /// [`Self::group_by_ext`] with an explicit visit budget (`usize::MAX` = whole subtree).
    pub fn group_by_ext_bounded(
        &self,
        id: NodeId,
        mode: SizeMode,
        limit: usize,
        max_visit: usize,
    ) -> Vec<ExtGroup> {
        if limit == 0 {
            return Vec::new();
        }
        let mut map: HashMap<String, (u64, u64)> = HashMap::new();
        let mut scratch = String::new();
        self.walk_bounded(self.children(id), max_visit, |_child, node| {
            if !node.is_dir && !node.synthetic {
                let ext = ascii_lowercase(node.extension(), &mut scratch);
                let entry = match map.get_mut(ext) {
                    Some(entry) => entry,
                    None => map.entry(ext.to_owned()).or_default(),
                };
                entry.0 = entry.0.saturating_add(node.size(mode));
                entry.1 = entry.1.saturating_add(1);
            }
        });
        let groups: Vec<ExtGroup> = map
            .into_iter()
            .map(|(ext, (total_bytes, file_count))| ExtGroup {
                ext,
                total_bytes,
                file_count,
            })
            .collect();
        rank_extensions(groups, limit)
    }

    /// Filter descendants under `id` by name/regex, extension, size range, kind, and age.
    pub fn find_nodes(
        &self,
        id: NodeId,
        mode: SizeMode,
        query: &FindQuery,
        limit: usize,
    ) -> Result<Vec<NodeId>, String> {
        let regex = match (query.use_regex, query.name_pattern.as_deref()) {
            (true, Some(pat)) if !pat.is_empty() => Some(
                Regex::builder()
                    .syntax(syntax::Config::new().case_insensitive(true))
                    .build(pat)
                    .map_err(|e| e.to_string())?,
            ),
            _ => None,
        };
        if limit == 0 {
            return Ok(Vec::new());
        }
        let pat_lower = if !query.use_regex {
            query
                .name_pattern
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase)
        } else {
            None
        };
        let exts: Vec<&str> = query
            .exts
            .iter()
            .map(|e| e.trim().trim_start_matches('.'))
            .filter(|e| !e.is_empty())
            .collect();
        let cutoff_unix = query.min_age_days.map(|days| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            now.saturating_sub(days.saturating_mul(86_400))
        });
        let max_visit = if query.max_visit == 0 {
            usize::MAX
        } else {
            query.max_visit
        };
        let matches = |node: &Node| {
            if node.synthetic
                || (query.dirs_only && !node.is_dir)
                || (query.files_only && node.is_dir)
            {
                return false;
            }
            let size = node.size(mode);
            if query.min_bytes.is_some_and(|min| size < min)
                || query.max_bytes.is_some_and(|max| size > max)
                || cutoff_unix
                    .is_some_and(|cutoff| node.mtime_unix == 0 || node.mtime_unix > cutoff)
            {
                return false;
            }
            if !exts.is_empty() {
                if node.is_dir {
                    return false;
                }
                let ext = node.extension();
                if !exts.iter().any(|wanted| ext.eq_ignore_ascii_case(wanted)) {
                    return false;
                }
            }
            if let Some(re) = &regex {
                return re.is_match(node.name.as_bytes());
            }
            pat_lower
                .as_ref()
                .is_none_or(|sub| node.name.to_lowercase().contains(sub))
        };
        Ok(self.ranked_nodes(self.children(id), mode, limit, max_visit, matches))
    }

    fn ranked_nodes(
        &self,
        roots: &[NodeId],
        mode: SizeMode,
        limit: usize,
        max_visit: usize,
        matches: impl Fn(&Node) -> bool,
    ) -> Vec<NodeId> {
        if limit == 0 || max_visit == 0 {
            return Vec::new();
        }
        // If everything fits, a stable sort of just the IDs needs no ordinals.
        if limit >= max_visit.min(self.nodes.len()) {
            let mut all = Vec::new();
            self.walk_bounded(roots, max_visit, |id, node| {
                if matches(node) {
                    all.push(id);
                }
            });
            all.sort_by(|&a, &b| self.compare_nodes(a, b, mode));
            all.truncate(limit);
            return all;
        }

        // A valid tree visits each u32 NodeId at most once, so its discovery
        // rank also fits in u32. Keep that rank to break ties across batches.
        let compare = |&(a, a_order): &(NodeId, u32), &(b, b_order): &(NodeId, u32)| {
            self.compare_nodes(a, b, mode)
                .then_with(|| a_order.cmp(&b_order))
        };
        // A normal 8k panel walk fits in one batch. Each intermediate
        // partition discards at least half of its candidates.
        let batch = limit.saturating_mul(2).max(8_192);
        let mut ranked = Vec::new();
        if max_visit <= batch {
            self.walk_bounded(roots, max_visit, |id, node| {
                if matches(node) {
                    ranked.push((id, ranked.len() as u32));
                }
            });
        } else {
            let mut order = 0usize;
            self.walk_bounded(roots, max_visit, |id, node| {
                if matches(node) {
                    ranked.push((id, order as u32));
                    order += 1;
                    if ranked.len() == batch {
                        ranked.select_nth_unstable_by(limit, compare);
                        ranked.truncate(limit);
                    }
                }
            });
        }
        sort_prefix(&mut ranked, limit, compare);
        ranked.into_iter().map(|(id, _)| id).collect()
    }

    // One child iterator per level keeps deep walks off the call stack
    // without queuing unvisited siblings of broad directories.
    fn walk_bounded<'a>(
        &'a self,
        roots: &[NodeId],
        max_visit: usize,
        mut visit: impl FnMut(NodeId, &'a Node),
    ) {
        let mut visited = 0usize;
        let mut stack = vec![roots.iter()];
        while visited < max_visit {
            let Some(children) = stack.last_mut() else {
                break;
            };
            let Some(&child) = children.next() else {
                stack.pop();
                continue;
            };
            let Some(node) = self.try_node(child) else {
                continue;
            };
            visited += 1;
            visit(child, node);
            if node.is_dir {
                stack.push(node.children.iter());
            }
        }
    }

    fn compare_nodes(&self, a: NodeId, b: NodeId, mode: SizeMode) -> std::cmp::Ordering {
        let (Some(na), Some(nb)) = (self.try_node(a), self.try_node(b)) else {
            return a.0.cmp(&b.0);
        };
        nb.size(mode)
            .cmp(&na.size(mode))
            .then_with(|| na.name.cmp(&nb.name))
    }

    pub(crate) fn sort_node_children(&mut self, id: NodeId, mode: SizeMode) {
        let Some(is_dir) = self.try_node(id).map(|n| n.is_dir) else {
            return;
        };
        if !is_dir {
            return;
        }
        let mut kids = std::mem::take(&mut self.nodes[id.0 as usize].children);
        kids.sort_by(|&a, &b| self.compare_nodes(a, b, mode));
        self.nodes[id.0 as usize].children = kids;
    }

    /// Remove node from parent, tombstone removed subtree, and subtract sizes up the ancestor chain.
    pub fn remove_node(&mut self, id: NodeId) {
        if id == self.root {
            return;
        }
        let Some((parent, apparent, allocated, file_count)) = self
            .try_node(id)
            .map(|n| (n.parent, n.apparent_size, n.allocated_size, n.file_count))
        else {
            return;
        };
        let Some(pid) = parent else {
            return;
        };
        if let Some(pnode) = self.try_node_mut(pid) {
            let before = pnode.children.len();
            pnode.children.retain(|c| *c != id);
            if pnode.children.len() == before {
                return;
            }
        } else {
            return;
        }

        // Tombstone `id` and all its descendants so flat `tree.nodes` scans
        // (`largest_entries`, `oldest_entries`) never surface deleted items.
        let mut stack = vec![id];
        let mut removed_count = 0u64;
        let limit = self.nodes.len();
        while let Some(cur_id) = stack.pop() {
            if removed_count as usize >= limit {
                break;
            }
            self.raw_names.remove(&cur_id.0);
            if let Some(node) = self.try_node_mut(cur_id) {
                let kids = std::mem::take(&mut node.children);
                stack.extend(kids);
                node.parent = None;
                node.apparent_size = 0;
                node.allocated_size = 0;
                node.file_count = 0;
                node.mtime_unix = 0;
                node.synthetic = true;
                removed_count += 1;
            }
        }
        self.item_count = self.item_count.saturating_sub(removed_count);

        let mut ancestors = Vec::new();
        let mut cur = Some(pid);
        let mut steps = 0usize;
        while let Some(cid) = cur {
            if steps >= limit {
                break;
            }
            steps += 1;
            let Some(n) = self.try_node_mut(cid) else {
                break;
            };
            n.apparent_size = n.apparent_size.saturating_sub(apparent);
            n.allocated_size = n.allocated_size.saturating_sub(allocated);
            n.file_count = n.file_count.saturating_sub(file_count);
            ancestors.push(cid);
            cur = n.parent;
        }
        for aid in ancestors {
            self.sort_node_children(aid, SizeMode::OnDisk);
        }
    }

    pub fn sort_children_by(&mut self, mode: SizeMode) {
        // Re-sort all dirs by chosen mode (after scan we sort by allocated).
        for i in 0..self.nodes.len() {
            if !self.nodes[i].is_dir {
                continue;
            }
            let mut kids = std::mem::take(&mut self.nodes[i].children);
            kids.sort_by(|&a, &b| self.compare_nodes(a, b, mode));
            self.nodes[i].children = kids;
        }
    }
}

/// Only the selected prefix needs sorting. Callers supply their tie-breaks.
fn sort_prefix<T>(
    values: &mut Vec<T>,
    limit: usize,
    compare: impl Fn(&T, &T) -> std::cmp::Ordering,
) {
    if values.len() > limit {
        values.select_nth_unstable_by(limit, &compare);
        values.truncate(limit);
    }
    values.sort_unstable_by(compare);
}

/// Borrow already folded text, reusing one buffer per query for uppercase input.
fn ascii_lowercase<'a>(text: &'a str, scratch: &'a mut String) -> &'a str {
    if !text.bytes().any(|b| b.is_ascii_uppercase()) {
        return text;
    }
    scratch.clear();
    scratch.push_str(text);
    scratch.make_ascii_lowercase();
    scratch
}

fn file_ext(name: &str) -> &str {
    // Scanned names are single components. Preserve Path semantics for
    // imported names with separators or a Windows drive prefix.
    if name.contains('/') || (cfg!(windows) && name.contains(['\\', ':'])) {
        return Path::new(name)
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or_default();
    }
    name.rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map_or("", |(_, ext)| ext)
}

pub fn largest_entries(
    tree: &SpaceTree,
    mode: SizeMode,
    limit: usize,
    dirs: bool,
    files: bool,
) -> Vec<NodeId> {
    if limit == 0 || !(dirs || files) {
        return Vec::new();
    }
    let mut heap =
        std::collections::BinaryHeap::with_capacity(limit.saturating_add(1).min(tree.nodes.len()));
    for (i, node) in tree.nodes.iter().enumerate() {
        if i == tree.root.0 as usize || node.synthetic {
            continue;
        }
        if (node.is_dir && !dirs) || (!node.is_dir && !files) {
            continue;
        }
        heap.push(std::cmp::Reverse((node.size(mode), std::cmp::Reverse(i))));
        if heap.len() > limit {
            heap.pop();
        }
    }
    let mut ranked: Vec<_> = heap.into_iter().map(|std::cmp::Reverse(v)| v).collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    ranked
        .into_iter()
        .map(|(_, std::cmp::Reverse(i))| NodeId(i as u32))
        .collect()
}

/// Unbounded `O(N log K)` scan across all live non-synthetic files at or above
/// `min_bytes` with known `mtime_unix > 0`, ordered oldest-first.
pub fn oldest_entries(
    tree: &SpaceTree,
    mode: SizeMode,
    min_bytes: u64,
    limit: usize,
) -> Vec<NodeId> {
    if limit == 0 {
        return Vec::new();
    }
    // Keep the `limit` smallest `mtime_unix` entries using a max-heap on
    // `(mtime_unix, Reverse(size), name_order_idx)`.
    let mut heap =
        std::collections::BinaryHeap::with_capacity(limit.saturating_add(1).min(tree.nodes.len()));
    for (i, node) in tree.nodes.iter().enumerate() {
        if i == tree.root.0 as usize
            || node.is_dir
            || node.synthetic
            || node.mtime_unix == 0
            || node.size(mode) < min_bytes
        {
            continue;
        }
        let key = (node.mtime_unix, std::cmp::Reverse(node.size(mode)), i);
        heap.push(key);
        if heap.len() > limit {
            heap.pop();
        }
    }
    let mut out: Vec<NodeId> = heap.into_iter().map(|(_, _, i)| NodeId(i as u32)).collect();
    out.sort_unstable_by(|&a, &b| {
        let (na, nb) = (tree.node(a), tree.node(b));
        na.mtime_unix
            .cmp(&nb.mtime_unix)
            .then_with(|| nb.size(mode).cmp(&na.size(mode)))
            .then_with(|| na.name.cmp(&nb.name))
    });
    out
}

pub(crate) fn encode_raw_os_str(s: &OsStr) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        s.as_bytes().to_vec()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let mut bytes = Vec::with_capacity(s.len() * 2);
        for unit in s.encode_wide() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }
    #[cfg(not(any(unix, windows)))]
    {
        s.as_encoded_bytes().to_vec()
    }
}

pub(crate) fn decode_raw_os_string(bytes: &[u8]) -> OsString {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        OsStr::from_bytes(bytes).to_os_string()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        OsString::from_wide(&units)
    }
    #[cfg(not(any(unix, windows)))]
    {
        String::from_utf8_lossy(bytes).into_owned().into()
    }
}

pub(crate) fn raw_name_if_distinct(raw: &OsStr, display: &str) -> Option<Box<[u8]>> {
    if raw == OsStr::new(display) {
        None
    } else {
        Some(encode_raw_os_str(raw).into_boxed_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, parent: Option<NodeId>, is_dir: bool) -> Node {
        Node {
            name: name.into(),
            apparent_size: 0,
            allocated_size: 0,
            file_count: u64::from(!is_dir),
            is_dir,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 0,
            children: Vec::new(),
            parent,
        }
    }

    fn empty_tree() -> SpaceTree {
        SpaceTree {
            root_path: "/tmp/root///".into(),
            nodes: vec![node("root", None, true)],
            root: NodeId(0),
            scanned_at_unix: 0,
            item_count: 1,
            skipped_errors: 0,
            hardlink_candidates: 0,
            hardlinks_deduped: 0,
            skipped_roots: Vec::new(),
            volume_key: None,
            max_depth: None,
            include_hidden: None,
            raw_root_bytes: None,
            raw_names: HashMap::new(),
        }
    }

    fn add_node(tree: &mut SpaceTree, parent: NodeId, node: Node) -> NodeId {
        let id = NodeId(tree.nodes.len() as u32);
        tree.nodes.push(node);
        tree.node_mut(parent).children.push(id);
        tree.item_count += 1;
        id
    }

    #[test]
    fn normalization_preserves_distinct_raw_siblings_and_root() {
        let mut tree = empty_tree();
        tree.root_path = std::env::temp_dir().join("a\u{301}").display().to_string();
        let root = tree.root;
        let a = add_node(&mut tree, root, node("e\u{301}", Some(root), false));
        let b = add_node(&mut tree, root, node("é", Some(root), false));
        let (raw_a, raw_b) = (tree.fs_path(a), tree.fs_path(b));
        tree.normalize_unicode_names();
        tree.normalize_unicode_names();
        assert_eq!(tree.node(a).name, tree.node(b).name);
        assert_eq!(tree.fs_path(a), raw_a);
        assert_eq!(tree.fs_path(b), raw_b);
        assert_eq!(tree.find_path(&raw_b), Some(b));
        assert_eq!(tree.find_path(&raw_a), Some(a));
        assert_eq!(
            tree.find_path(&PathBuf::from(&tree.root_path).join("é")),
            Some(b)
        );
    }

    fn mixed_tree() -> SpaceTree {
        let mut tree = empty_tree();
        let root = tree.root;
        for directory in 0..7 {
            let dir = add_node(
                &mut tree,
                root,
                node(&format!("dir-{directory}"), Some(root), true),
            );
            for index in 0..37 {
                let mut file = node(&format!("file-{}", index % 4), Some(dir), false);
                file.apparent_size = index % 7;
                file.allocated_size = (index * 3 + 1) % 5;
                file.synthetic = index % 11 == 0;
                add_node(&mut tree, dir, file);
            }
            tree.node_mut(dir).children.reverse();
        }
        tree.node_mut(root).children.reverse();
        tree
    }

    // Original bounded depth-first traversal and stable full-sort behavior.
    fn reference_largest(
        tree: &SpaceTree,
        root: NodeId,
        mode: SizeMode,
        limit: usize,
        max_visit: usize,
    ) -> Vec<NodeId> {
        fn visit(tree: &SpaceTree, id: NodeId, remaining: &mut usize, files: &mut Vec<NodeId>) {
            if *remaining == 0 {
                return;
            }
            *remaining -= 1;
            let node = tree.node(id);
            if node.is_dir {
                for &child in &node.children {
                    visit(tree, child, remaining, files);
                }
            } else {
                files.push(id);
            }
        }
        let mut files = Vec::new();
        let mut remaining = max_visit;
        visit(tree, root, &mut remaining, &mut files);
        files.sort_by(|&a, &b| {
            tree.node(b)
                .size(mode)
                .cmp(&tree.node(a).size(mode))
                .then_with(|| tree.node(a).name.cmp(&tree.node(b).name))
        });
        files.truncate(limit);
        files
    }

    #[test]
    fn largest_files_preserves_visit_budget_modes_and_stable_ties() {
        let tree = mixed_tree();
        let directory = tree.children(tree.root)[0];
        let file = tree.children(directory)[0];
        for start in [tree.root, directory, file] {
            for mode in [SizeMode::Apparent, SizeMode::OnDisk] {
                for limit in [0, 1, 2, 15, 50, 260, usize::MAX] {
                    for max_visit in [0, 1, 2, 17, 64, 200, 1_000, usize::MAX] {
                        assert_eq!(
                            tree.largest_files_bounded(start, mode, limit, max_visit),
                            reference_largest(&tree, start, mode, limit, max_visit),
                            "start={start:?}, mode={mode:?}, limit={limit}, budget={max_visit}",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn largest_files_walks_deep_trees_without_recursion() {
        let mut tree = empty_tree();
        let mut parent = tree.root;
        for _ in 1..30_000 {
            parent = add_node(&mut tree, parent, node("dir", Some(parent), true));
        }
        tree.node_mut(parent).is_dir = false;
        assert!(tree
            .largest_files(tree.root, SizeMode::OnDisk, 1)
            .is_empty());
        assert!(tree
            .largest_files_bounded(tree.root, SizeMode::OnDisk, 1, 29_999)
            .is_empty());
        assert_eq!(
            tree.largest_files_bounded(tree.root, SizeMode::OnDisk, 1, 30_000),
            vec![parent],
        );
    }

    #[test]
    fn path_string_preserves_root_unicode_and_synthetic_names() {
        let mut tree = empty_tree();
        let root = tree.root;
        let directory = add_node(&mut tree, root, node("résumé", Some(root), true));
        let mut file = node("· 3 small files", Some(directory), false);
        file.synthetic = true;
        let file = add_node(&mut tree, directory, file);
        assert_eq!(tree.path_string(root), "/tmp/root");
        assert_eq!(tree.path_string(directory), "/tmp/root/résumé");
        assert_eq!(tree.path_string(file), "/tmp/root/résumé/· 3 small files");
        tree.root_path = "/".into();
        assert_eq!(tree.path_string(directory), "/résumé");
    }

    #[test]
    fn child_sort_preserves_ties_in_each_size_mode() {
        let mut tree = mixed_tree();
        for mode in [SizeMode::Apparent, SizeMode::OnDisk, SizeMode::Apparent] {
            let expected: Vec<_> = tree
                .nodes
                .iter()
                .map(|node| {
                    let mut children = node.children.clone();
                    children.sort_by(|&a, &b| {
                        tree.node(b)
                            .size(mode)
                            .cmp(&tree.node(a).size(mode))
                            .then_with(|| tree.node(a).name.cmp(&tree.node(b).name))
                    });
                    children
                })
                .collect();
            tree.sort_children_by(mode);
            for (node, expected) in tree.nodes.iter().zip(expected) {
                assert_eq!(node.children, expected);
            }
        }
    }

    #[test]
    fn validate_and_safe_helpers_reject_corruption() {
        let mut tree = mixed_tree();
        assert!(tree.validate().is_ok());
        assert!(tree.try_node_mut(NodeId(99_999)).is_none());
        assert!(tree.children(NodeId(99_999)).is_empty());
        assert!(tree.path_to(NodeId(99_999)).is_empty());
        tree.remove_node(NodeId(99_999));

        let mut bad_cycle = empty_tree();
        let d1 = add_node(&mut bad_cycle, NodeId(0), node("a", Some(NodeId(0)), true));
        bad_cycle.node_mut(d1).children.push(NodeId(0));
        assert!(bad_cycle.validate().is_err());
        assert_eq!(bad_cycle.path_to(d1).len(), bad_cycle.nodes.len().min(2));

        let mut cycle_up = empty_tree();
        let a = add_node(&mut cycle_up, NodeId(0), node("a", Some(NodeId(0)), true));
        let b = add_node(&mut cycle_up, a, node("b", Some(a), true));
        cycle_up.node_mut(a).parent = Some(b);
        assert!(cycle_up.path_to(b).len() <= cycle_up.nodes.len());
        assert!(cycle_up.validate().is_err());

        let mut oob = empty_tree();
        oob.node_mut(NodeId(0)).children.push(NodeId(77));
        assert!(oob.validate().is_err());
    }

    #[test]
    fn unbounded_queries_reach_files_beyond_ui_visit_budget() {
        let mut tree = empty_tree();
        let root = tree.root;
        let filler = add_node(&mut tree, root, node("filler", Some(root), true));
        for i in 0..3 {
            let mut f = node(&format!("f{i}.txt"), Some(filler), false);
            f.allocated_size = 10;
            f.mtime_unix = 1_000;
            add_node(&mut tree, filler, f);
        }
        let late = add_node(&mut tree, root, node("late", Some(root), true));
        let mut old = node("old.iso", Some(late), false);
        old.allocated_size = 10;
        old.mtime_unix = 1;
        let old_id = add_node(&mut tree, late, old);
        let mut dup = node("f0.txt", Some(late), false);
        dup.allocated_size = 10;
        dup.mtime_unix = 1_000;
        add_node(&mut tree, late, dup);

        // A budget of 3 stops before the `late` subtree.
        assert!(!tree
            .oldest_large_files_bounded(root, SizeMode::OnDisk, 1, 1, 3)
            .contains(&old_id));
        assert_eq!(
            tree.oldest_large_files_bounded(root, SizeMode::OnDisk, 1, 1, usize::MAX),
            vec![old_id]
        );
        assert!(tree
            .duplicate_name_size_bounded(root, SizeMode::OnDisk, 1, 10, 3)
            .is_empty());
        assert_eq!(
            tree.duplicate_name_size_bounded(root, SizeMode::OnDisk, 1, 10, usize::MAX)
                .len(),
            1
        );
        let exts = tree.group_by_ext_bounded(root, SizeMode::OnDisk, 10, usize::MAX);
        assert!(exts.iter().any(|g| g.ext == "iso"));
    }

    #[test]
    fn duplicates_rank_by_saturating_waste_and_sort_members_within_the_visit_budget() {
        let mut tree = empty_tree();
        let root = tree.root;
        let mut file = |name: &str, size, synthetic| {
            let mut n = node(name, Some(root), false);
            n.allocated_size = size;
            n.apparent_size = tree.nodes.len() as u64;
            n.synthetic = synthetic;
            add_node(&mut tree, root, n)
        };
        let one = file("z", u64::MAX, false);
        let two = file("z", u64::MAX, false);
        let three = file("z", u64::MAX, false);
        let b = [file("b", 7, false), file("b", 7, false)];
        let a = [file("a", 7, false), file("a", 7, false)];
        file("a", 6, false);
        file("a", 7, true);
        file("zero", 0, false);
        file("zero", 0, false);
        tree.node_mut(root).children.reverse();

        let on_disk = |limit, visits| {
            tree.duplicate_name_size_bounded(root, SizeMode::OnDisk, 0, limit, visits)
        };
        let all = on_disk(usize::MAX, usize::MAX);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].nodes, [one, two, three]);
        assert_eq!(all[1].nodes, a);
        assert_eq!(all[2].nodes, b);
        assert_eq!(on_disk(2, usize::MAX), all[..2]);
        assert_eq!(on_disk(2, 6), all[1..2]);
        assert!(on_disk(2, 5).is_empty());
        assert!(on_disk(1, 0).is_empty());
        assert!(on_disk(0, usize::MAX).is_empty());
        assert_eq!(
            tree.duplicate_name_size(root, SizeMode::OnDisk, 8, 5),
            all[..1]
        );
        assert!(tree
            .duplicate_name_size(root, SizeMode::Apparent, 0, 5)
            .is_empty());
    }

    #[test]
    fn extensions_match_path_semantics_fold_ascii_only_and_count_empty_suffixes() {
        for name in [
            "",
            ".",
            "..",
            ".file",
            "..file",
            ".file.TXT",
            "a..b",
            "x.t/",
            "dir.x/file",
            "dir/.config",
            "dir/a.zip/.",
            r"C:.file",
            r"x.y\a",
            "archive.Σ",
            "name.🍏",
            "a.b\0z",
        ] {
            let expected = Path::new(name)
                .extension()
                .and_then(OsStr::to_str)
                .unwrap_or_default();
            assert_eq!(file_ext(name), expected, "{name:?}");
        }
        let mut tree = empty_tree();
        let root = tree.root;
        for (name, size) in [
            ("a.tar.Gz", 7),
            ("b.gZ", 3),
            (".bashrc", 4),
            ("test.", 6),
            ("data.Ä", 2),
            ("data.ä", 1),
            ("x.TXT", u64::MAX),
            ("other.txt", 1),
        ] {
            let mut n = node(name, Some(root), false);
            n.allocated_size = size;
            add_node(&mut tree, root, n);
        }
        let index = tree.extension_index(root, 8);
        assert!(!index.truncated);
        assert_eq!(index.members(".gZ"), [NodeId(1), NodeId(2)]);
        assert_eq!(index.members(""), [NodeId(3), NodeId(4)]);
        assert_eq!(index.members("Ä"), [NodeId(5)]);
        assert_eq!(index.members("ä"), [NodeId(6)]);
        assert_eq!(index.members("txt"), [NodeId(7), NodeId(8)]);
        for max in [0, 1, 3, 7, 8, usize::MAX] {
            let ext = tree.extension_index(root, max);
            assert_eq!(ext.truncated, max < 8);
            for mode in [SizeMode::OnDisk, SizeMode::Apparent] {
                for limit in [0, 1, 3, usize::MAX] {
                    assert_eq!(
                        ext.groups(mode, limit),
                        tree.group_by_ext_bounded(root, mode, limit, max)
                    );
                }
            }
        }
        let groups = tree.group_by_ext(root, SizeMode::OnDisk, usize::MAX);
        assert_eq!(
            groups
                .iter()
                .map(|g| (g.ext.as_str(), g.total_bytes, g.file_count))
                .collect::<Vec<_>>(),
            [
                ("txt", u64::MAX, 2),
                ("", 10, 2),
                ("gz", 10, 2),
                ("Ä", 2, 1),
                ("ä", 1, 1)
            ]
        );
        assert_eq!(tree.group_by_ext(root, SizeMode::OnDisk, 2), groups[..2]);
        assert_eq!(
            tree.group_by_ext_bounded(root, SizeMode::OnDisk, 1, 2),
            groups[2..3]
        );
        let query = FindQuery {
            exts: vec![" .GZ ".into(), "Ä".into()],
            ..Default::default()
        };
        assert_eq!(
            tree.find_nodes(root, SizeMode::OnDisk, &query, 3).unwrap(),
            [NodeId(1), NodeId(2), NodeId(5)]
        );
    }

    #[test]
    fn literal_find_keeps_unicode_lowercase_and_regex_validation() {
        let mut tree = empty_tree();
        let root = tree.root;
        for name in ["CACHE", "İstanbul", "ΟΣ", "cache", "Key", "file.bin"] {
            add_node(&mut tree, root, node(name, Some(root), false));
        }
        for (pattern, expected) in [
            ("caCHE", vec![NodeId(1), NodeId(4)]),
            ("i\u{307}st", vec![NodeId(2)]),
            ("ος", vec![NodeId(3)]),
            ("key", vec![NodeId(5)]),
            ("bin", vec![NodeId(6)]),
        ] {
            let query = FindQuery {
                name_pattern: Some(pattern.into()),
                ..Default::default()
            };
            assert_eq!(
                tree.find_nodes(root, SizeMode::OnDisk, &query, 10).unwrap(),
                expected
            );
        }
        let invalid = FindQuery {
            name_pattern: Some("[".into()),
            use_regex: true,
            ..Default::default()
        };
        assert!(tree
            .find_nodes(root, SizeMode::OnDisk, &invalid, 0)
            .is_err());
    }

    #[test]
    fn late_largest_match_keeps_the_first_ties_in_visit_order() {
        let mut tree = empty_tree();
        let root = tree.root;
        for index in 1..=20_000 {
            let mut file = node("same", Some(root), false);
            file.allocated_size = if index == 1 { 9 } else { 7 };
            add_node(&mut tree, root, file);
        }
        tree.node_mut(root).children.reverse();
        let expected = [NodeId(1), NodeId(20_000), NodeId(19_999)];
        assert_eq!(
            tree.find_nodes(root, SizeMode::OnDisk, &FindQuery::default(), 3)
                .unwrap(),
            expected
        );
        assert_eq!(tree.largest_files(root, SizeMode::OnDisk, 3), expected);
    }

    #[test]
    fn limited_find_preserves_stable_ties_and_visit_order_in_both_size_modes() {
        let tree = mixed_tree();
        for mode in [SizeMode::Apparent, SizeMode::OnDisk] {
            for visits in [0, 1, 19, 37, 110, usize::MAX] {
                let mut expected = Vec::new();
                for &dir in tree.children(tree.root) {
                    expected.push(dir);
                    expected.extend_from_slice(tree.children(dir));
                }
                if visits > 0 {
                    expected.truncate(visits);
                }
                expected.retain(|&id| !tree.node(id).is_dir && !tree.node(id).synthetic);
                expected.sort_by(|&a, &b| tree.compare_nodes(a, b, mode));
                let query = FindQuery {
                    name_pattern: Some("FiLe-".into()),
                    max_visit: visits,
                    ..Default::default()
                };
                for k in [0, 1, 3, 9, 64, 256, usize::MAX] {
                    assert_eq!(
                        tree.find_nodes(tree.root, mode, &query, k).unwrap(),
                        expected[..k.min(expected.len())]
                    );
                }
            }
        }
    }

    #[test]
    fn query_helpers_cover_dirs_oldest_duplicates_exts_and_find() {
        let mut tree = empty_tree();
        let root = tree.root;
        let mut big_dir = node("builds", Some(root), true);
        big_dir.allocated_size = 500;
        let big_dir_id = add_node(&mut tree, root, big_dir);

        let mut small_dir = node("notes", Some(root), true);
        small_dir.allocated_size = 50;
        let small_dir_id = add_node(&mut tree, root, small_dir);

        let mut old_iso = node("Ubuntu.ISO", Some(big_dir_id), false);
        old_iso.allocated_size = 300;
        old_iso.apparent_size = 300;
        old_iso.mtime_unix = 100;
        let old_id = add_node(&mut tree, big_dir_id, old_iso);

        let mut dup_a = node("archive.tar.gz", Some(big_dir_id), false);
        dup_a.allocated_size = 100;
        dup_a.apparent_size = 100;
        dup_a.mtime_unix = 1_000_000_000;
        let dup_a_id = add_node(&mut tree, big_dir_id, dup_a);

        let mut dup_b = node("archive.tar.gz", Some(small_dir_id), false);
        dup_b.allocated_size = 100;
        dup_b.apparent_size = 100;
        dup_b.mtime_unix = 1_000_000_000;
        let dup_b_id = add_node(&mut tree, small_dir_id, dup_b);

        let mut synth = node("· 4 small files", Some(small_dir_id), false);
        synth.allocated_size = 400;
        synth.synthetic = true;
        add_node(&mut tree, small_dir_id, synth);

        let dirs = tree.largest_dirs(root, SizeMode::OnDisk, 10);
        assert_eq!(dirs, vec![big_dir_id, small_dir_id]);

        let oldest = tree.oldest_large_files(root, SizeMode::OnDisk, 100, 10);
        assert_eq!(oldest, vec![old_id, dup_a_id, dup_b_id]);

        let dups = tree.duplicate_name_size(root, SizeMode::OnDisk, 50, 10);
        assert_eq!(dups.len(), 1);
        assert_eq!(dups[0].name, "archive.tar.gz");
        assert_eq!(dups[0].nodes, vec![dup_a_id, dup_b_id]);

        let exts = tree.group_by_ext(root, SizeMode::OnDisk, 10);
        assert_eq!(
            exts,
            vec![
                ExtGroup {
                    ext: "iso".into(),
                    total_bytes: 300,
                    file_count: 1,
                },
                ExtGroup {
                    ext: "gz".into(),
                    total_bytes: 200,
                    file_count: 2,
                },
            ]
        );

        let found_re = tree
            .find_nodes(
                root,
                SizeMode::OnDisk,
                &FindQuery {
                    name_pattern: Some("^ubuntu\\.".into()),
                    use_regex: true,
                    exts: vec![".ISO".into()],
                    min_bytes: Some(200),
                    files_only: true,
                    ..Default::default()
                },
                10,
            )
            .unwrap();
        assert_eq!(found_re, vec![old_id]);

        assert!(tree
            .find_nodes(
                root,
                SizeMode::OnDisk,
                &FindQuery {
                    name_pattern: Some("[unclosed".into()),
                    use_regex: true,
                    ..Default::default()
                },
                10,
            )
            .is_err());
    }
}
