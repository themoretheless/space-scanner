//! One streaming serializer for the CLI, native save panel and gzip output.
use crate::tree::{NodeId, SizeMode, SpaceTree};
use flate2::{write::GzEncoder, Compression};
use serde::Serialize;
use std::io::{self, Write};
use std::path::Path;

/// JSON report contract, independent of the binary index cache version.
/// Additive fields are compatible within a version.
pub const JSON_SCHEMA_VERSION: u32 = 1;

#[derive(Serialize)]
struct FullTreeJson<'a> {
    schema_version: u32,
    report_kind: &'static str,
    #[serde(flatten)]
    tree: &'a SpaceTree,
}
fn full(tree: &SpaceTree) -> FullTreeJson<'_> {
    FullTreeJson {
        schema_version: JSON_SCHEMA_VERSION,
        report_kind: "tree",
        tree,
    }
}

#[derive(Serialize)]
struct ShallowChildJson {
    hidden: Option<bool>,
    name: String,
    is_dir: bool,
    synthetic: bool,
    permission_denied: bool,
    size: u64,
    apparent_size: u64,
    allocated_size: u64,
    file_count: u64,
    mtime_unix: u64,
    birthtime_unix: Option<std::num::NonZeroU64>,
    path: String,
}

#[derive(Serialize)]
struct ShallowTreeJson<'a> {
    schema_version: u32,
    report_kind: &'static str,
    include_hidden: Option<bool>,
    max_depth: Option<u16>,
    root_path: &'a str,
    dir_path: String,
    size_mode: &'static str,
    total_bytes: u64,
    item_count: u64,
    skipped_errors: u64,
    skipped_roots: &'a [String],
    children: Vec<ShallowChildJson>,
}

/// Shallow JSON summary for `dir` and its top `limit` children.
pub fn json_shallow(tree: &SpaceTree, dir: NodeId, mode: SizeMode, limit: usize) -> String {
    serde_json::to_string_pretty(&summary(tree, dir, mode, limit)).unwrap_or_else(|_| "{}".into())
}

fn summary(tree: &SpaceTree, dir: NodeId, mode: SizeMode, limit: usize) -> ShallowTreeJson<'_> {
    let cap = if limit == 0 { usize::MAX } else { limit };
    let total_bytes = tree.try_node(dir).map_or(0, |n| n.size(mode));
    let children = tree
        .top_children(dir, mode, cap)
        .into_iter()
        .filter_map(|cid| {
            let n = tree.try_node(cid)?;
            Some(ShallowChildJson {
                hidden: (!n.synthetic).then(|| n.name.starts_with('.')),
                name: n.name.clone(),
                is_dir: n.is_dir,
                synthetic: n.synthetic,
                permission_denied: n.permission_denied,
                size: n.size(mode),
                apparent_size: n.apparent_size,
                allocated_size: n.allocated_size,
                file_count: n.file_count,
                birthtime_unix: n.birthtime_unix,
                mtime_unix: n.mtime_unix,
                path: if n.synthetic {
                    String::new()
                } else {
                    tree.path_string(cid)
                },
            })
        })
        .collect();
    ShallowTreeJson {
        schema_version: JSON_SCHEMA_VERSION,
        report_kind: "summary",
        include_hidden: tree.include_hidden,
        max_depth: tree.max_depth,
        root_path: &tree.root_path,
        dir_path: tree.path_string(dir),
        size_mode: match mode {
            SizeMode::Apparent => "apparent",
            SizeMode::OnDisk => "on-disk",
        },
        total_bytes,
        item_count: tree.item_count,
        skipped_errors: tree.skipped_errors,
        skipped_roots: &tree.skipped_roots,
        children,
    }
}

/// Full serialized tree as pretty-printed JSON.
pub fn json_full(tree: &SpaceTree) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(&full(tree))
}

#[derive(Clone, Copy, Debug)]
pub enum JsonScope {
    Summary {
        dir: NodeId,
        mode: SizeMode,
        limit: usize,
    },
    Full,
}

impl JsonScope {
    fn encode(self, tree: &SpaceTree, writer: impl Write) -> io::Result<()> {
        let mut writer = io::BufWriter::with_capacity(64 * 1024, writer);
        match self {
            Self::Summary { dir, mode, limit } => {
                serde_json::to_writer_pretty(&mut writer, &summary(tree, dir, mode, limit))
            }
            Self::Full => serde_json::to_writer_pretty(&mut writer, &full(tree)),
        }
        .map_err(|err| {
            io::Error::new(
                err.io_error_kind().unwrap_or(io::ErrorKind::InvalidData),
                err,
            )
        })?;
        writer.flush()
    }

    pub fn write(self, tree: &SpaceTree, gzip: bool, mut writer: impl Write) -> io::Result<()> {
        if gzip {
            let mut encoder = GzEncoder::new(&mut writer, Compression::fast());
            self.encode(tree, &mut encoder)?;
            encoder.finish()?;
        } else {
            self.encode(tree, &mut writer)?;
        }
        writer.flush()
    }

    /// Publish only a complete document, including the final gzip trailer.
    pub fn save(self, tree: &SpaceTree, gzip: bool, path: &Path) -> io::Result<()> {
        if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a regular destination file",
            ));
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut out = tempfile::NamedTempFile::new_in(parent)?;
        self.write(tree, gzip, out.as_file_mut())?;
        out.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
}
