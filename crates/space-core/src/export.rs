//! Serialization helpers for CSV, TSV, JSON, HTML and standalone SVG charts.

mod json;
mod report;
pub use json::{json_full, json_shallow, JsonScope, JSON_SCHEMA_VERSION};
pub use report::{email_body, report_html, ReportLanguage};

use std::fmt::Write as _;

use crate::format::{format_bytes, xml_escape};
use crate::tree::{NodeId, SizeMode, SpaceTree};

const PALETTE: &[&str] = &[
    "#4C8BF5", "#34A853", "#FBBC05", "#EA4335", "#A142F4", "#24C1E0", "#FA7B17", "#E52592",
    "#1E8E3E", "#3949AB",
];

/// Format direct children of `dir` as RFC-4180 CSV (`limit == 0` includes all).
pub fn children_csv(tree: &SpaceTree, dir: NodeId, mode: SizeMode, limit: usize) -> String {
    let cap = if limit == 0 { usize::MAX } else { limit };
    let kids = tree.top_children(dir, mode, cap);
    rows_csv(tree, &kids, mode)
}

/// Format largest files under `dir` as RFC-4180 CSV.
pub fn largest_csv(tree: &SpaceTree, dir: NodeId, mode: SizeMode, limit: usize) -> String {
    let nodes: Vec<NodeId> = tree
        .largest_files_bounded(dir, mode, limit.max(1), usize::MAX)
        .into_iter()
        .filter(|&id| tree.try_node(id).is_some_and(|n| !n.synthetic))
        .collect();
    rows_csv(tree, &nodes, mode)
}

/// Format an arbitrary set of nodes as RFC-4180 CSV.
pub fn rows_csv(tree: &SpaceTree, nodes: &[NodeId], mode: SizeMode) -> String {
    let mut out =
        String::from("name,kind,size_bytes,apparent_bytes,allocated_bytes,files,mtime_unix,path\n");
    for &id in nodes {
        let Some(node) = tree.try_node(id) else {
            continue;
        };
        let kind = if node.is_dir {
            "dir"
        } else if node.synthetic {
            "bucket"
        } else {
            "file"
        };
        let path = if node.synthetic {
            String::new()
        } else {
            tree.path_string(id)
        };
        let _ = writeln!(
            out,
            "{},{},{},{},{},{},{},{}",
            csv_escape(&node.name),
            kind,
            node.size(mode),
            node.apparent_size,
            node.allocated_size,
            node.file_count,
            node.mtime_unix,
            csv_escape(&path),
        );
    }
    out
}

/// Format selected nodes as tab-separated lines suitable for spreadsheet/clipboard paste.
pub fn nodes_tsv(tree: &SpaceTree, nodes: &[NodeId], mode: SizeMode) -> String {
    let mut out = String::from("size_bytes\tsize_human\tfiles\tkind\tname\tpath\n");
    for &id in nodes {
        let Some(node) = tree.try_node(id) else {
            continue;
        };
        let kind = if node.is_dir {
            "dir"
        } else if node.synthetic {
            "bucket"
        } else {
            "file"
        };
        let path = if node.synthetic {
            String::new()
        } else {
            tree.path_string(id)
        };
        let size = node.size(mode);
        let _ = writeln!(
            out,
            "{size}\t{}\t{}\t{kind}\t{}\t{}",
            format_bytes(size),
            node.file_count,
            tsv_clean(&node.name),
            tsv_clean(&path),
        );
    }
    out
}

