//! Fast filesystem tree indexing with on-disk cache.

#[cfg(feature = "bench")]
use airbug_bench as _;

// Shared, dependency-free platform predicates compiled into each independent scanner.
#[path = "../../shared/cloud.rs"]
mod cloud;
pub use cloud::is_placeholder;

mod cache;
mod duplicates;
pub use duplicates::ContentMatches;
pub mod export;
mod format;
mod scan;
mod tree;
mod volume_key;
pub use volume_key::identify as volume_identity;

pub use cache::{CacheError, CacheLoad, CacheMeta, CacheStore, CACHE_VERSION};
pub use format::{format_bytes, utc_date};
pub use scan::{
    rescan_subtree, rescan_subtree_cancellable, rescan_subtree_with_options, scan_path,
    scan_path_with_expect, scan_path_with_options, ScanEvent, ScanHandle, ScanOptions, ScanProfile,
    ScanProgress,
};
pub use tree::{
    largest_entries, oldest_entries, DuplicateGroup, ExtGroup, ExtensionIndex, FindQuery, Node,
    NodeId, SizeMode, SpaceTree,
};
