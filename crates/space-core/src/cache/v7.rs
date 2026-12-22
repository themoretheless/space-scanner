//! Read-only wire format for saved scans without per-directory access flags.
use crate::tree::{Node, NodeId, SpaceTree};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
struct Entry {
    name: String,
    apparent_size: u64,
    allocated_size: u64,
    file_count: u64,
    is_dir: bool,
    synthetic: bool,
    mtime_unix: u64,
    children: Vec<NodeId>,
    parent: Option<NodeId>,
}

#[derive(Deserialize)]
pub(super) struct Tree {
    root_path: String,
    nodes: Vec<Entry>,
    root: NodeId,
    scanned_at_unix: u64,
    item_count: u64,
    skipped_errors: u64,
    hardlink_candidates: u64,
    hardlinks_deduped: u64,
    skipped_roots: Vec<String>,
    raw_root_bytes: Option<Box<[u8]>>,
    raw_names: HashMap<u32, Box<[u8]>>,
}

impl From<Tree> for SpaceTree {
    fn from(t: Tree) -> Self {
        SpaceTree {
            root_path: t.root_path,
            nodes: t
                .nodes
                .into_iter()
                .map(|n| Node {
                    name: n.name,
                    apparent_size: n.apparent_size,
                    allocated_size: n.allocated_size,
                    file_count: n.file_count,
                    is_dir: n.is_dir,
                    synthetic: n.synthetic,
                    permission_denied: false,
                    birthtime_unix: None,
                    mtime_unix: n.mtime_unix,
                    children: n.children,
                    parent: n.parent,
                })
                .collect(),
            root: t.root,
            scanned_at_unix: t.scanned_at_unix,
            item_count: t.item_count,
            skipped_errors: t.skipped_errors,
            hardlink_candidates: t.hardlink_candidates,
            hardlinks_deduped: t.hardlinks_deduped,
            skipped_roots: t.skipped_roots,
            volume_key: None,
            max_depth: None,
            include_hidden: None,
            raw_root_bytes: t.raw_root_bytes,
            raw_names: t.raw_names,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Meta {
    pub(super) root_path: String,
    pub(super) root_mtime_secs: u64,
    pub(super) scanned_at_unix: u64,
    pub(super) item_count: u64,
    pub(super) total_size: u64,
    pub(super) last_accessed_unix: u64,
    pub(super) checksum: [u8; 32],
    pub(super) payload_bytes: u64,
}