/// Render a standalone SVG sunburst diagram for `dir`.
pub fn sunburst_svg(
    tree: &SpaceTree,
    dir: NodeId,
    mode: SizeMode,
    depth: usize,
    size_px: u32,
) -> String {
    let rings = depth.clamp(1, 4);
    let side = size_px.max(240) as f64;
    let cx = side / 2.0;
    let cy = side / 2.0;
    let inner_r = side * 0.14;
    let outer_r = side * 0.46;
    let ring_w = (outer_r - inner_r) / rings as f64;

    let mut out = String::with_capacity(4096);
    let _ = writeln!(
        out,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{side:.0}" height="{side:.0}" viewBox="0 0 {side:.0} {side:.0}">"##,
    );
    let _ = writeln!(
        out,
        r##"  <rect width="100%" height="100%" fill="#11151C"/>"##,
    );

    if let Some(root_node) = tree.try_node(dir) {
        let total = root_node.size(mode).max(1) as f64;
        emit_svg_ring(
            tree,
            dir,
            mode,
            0,
            rings,
            0.0,
            std::f64::consts::TAU,
            inner_r,
            ring_w,
            cx,
            cy,
            total,
            0,
            &mut out,
        );
        let _ = writeln!(
            out,
            r##"  <circle cx="{cx:.1}" cy="{cy:.1}" r="{:.1}" fill="#1A212D" stroke="#2D3748" stroke-width="1.5"/>"##,
            inner_r - 2.0
        );
        let _ = writeln!(
            out,
            r##"  <text x="{cx:.1}" y="{:.1}" text-anchor="middle" fill="#F1F5F9" font-family="system-ui, -apple-system, sans-serif" font-size="15" font-weight="600">{}</text>"##,
            cy - 4.0,
            xml_escape(&truncate_label(&root_node.name, 16)),
        );
        let _ = writeln!(
            out,
            r##"  <text x="{cx:.1}" y="{:.1}" text-anchor="middle" fill="#94A3B8" font-family="system-ui, -apple-system, sans-serif" font-size="12">{}</text>"##,
            cy + 15.0,
            xml_escape(&format_bytes(root_node.size(mode))),
        );
    }

    out.push_str("</svg>\n");
    out
}

#[allow(clippy::too_many_arguments)]
fn emit_svg_ring(
    tree: &SpaceTree,
    parent: NodeId,
    mode: SizeMode,
    level: usize,
    max_levels: usize,
    a0: f64,
    a1: f64,
    inner_r: f64,
    ring_w: f64,
    cx: f64,
    cy: f64,
    parent_total: f64,
    color_base: usize,
    out: &mut String,
) {
    if level >= max_levels {
        return;
    }
    let span = a1 - a0;
    if span < 0.015 || parent_total <= 0.0 {
        return;
    }
    let r0 = inner_r + level as f64 * ring_w + 1.5;
    let r1 = inner_r + (level + 1) as f64 * ring_w - 1.5;

    let kids = tree.children(parent);
    let mut cursor = a0;
    for (idx, &cid) in kids.iter().take(28).enumerate() {
        let Some(node) = tree.try_node(cid) else {
            continue;
        };
        let sz = node.size(mode) as f64;
        if sz <= 0.0 {
            continue;
        }
        let wedge = (sz / parent_total) * span;
        let next = (cursor + wedge).min(a1);
        if next - cursor >= 0.01 {
            let color_idx = if level == 0 { idx } else { color_base };
            let fill = PALETTE[color_idx % PALETTE.len()];
            let d = annular_sector_path(cx, cy, r0, r1, cursor, next);
            let title = format!("{} — {}", node.name, format_bytes(node.size(mode)));
            let _ = writeln!(
                out,
                r##"  <path d="{d}" fill="{fill}" fill-opacity="{:.2}" stroke="#11151C" stroke-width="1"><title>{}</title></path>"##,
                if level == 0 { 0.92 } else { 0.72 },
                xml_escape(&title),
            );
            if node.is_dir {
                emit_svg_ring(
                    tree,
                    cid,
                    mode,
                    level + 1,
                    max_levels,
                    cursor,
                    next,
                    inner_r,
                    ring_w,
                    cx,
                    cy,
                    sz,
                    color_idx,
                    out,
                );
            }
        }
        cursor = next;
    }
}

fn annular_sector_path(cx: f64, cy: f64, r0: f64, r1: f64, a0: f64, a1: f64) -> String {
    let mut sweep = a1 - a0;
    if sweep >= std::f64::consts::TAU - 1e-4 {
        sweep = std::f64::consts::TAU - 1e-4;
    }
    let end = a0 + sweep;
    let sa0 = a0 - std::f64::consts::FRAC_PI_2;
    let sa1 = end - std::f64::consts::FRAC_PI_2;
    let large = u8::from(sweep > std::f64::consts::PI);

    let (x0_out, y0_out) = (cx + r1 * sa0.cos(), cy + r1 * sa0.sin());
    let (x1_out, y1_out) = (cx + r1 * sa1.cos(), cy + r1 * sa1.sin());
    let (x1_in, y1_in) = (cx + r0 * sa1.cos(), cy + r0 * sa1.sin());
    let (x0_in, y0_in) = (cx + r0 * sa0.cos(), cy + r0 * sa0.sin());

    format!(
        "M {x0_out:.2} {y0_out:.2} A {r1:.2} {r1:.2} 0 {large} 1 {x1_out:.2} {y1_out:.2} L {x1_in:.2} {y1_in:.2} A {r0:.2} {r0:.2} 0 {large} 0 {x0_in:.2} {y0_in:.2} Z"
    )
}

/// Escape a field for RFC-4180 CSV while neutralizing spreadsheet formula injection
/// (`=`, `+`, `-`, `@`, `\t`, `\r` prefixes).
pub fn csv_escape(s: &str) -> String {
    let needs_formula_guard = s
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '=' | '+' | '-' | '@' | '\t' | '\r'));
    let guarded = if needs_formula_guard {
        format!("'{s}")
    } else {
        s.to_owned()
    };
    if needs_formula_guard || guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

fn tsv_clean(s: &str) -> String {
    let cleaned = s.replace(['\t', '\n', '\r'], " ");
    if cleaned
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '=' | '+' | '-' | '@'))
    {
        format!("'{cleaned}")
    } else {
        cleaned
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Node;

    fn sample_tree() -> SpaceTree {
        let root = NodeId(0);
        let dir = NodeId(1);
        let file = NodeId(2);
        SpaceTree {
            root_path: "/tmp/demo".into(),
            nodes: vec![
                Node {
                    name: "demo".into(),
                    apparent_size: 2048,
                    allocated_size: 4096,
                    file_count: 1,
                    is_dir: true,
                    synthetic: false,
                    permission_denied: false,
                    birthtime_unix: None,
                    mtime_unix: 10,
                    children: vec![dir],
                    parent: None,
                },
                Node {
                    name: "dir \"quoted\"".into(),
                    apparent_size: 2048,
                    allocated_size: 4096,
                    file_count: 1,
                    is_dir: true,
                    synthetic: false,
                    permission_denied: false,
                    birthtime_unix: None,
                    mtime_unix: 20,
                    children: vec![file],
                    parent: Some(root),
                },
                Node {
                    name: "big,file.bin".into(),
                    apparent_size: 2048,
                    allocated_size: 4096,
                    file_count: 1,
                    is_dir: false,
                    synthetic: false,
                    permission_denied: false,
                    birthtime_unix: None,
                    mtime_unix: 30,
                    children: Vec::new(),
                    parent: Some(dir),
                },
            ],
            root,
            scanned_at_unix: 99,
            item_count: 3,
            skipped_errors: 0,
            hardlink_candidates: 0,
            hardlinks_deduped: 0,
            skipped_roots: Vec::new(),
            volume_key: None,
            max_depth: None,
            include_hidden: None,
            raw_root_bytes: None,
            raw_names: std::collections::HashMap::new(),
        }
    }

    #[test]
    fn json_reports_identify_their_schema_without_wrapping_tree_data() {
        let tree = sample_tree();
        for (kind, text) in [
            ("tree", json_full(&tree).unwrap()),
            (
                "summary",
                json_shallow(&tree, tree.root, SizeMode::OnDisk, 1),
            ),
        ] {
            let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(doc["schema_version"], 1);
            assert_eq!(doc["report_kind"], kind);
            assert_eq!(doc["root_path"], tree.root_path);
            if kind == "tree" {
                assert!(doc["nodes"].is_array());
                let decoded: SpaceTree = serde_json::from_str(&text).unwrap();
                decoded.validate().unwrap();
                assert_eq!(decoded.nodes.len(), tree.nodes.len());
            } else {
                assert!(doc["children"].is_array());
            }
        }
        let internal = serde_json::to_value(tree).unwrap();
        assert!(internal.get("schema_version").is_none());
    }

    #[test]
    fn gzip_json_matches_uncompressed_summaries_and_trees_byte_for_byte() {
        use flate2::read::GzDecoder;
        use std::io::Read as _;
        let tree = sample_tree();
        for (scope, expected) in [
            (JsonScope::Full, json_full(&tree).unwrap()),
            (
                JsonScope::Summary {
                    dir: tree.root,
                    mode: SizeMode::Apparent,
                    limit: 1,
                },
                json_shallow(&tree, tree.root, SizeMode::Apparent, 1),
            ),
        ] {
            let mut compressed = Vec::new();
            scope.write(&tree, true, &mut compressed).unwrap();
            let mut text = String::new();
            GzDecoder::new(compressed.as_slice())
                .read_to_string(&mut text)
                .unwrap();
            assert_eq!(text, expected);
            let mut short = &mut [0_u8; 5][..];
            assert!(scope.write(&tree, true, &mut short).is_err());
            let tmp = tempfile::tempdir().unwrap();
            let dest = tmp.path().join("tree.json.gz");
            std::fs::write(&dest, b"old").unwrap();
            scope.save(&tree, true, &dest).unwrap();
            assert_eq!(std::fs::read(&dest).unwrap(), compressed);
            assert!(scope.save(&tree, true, tmp.path()).is_err());
            assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn email_body_omits_private_paths_and_calls_out_partial_data() {
        let mut tree = sample_tree();
        tree.skipped_errors = 2;
        tree.skipped_roots.push("/private/journal".into());
        let msg = email_body(&tree, NodeId(1), SizeMode::Apparent, ReportLanguage::En);
        assert!(msg.contains("2 KiB") && msg.contains("incomplete"));
        for sensitive in ["journal", "/tmp", "demo", "quoted", "big,"] {
            assert!(!msg.contains(sensitive));
        }
        tree.skipped_errors = 0;
        let ru = email_body(&tree, tree.root, SizeMode::OnDisk, ReportLanguage::Ru);
        assert!(ru.contains("На диске") && ru.contains("4 KiB") && !ru.contains("неполное"));
    }

    #[test]
    fn html_report_is_escaped_localized_and_folder_scoped() {
        let mut tree = sample_tree();
        tree.nodes[2].name = "</th><script>alert(1)</script>&\"".into();
        tree.skipped_errors = 4;
        tree.max_depth = Some(2);
        let report = report_html(&tree, NodeId(1), SizeMode::OnDisk, 0, ReportLanguage::Ru);
        assert!(report.starts_with("<!doctype html>") && report.contains("lang=\"ru\""));
        assert!(report.contains("Неполное сканирование"));
        assert!(report.contains("Ограничение глубины 2"));
        assert!(report.contains("dir &quot;quoted&quot;"));
        assert!(report.contains("&lt;script&gt;alert(1)&lt;/script&gt;&amp;&quot;"));
        assert!(!report.contains("<script") && !report.contains("src=\""));
        assert!(report.contains("4096 B") && report.contains("100.0%"));
        let root = report_html(&tree, tree.root, SizeMode::Apparent, 1, ReportLanguage::En);
        assert!(!root.contains("alert(1)") && root.contains("2048 B"));
        let empty = report_html(&tree, NodeId(2), SizeMode::Apparent, 0, ReportLanguage::En);
        assert!(empty.contains("No indexed items"));
    }

    #[test]
    fn csv_tsv_json_and_svg_exports_work() {
        let tree = sample_tree();
        let csv = children_csv(&tree, tree.root, SizeMode::OnDisk, 0);
        assert!(csv.contains("\"dir \"\"quoted\"\"\",dir,4096,2048,4096,1,20"));

        let top_csv = largest_csv(&tree, tree.root, SizeMode::Apparent, 5);
        assert!(top_csv.contains("\"big,file.bin\",file,2048"));

        let tsv = nodes_tsv(&tree, &[NodeId(2)], SizeMode::OnDisk);
        assert!(tsv.contains("4096\t"));
        assert!(tsv.contains("big,file.bin"));

        let shallow: serde_json::Value =
            serde_json::from_str(&json_shallow(&tree, tree.root, SizeMode::OnDisk, 10)).unwrap();
        assert_eq!(shallow["total_bytes"], 4096);
        assert_eq!(shallow["children"][0]["name"], "dir \"quoted\"");

        let full: SpaceTree = serde_json::from_str(&json_full(&tree).unwrap()).unwrap();
        assert_eq!(full.item_count, 3);

        let svg = sunburst_svg(&tree, tree.root, SizeMode::OnDisk, 3, 600);
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("<path d=\"M "));
        assert!(svg.contains("</svg>"));

        assert_eq!(csv_escape("=CMD|' /C calc'!A0"), "\"'=CMD|' /C calc'!A0\"");
        assert_eq!(csv_escape("+SUM(A1:A2)"), "\"'+SUM(A1:A2)\"");
        assert_eq!(csv_escape("/Users/alice/file.txt"), "/Users/alice/file.txt");
        assert_eq!(
            xml_escape("bad\x00\x07\x1f<tag>'\"&"),
            "bad&lt;tag&gt;&apos;&quot;&amp;"
        );
    }
}
