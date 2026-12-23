//! Quick Clean junk groups: human-readable Safe vs Review cards with
//! automatic selection for Safe (`low` risk) findings only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Align, Color32, Layout, RichText, Sense};
use space_clean::{Finding, JunkScanProgress, ScanReport};

use crate::i18n::t;
use crate::theme::type_scale;
use crate::theme::{self, ACCENT, DANGER, MUTED, PANEL_2, SAFE, TEXT};
use crate::widgets::{self, CheckVisual};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JunkGroup {
    Safe,
    Review,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FindingSortKey {
    #[default]
    Size,
    Path,
    Age,
    Selected,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortDir {
    Asc,
    #[default]
    Desc,
}

impl SortDir {
    fn toggled(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }
}

impl FindingSortKey {
    const ALL: [Self; 4] = [Self::Size, Self::Path, Self::Age, Self::Selected];

    const fn default_dir(self) -> SortDir {
        match self {
            Self::Path => SortDir::Asc,
            Self::Size | Self::Age | Self::Selected => SortDir::Desc,
        }
    }

    fn translated_label(self) -> &'static str {
        match self {
            Self::Size => t("Size"),
            Self::Path => t("Path"),
            Self::Age => t("Age"),
            Self::Selected => t("Checked"),
        }
    }

    fn translated_hint(self, dir: SortDir) -> &'static str {
        match (self, dir) {
            (Self::Size, SortDir::Desc) => t("Largest first"),
            (Self::Size, SortDir::Asc) => t("Smallest first"),
            (Self::Path, SortDir::Asc) => t("Path A–Z"),
            (Self::Path, SortDir::Desc) => t("Path Z–A"),
            (Self::Age, SortDir::Desc) => t("Oldest first"),
            (Self::Age, SortDir::Asc) => t("Newest first"),
            (Self::Selected, SortDir::Desc) => t("Selected first"),
            (Self::Selected, SortDir::Asc) => t("Unselected first"),
        }
    }
}

struct SortedCatCache {
    report_version: u64,
    group: JunkGroup,
    cat_name: String,
    sort_key: FindingSortKey,
    sort_dir: SortDir,
    selection_version: u64,
    indices: Vec<usize>,
}

#[derive(Default)]
pub struct JunkPanelState {
    pub(crate) jump: widgets::RowJump,
    pub open: bool,
    pub loading: bool,
    report: Option<JunkReport>,
    report_version: u64,
    pub progress: JunkScanProgress,
    pub scan_started: Option<Instant>,
    selection: Selection,
    pub safe_open: bool,
    pub review_open: bool,
    pub expanded_cat: Option<(JunkGroup, String)>,
    pub sort_key: FindingSortKey,
    pub sort_dir: SortDir,
    sorted_cache: Option<SortedCatCache>,
    lanes_cache: Option<LanesCache>,
    inside_cache: Option<InsideCache>,
    pub error: Option<String>,
}

fn prune_nested_group_findings(mut findings: Vec<Finding>) -> Vec<Finding> {
    use std::collections::HashSet;
    let mut seen_paths = HashSet::with_capacity(findings.len());
    findings.retain(|f| seen_paths.insert((f.path.clone(), f.report_only)));

    let mut safe_dirs = HashSet::new();
    let mut review_dirs = HashSet::new();
    for f in &findings {
        if f.report_only || !f.is_dir {
            continue;
        }
        if is_safe_finding(f) {
            safe_dirs.insert(f.path.clone());
        } else {
            review_dirs.insert(f.path.clone());
        }
    }
    if safe_dirs.is_empty() && review_dirs.is_empty() {
        return findings;
    }
    findings.retain(|f| {
        if f.report_only {
            return true;
        }
        let dirs = if is_safe_finding(f) {
            &safe_dirs
        } else {
            &review_dirs
        };
        !f.path.ancestors().skip(1).any(|anc| dirs.contains(anc))
    });
    findings
}

/// Only explicit low-risk non-report-only rules qualify for automatic selection.
fn found_inside(findings: &[Finding], dir: &Path) -> (u64, u64) {
    let mut inside: Vec<&Finding> = findings
        .iter()
        .filter(|f| !f.report_only && f.path != dir && f.path.starts_with(dir))
        .collect();
    // Parents sort before their children, so a counted parent covers them.
    inside.sort_by(|a, b| a.path.cmp(&b.path));
    let (mut safe, mut review) = (0u64, 0u64);
    let mut last: Option<&Path> = None;
    for f in inside {
        if last.is_some_and(|parent| f.path.starts_with(parent)) {
            continue;
        }
        last = Some(&f.path);
        if is_safe_finding(f) {
            safe = safe.saturating_add(f.bytes);
        } else {
            review = review.saturating_add(f.bytes);
        }
    }
    (safe, review)
}

pub fn is_safe_finding(finding: &Finding) -> bool {
    !finding.report_only && finding.risk_level() == space_clean::Risk::Low
}

fn risk_level_for(finding: &Finding) -> u8 {
    match finding.risk_level() {
        space_clean::Risk::High | space_clean::Risk::ReportOnly => 2,
        space_clean::Risk::Medium => 1,
        space_clean::Risk::Low => 0,
    }
}

/// Short risk badge for category headers.
fn badge(risk: u8) -> (&'static str, Color32, &'static str) {
    match risk {
        0 => ("Safe", SAFE(), "Rebuilt or re-downloaded automatically"),
        1 => (
            "Check",
            ACCENT(),
            "Usually fine — check the list before trashing",
        ),
        _ => (
            "Careful",
            DANGER(),
            "May hold data you want — check each item",
        ),
    }
}

impl JunkPanelState {
    pub(crate) fn show_finding(&mut self, path: &Path) -> bool {
        let Some((index, finding)) = self.report.as_ref().and_then(|r| {
            r.scan
                .findings
                .iter()
                .enumerate()
                .find(|(_, f)| !f.report_only && f.path == path)
        }) else {
            return false;
        };
        let group = if is_safe_finding(finding) {
            self.safe_open = true;
            JunkGroup::Safe
        } else {
            self.review_open = true;
            JunkGroup::Review
        };
        self.open = true;
        self.expanded_cat = Some((group, finding.category.clone()));
        self.jump = widgets::RowJump::to(index);
        true
    }

    pub fn report(&self) -> Option<&ScanReport> {
        self.report.as_ref().map(|report| &report.scan)
    }

    pub fn selected_count(&self) -> usize {
        self.selection.count
    }

    pub fn selected_bytes(&self) -> u64 {
        self.selection.bytes()
    }

    pub fn selection_version(&self) -> u64 {
        self.selection.version
    }

    pub fn report_version(&self) -> u64 {
        self.report_version
    }

    /// Junk rule covering `path` (the path itself or a parent), from the last junk scan.
    pub fn risk_hint(&self, path: &Path) -> Option<(String, &'static str, Color32, &'static str)> {
        let f = self
            .report()?
            .findings
            .iter()
            .filter(|f| path.starts_with(&f.path))
            .max_by_key(|f| f.path.as_os_str().len())?;
        let (label, color, hint) = if f.report_only {
            (
                "Report only",
                MUTED(),
                "Listed for information — never removed",
            )
        } else {
            badge(risk_level_for(f))
        };
        Some((cat_title(&f.category), label, color, hint))
    }

    /// Cleanable findings strictly inside `dir`, as `(safe, worth a look)` byte
    /// totals. A finding nested in another counted one is not counted again;
    /// listed-only findings never count.
    /// The last folder is cached, so a repaint does not walk the report again.
    pub fn found_inside(&mut self, dir: &Path) -> (u64, u64) {
        let Some(report) = &self.report else {
            return (0, 0);
        };
        if let Some(cache) = &self.inside_cache {
            if cache.report_version == self.report_version && cache.dir == dir {
                return cache.totals;
            }
        }
        let totals = found_inside(&report.scan.findings, dir);
        self.inside_cache = Some(InsideCache {
            report_version: self.report_version,
            dir: dir.to_owned(),
            totals,
        });
        totals
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    pub fn open_and_scan(&mut self) {
        self.jump = Default::default();
        self.open = true;
        self.loading = true;
        self.error = None;
        self.progress = JunkScanProgress::default();
        self.scan_started = Some(Instant::now());
        self.clear_selection();
        self.safe_open = false;
        self.review_open = false;
        self.expanded_cat = None;
    }

    /// Replace the active scan report, preselecting only `Safe` findings.
    pub fn set_report(&mut self, mut report: ScanReport) {
        self.jump = Default::default();
        self.loading = false;
        self.scan_started = None;
        self.safe_open = false;
        self.review_open = false;
        self.expanded_cat = None;
        self.sorted_cache = None;
        report.findings = prune_nested_group_findings(report.findings);
        let next_version = self.selection.version.wrapping_add(1);
        let mut selection = Selection::from_safe_findings(&report.findings);
        selection.version = next_version;
        self.selection = selection;
        self.report_version = self.report_version.wrapping_add(1);
        self.report = Some(JunkReport::new(report));
    }

    pub fn selected_findings(&self) -> Vec<Finding> {
        let Some(report) = &self.report else {
            return Vec::new();
        };
        report
            .scan
            .findings
            .iter()
            .enumerate()
            .filter(|(index, finding)| self.selection.contains(*index) && !finding.report_only)
            .map(|(_, finding)| finding.clone())
            .collect()
    }

    pub fn exclude_paths(&mut self, paths: &[PathBuf]) {
        let Some(report) = &self.report else { return };
        // Whole groups are removed at once, so avoid comparing every pair.
        let excluded: std::collections::HashSet<&Path> =
            paths.iter().map(PathBuf::as_path).collect();
        for (index, finding) in report.scan.findings.iter().enumerate() {
            if finding.path.ancestors().any(|dir| excluded.contains(dir)) {
                self.selection.set(index, finding, false);
            }
        }
    }

    /// Prune trashed/missing paths in-place, preserving user selection choices on survivors.
    pub fn remove_paths(&mut self, removed: &[PathBuf]) {
        self.jump = Default::default();
        if removed.is_empty() {
            return;
        }
        let Some(old) = self.report.take() else {
            return;
        };
        let mut kept_findings = Vec::with_capacity(old.scan.findings.len());
        let mut kept_selected = Vec::with_capacity(old.scan.findings.len());
        let mut total_bytes = 0_u64;
        let mut changed = false;

        for (index, finding) in old.scan.findings.into_iter().enumerate() {
            if removed.iter().any(|path| finding.path.starts_with(path)) {
                changed = true;
                continue;
            }
            let was_selected = self.selection.contains(index) && !finding.report_only;
            total_bytes = total_bytes.saturating_add(finding.bytes);
            kept_findings.push(finding);
            kept_selected.push(was_selected);
        }

        let scan = ScanReport {
            findings: kept_findings,
            total_bytes,
            rules_matched: old.scan.rules_matched,
            rules_scanned: old.scan.rules_scanned,
            skipped_roots: old.scan.skipped_roots,
        };

        let mut next_selection = Selection {
            included: vec![false; scan.findings.len()],
            ..Selection::default()
        };
        for (index, (finding, on)) in scan.findings.iter().zip(kept_selected).enumerate() {
            if on {
                next_selection.set(index, finding, true);
            }
        }
        next_selection.version = if changed {
            self.selection.version.wrapping_add(1)
        } else {
            self.selection.version
        };
        let next_report = JunkReport::new(scan);

        if let Some((group, cat_name)) = &self.expanded_cat {
            let exists = next_report
                .categories_for(*group)
                .iter()
                .any(|c| c.name == *cat_name);
            if !exists {
                self.expanded_cat = None;
            }
        }

        self.selection = next_selection;
        self.sorted_cache = None;
        if changed {
            self.report_version = self.report_version.wrapping_add(1);
        }
        self.report = Some(next_report);
    }

    pub fn has_cleanable_items(&self) -> bool {
        self.report
            .as_ref()
            .is_some_and(|r| r.safe_count > 0 || r.review_count > 0)
    }

    pub fn total_cleanable_bytes(&self) -> u64 {
        self.report
            .as_ref()
            .map(|r| r.safe_bytes.saturating_add(r.review_bytes))
            .unwrap_or(0)
    }

    /// `(count, bytes)` of listed-only findings that never enter the selection.
    pub fn report_only_stats(&self) -> (usize, u64) {
        self.report
            .as_ref()
            .map_or((0, 0), |r| (r.report_only_count, r.report_only_bytes))
    }

    /// Return `(total_count, total_bytes, selected_count, selected_bytes)` for `group`.
    pub fn group_stats(&self, group: JunkGroup) -> (usize, u64, usize, u64) {
        let Some(report) = &self.report else {
            return (0, 0, 0, 0);
        };
        let (total_count, total_bytes) = match group {
            JunkGroup::Safe => (report.safe_count, report.safe_bytes),
            JunkGroup::Review => (report.review_count, report.review_bytes),
        };
        let mut sel_count = 0usize;
        let mut sel_bytes = 0u64;
        for cat in report.categories_for(group) {
            for &idx in &cat.indices {
                if self.selection.contains(idx) {
                    sel_count += 1;
                    sel_bytes = sel_bytes.saturating_add(report.scan.findings[idx].bytes);
                }
            }
        }
        (total_count, total_bytes, sel_count, sel_bytes)
    }

    /// One row per category for the Quick clean lanes, largest first.
    /// `group` is `None` for listed-only findings, which can never be selected.
    /// Rebuilt only when the report or the selection changes.
    pub fn lane_rows(&mut self, group: Option<JunkGroup>) -> Arc<[LaneRow]> {
        let key = (self.report_version, self.selection.version);
        if self.lanes_cache.as_ref().is_none_or(|c| c.key != key) {
            self.lanes_cache = Some(LanesCache {
                key,
                safe: self.build_lane_rows(Some(JunkGroup::Safe)).into(),
                review: self.build_lane_rows(Some(JunkGroup::Review)).into(),
                listed: self.build_lane_rows(None).into(),
            });
        }
        let cache = self.lanes_cache.as_ref().expect("filled above");
        match group {
            Some(JunkGroup::Safe) => cache.safe.clone(),
            Some(JunkGroup::Review) => cache.review.clone(),
            None => cache.listed.clone(),
        }
    }

    fn build_lane_rows(&self, group: Option<JunkGroup>) -> Vec<LaneRow> {
        let Some(report) = &self.report else {
            return Vec::new();
        };
        let Some(group) = group else {
            let mut by_cat = BTreeMap::<&str, (usize, u64)>::new();
            for f in report.scan.findings.iter().filter(|f| f.report_only) {
                let e = by_cat.entry(f.category.as_str()).or_default();
                e.0 += 1;
                e.1 = e.1.saturating_add(f.bytes);
            }
            let mut rows: Vec<LaneRow> = by_cat
                .into_iter()
                .map(|(name, (count, bytes))| LaneRow {
                    category: name.to_owned(),
                    count,
                    bytes,
                    selected: 0,
                })
                .collect();
            rows.sort_by(|a, b| {
                b.bytes
                    .cmp(&a.bytes)
                    .then_with(|| a.category.cmp(&b.category))
            });
            return rows;
        };
        report
            .categories_for(group)
            .iter()
            .map(|cat| LaneRow {
                category: cat.name.clone(),
                count: cat.indices.len(),
                bytes: cat.bytes,
                selected: cat
                    .indices
                    .iter()
                    .filter(|&&i| self.selection.contains(i))
                    .count(),
            })
            .collect()
    }

    pub fn set_category_selected(&mut self, group: JunkGroup, category: &str, on: bool) {
        let Some(report) = &self.report else { return };
        if let Some(cat) = report
            .categories_for(group)
            .iter()
            .find(|c| c.name == category)
        {
            self.selection.set_category(cat, &report.scan.findings, on);
        }
    }

    /// Open `category` in its group card below the lanes.
    pub fn focus_category(&mut self, group: JunkGroup, category: &str) {
        match group {
            JunkGroup::Safe => self.safe_open = true,
            JunkGroup::Review => self.review_open = true,
        }
        self.expanded_cat = Some((group, category.to_owned()));
    }

    pub fn set_group_selected(&mut self, group: JunkGroup, on: bool) {
        let Some(report) = &self.report else { return };
        for cat in report.categories_for(group) {
            self.selection.set_category(cat, &report.scan.findings, on);
        }
    }
}

struct LanesCache {
    /// Report and selection versions the rows were built from.
    key: (u64, u64),
    safe: Arc<[LaneRow]>,
    review: Arc<[LaneRow]>,
    listed: Arc<[LaneRow]>,
}

struct InsideCache {
    report_version: u64,
    dir: PathBuf,
    totals: (u64, u64),
}

/// A category as one line of a Quick clean lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneRow {
    pub category: String,
    pub count: usize,
    pub bytes: u64,
    pub selected: usize,
}

/// Keeps checkbox membership and its displayed totals in sync.
#[derive(Default)]
struct Selection {
    included: Vec<bool>,
    count: usize,
    // Retain the exact sum so deselection stays correct even if the display saturates.
    bytes: u128,
    version: u64,
}

impl Selection {
    fn from_safe_findings(findings: &[Finding]) -> Self {
        let mut selection = Self {
            included: vec![false; findings.len()],
            ..Self::default()
        };
        for (index, finding) in findings.iter().enumerate() {
            if is_safe_finding(finding) {
                selection.set(index, finding, true);
            }
        }
        selection
    }

    fn contains(&self, index: usize) -> bool {
        self.included.get(index).copied().unwrap_or(false)
    }

    fn set(&mut self, index: usize, finding: &Finding, included: bool) {
        let Some(current) = self.included.get_mut(index) else {
            return;
        };
        let included = included && !finding.report_only;
        if *current == included {
            return;
        }
        *current = included;
        self.version = self.version.wrapping_add(1);
        if included {
            self.count += 1;
            self.bytes += u128::from(finding.bytes);
        } else {
            self.count -= 1;
            self.bytes -= u128::from(finding.bytes);
        }
    }

    fn set_category(&mut self, category: &CatAgg, findings: &[Finding], included: bool) {
        for &index in &category.indices {
            self.set(index, &findings[index], included);
        }
    }

    fn clear(&mut self) {
        if self.count > 0 {
            self.version = self.version.wrapping_add(1);
        }
        self.included.fill(false);
        self.count = 0;
        self.bytes = 0;
    }

    fn bytes(&self) -> u64 {
        self.bytes.min(u128::from(u64::MAX)) as u64
    }
}

struct CatAgg {
    name: String,
    bytes: u64,
    indices: Vec<usize>,
    /// Highest rule risk among removable items in this bucket: 0 low, 1 medium, 2 high.
    risk: u8,
}

struct JunkReport {
    scan: ScanReport,
    safe_categories: Vec<CatAgg>,
    review_categories: Vec<CatAgg>,
    safe_bytes: u64,
    safe_count: usize,
    review_bytes: u64,
    review_count: usize,
    report_only_bytes: u64,
    report_only_count: usize,
}

impl JunkReport {
    fn new(scan: ScanReport) -> Self {
        let mut grouped = BTreeMap::<(JunkGroup, String), CatAgg>::new();
        let mut safe_bytes = 0_u64;
        let mut safe_count = 0_usize;
        let mut review_bytes = 0_u64;
        let mut review_count = 0_usize;
        let mut report_only_bytes = 0_u64;
        let mut report_only_count = 0_usize;

        for (index, finding) in scan.findings.iter().enumerate() {
            if finding.report_only {
                report_only_bytes = report_only_bytes.saturating_add(finding.bytes);
                report_only_count += 1;
                continue;
            }
            let group = if is_safe_finding(finding) {
                safe_bytes = safe_bytes.saturating_add(finding.bytes);
                safe_count += 1;
                JunkGroup::Safe
            } else {
                review_bytes = review_bytes.saturating_add(finding.bytes);
                review_count += 1;
                JunkGroup::Review
            };
            let key = (group, finding.category.clone());
            let cat = grouped.entry(key).or_insert_with(|| CatAgg {
                name: finding.category.clone(),
                bytes: 0,
                indices: Vec::new(),
                risk: 0,
            });
            cat.bytes = cat.bytes.saturating_add(finding.bytes);
            cat.risk = cat.risk.max(risk_level_for(finding));
            cat.indices.push(index);
        }

        let mut safe_categories = Vec::new();
        let mut review_categories = Vec::new();
        for ((group, _), mut cat) in grouped {
            cat.indices.sort_by(|&a, &b| {
                scan.findings[b]
                    .bytes
                    .cmp(&scan.findings[a].bytes)
                    .then_with(|| a.cmp(&b))
            });
            match group {
                JunkGroup::Safe => safe_categories.push(cat),
                JunkGroup::Review => review_categories.push(cat),
            }
        }
        let sort_cats = |cats: &mut Vec<CatAgg>| {
            cats.sort_by(|a, b| {
                std::cmp::Reverse(a.bytes)
                    .cmp(&std::cmp::Reverse(b.bytes))
                    .then_with(|| a.name.cmp(&b.name))
            });
        };
        sort_cats(&mut safe_categories);
        sort_cats(&mut review_categories);

        Self {
            scan,
            safe_categories,
            review_categories,
            safe_bytes,
            safe_count,
            review_bytes,
            review_count,
            report_only_bytes,
            report_only_count,
        }
    }

    fn categories_for(&self, group: JunkGroup) -> &[CatAgg] {
        match group {
            JunkGroup::Safe => &self.safe_categories,
            JunkGroup::Review => &self.review_categories,
        }
    }
}

/// Shared collapsible group card used by Quick Clean (Safe junk, Downloads, App data).
#[allow(clippy::too_many_arguments)]
pub(crate) fn group_card(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    badge_label: &str,
    badge_color: Color32,
    badge_hint: &str,
    total_count: usize,
    total_bytes: u64,
    selected_count: usize,
    open: &mut bool,
    on_toggle_all: impl FnOnce(bool),
    body: impl FnOnce(&mut egui::Ui),
) {
    let visual = if total_count > 0 && selected_count == total_count {
        CheckVisual::Checked
    } else if selected_count > 0 {
        CheckVisual::Partial
    } else {
        CheckVisual::Unchecked
    };
    let check_target = !(total_count > 0 && selected_count == total_count);

    egui::Frame::new()
        .fill(theme::PANEL())
        .stroke(egui::Stroke::new(1.0_f32, theme::BORDER()))
        .corner_radius(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 64.0), Sense::click());
            let p = ui.painter();
            if selected_count > 0 {
                p.rect_filled(rect, 10.0, ACCENT().gamma_multiply(0.05));
            } else if resp.hovered() {
                p.rect_filled(rect, 10.0, PANEL_2().gamma_multiply(0.5));
            }
            if resp.has_focus() {
                crate::theme::paint_focus_ring(p, rect);
            }

            let cy = rect.center().y;
            let cb = egui::Rect::from_center_size(
                egui::pos2(rect.left() + 24.0, cy),
                egui::vec2(16.0, 16.0),
            );
            let cb_hover = resp.hovered()
                && ui
                    .input(|i| i.pointer.hover_pos())
                    .is_some_and(|h| cb.expand(6.0).contains(h));
            widgets::paint_checkbox(p, cb, visual, cb_hover);

            // Right side: chevron + total bytes + count caption
            let chev = egui::Rect::from_center_size(
                egui::pos2(rect.right() - 22.0, cy),
                egui::vec2(14.0, 14.0),
            );
            crate::icons::paint(
                p,
                if *open {
                    crate::icons::Icon::ChevronDown
                } else {
                    crate::icons::Icon::ChevronRight
                },
                chev,
                MUTED(),
            );

            let right_edge = rect.right() - 40.0;
            let size_g = p.layout_no_wrap(
                crate::i18n::bytes(total_bytes),
                egui::FontId::monospace(type_scale::lead()),
                if selected_count > 0 { ACCENT() } else { TEXT() },
            );
            let count_text = if selected_count > 0 && selected_count < total_count {
                crate::tr!("{} of {} selected", selected_count, total_count)
            } else {
                widgets::count_noun(total_count, "item")
            };
            let count_g = p.layout_no_wrap(
                count_text,
                egui::FontId::proportional(type_scale::caption()),
                if selected_count > 0 {
                    ACCENT()
                } else {
                    MUTED()
                },
            );
            let right_w = size_g.size().x.max(count_g.size().x);
            p.galley(
                egui::pos2(right_edge - size_g.size().x, rect.top() + 12.0),
                size_g,
                TEXT(),
            );
            p.galley(
                egui::pos2(right_edge - count_g.size().x, rect.top() + 36.0),
                count_g,
                MUTED(),
            );

            // Left text column: title + badge pill, subtitle below.
            let text_left = rect.left() + 48.0;
            let text_max_w = (right_edge - right_w - 16.0 - text_left).max(60.0);

            let badge_g = p.layout_no_wrap(
                badge_label.to_owned(),
                egui::FontId::proportional(type_scale::caption()),
                badge_color,
            );
            let badge_w = badge_g.size().x + 14.0;
            let title_max_w = (text_max_w - badge_w - 8.0).max(40.0);
            let mut title_job = egui::text::LayoutJob::simple_singleline(
                title.to_owned(),
                egui::FontId::proportional(type_scale::lead()),
                TEXT(),
            );
            title_job.wrap = egui::text::TextWrapping::truncate_at_width(title_max_w);
            let title_g = p.layout_job(title_job);
            let title_w = title_g.size().x;
            p.galley(egui::pos2(text_left, rect.top() + 12.0), title_g, TEXT());

            let pill_rect = egui::Rect::from_min_size(
                egui::pos2(text_left + title_w + 8.0, rect.top() + 12.0),
                egui::vec2(badge_w, 20.0),
            );
            p.rect_stroke(
                pill_rect,
                6.0,
                egui::Stroke::new(1.0_f32, badge_color.gamma_multiply(0.55)),
                egui::StrokeKind::Inside,
            );
            p.galley(
                egui::pos2(
                    pill_rect.left() + 7.0,
                    pill_rect.center().y - badge_g.size().y * 0.5,
                ),
                badge_g,
                badge_color,
            );

            let mut sub_job = egui::text::LayoutJob::simple_singleline(
                subtitle.to_owned(),
                egui::FontId::proportional(type_scale::caption()),
                MUTED(),
            );
            sub_job.wrap = egui::text::TextWrapping::truncate_at_width(text_max_w);
            let sub_g = p.layout_job(sub_job);
            p.galley(egui::pos2(text_left, rect.top() + 36.0), sub_g, MUTED());

            let a11y_title = title.to_owned();
            let resp = resp.on_hover_text(badge_hint);
            resp.widget_info(move || {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, a11y_title.as_str())
            });
            if resp.clicked() {
                let on_cb = ui
                    .input(|i| i.pointer.interact_pos())
                    .is_some_and(|h| cb.expand(8.0).contains(h));
                if on_cb && total_count > 0 {
                    on_toggle_all(check_target);
                } else {
                    *open = !*open;
                }
            }

            if *open {
                widgets::divider(ui);
                egui::Frame::new()
                    .fill(theme::BG())
                    .corner_radius(egui::CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 10,
                        se: 10,
                    })
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        body(ui);
                    });
            }
        });
}

/// Draw either the `Safe` card or `Review` card from `JunkPanelState`.
/// Sets `reveal` on "Show in Finder" or `delete_now` on permanent deletion context actions.
pub(crate) fn draw_group_card(
    ui: &mut egui::Ui,
    state: &mut JunkPanelState,
    group: JunkGroup,
    reveal: &mut Option<PathBuf>,
    delete_now: &mut Option<Vec<Finding>>,
) {
    let (total_count, total_bytes, selected_count, _selected_bytes) = state.group_stats(group);
    if total_count == 0 {
        return;
    }
    let (title, subtitle, badge_label, badge_color, badge_hint) = match group {
        JunkGroup::Safe => (
            t("Safe junk"),
            t("App and browser caches, logs and temporary files — recreated automatically"),
            t("Safe"),
            SAFE(),
            t("Rebuilt or re-downloaded automatically"),
        ),
        JunkGroup::Review => (
            t("App & developer data"),
            t("Build caches, dev tools, virtual machines and app leftovers — review before trashing"),
            t("Check"),
            ACCENT(),
            t("Usually fine — check the list before trashing"),
        ),
    };

    let mut open = match group {
        JunkGroup::Safe => state.safe_open,
        JunkGroup::Review => state.review_open,
    };
    let mut toggle_all = None;

    group_card(
        ui,
        title,
        subtitle,
        badge_label,
        badge_color,
        badge_hint,
        total_count,
        total_bytes,
        selected_count,
        &mut open,
        |on| toggle_all = Some(on),
        |ui| {
            draw_group_categories(ui, state, group, reveal, delete_now);
        },
    );

    match group {
        JunkGroup::Safe => state.safe_open = open,
        JunkGroup::Review => state.review_open = open,
    }
    if let Some(on) = toggle_all {
        state.set_group_selected(group, on);
    }
}

fn draw_group_categories(
    ui: &mut egui::Ui,
    state: &mut JunkPanelState,
    group: JunkGroup,
    reveal: &mut Option<PathBuf>,
    delete_now: &mut Option<Vec<Finding>>,
) {
    let Some(report) = state.report.as_ref() else {
        return;
    };
    let findings = &report.scan.findings;
    let cats = report.categories_for(group);
    let mut next_expanded = state.expanded_cat.clone();
    let mut toggle_cat: Option<(&[usize], bool)> = None;

    ui.spacing_mut().item_spacing.y = 2.0;
    for cat in cats {
        let is_open = state
            .expanded_cat
            .as_ref()
            .is_some_and(|(g, name)| *g == group && name == &cat.name);
        let total = cat.indices.len();
        let picked = cat
            .indices
            .iter()
            .filter(|&&i| state.selection.contains(i))
            .count();
        let all = total > 0 && picked == total;
        let visual = if all {
            CheckVisual::Checked
        } else if picked > 0 {
            CheckVisual::Partial
        } else {
            CheckVisual::Unchecked
        };

        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), Sense::click());
        let p = ui.painter();
        if picked > 0 {
            p.rect_filled(rect, 6.0, ACCENT().gamma_multiply(0.06));
        } else if resp.hovered() {
            p.rect_filled(rect, 6.0, PANEL_2().gamma_multiply(0.55));
        }
        if resp.has_focus() {
            crate::theme::paint_focus_ring(p, rect);
        }
        let cy = rect.center().y;
        let cb = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 14.0, cy),
            egui::vec2(15.0, 15.0),
        );
        let cb_hot = resp.hovered()
            && ui
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|h| cb.expand(5.0).contains(h));
        widgets::paint_checkbox(p, cb, visual, cb_hot);

        crate::icons::paint(
            p,
            if is_open {
                crate::icons::Icon::ChevronDown
            } else {
                crate::icons::Icon::ChevronRight
            },
            egui::Rect::from_center_size(
                egui::pos2(rect.left() + 34.0, cy),
                egui::vec2(12.0, 12.0),
            ),
            MUTED(),
        );

        let size_g = p.layout_no_wrap(
            crate::i18n::bytes(cat.bytes),
            egui::FontId::monospace(type_scale::mono()),
            TEXT(),
        );
        let size_x = rect.right() - 10.0 - size_g.size().x;
        p.galley(
            egui::pos2(size_x, cy - size_g.size().y * 0.5),
            size_g,
            TEXT(),
        );

        let mut right_limit = size_x - 10.0;
        if group == JunkGroup::Review {
            let (risk_label, risk_color, _) = badge(cat.risk);
            let risk_g = p.layout_no_wrap(
                t(risk_label).to_owned(),
                egui::FontId::proportional(type_scale::caption()),
                risk_color,
            );
            let rx = right_limit - risk_g.size().x - 4.0;
            p.galley(
                egui::pos2(rx, cy - risk_g.size().y * 0.5),
                risk_g,
                risk_color,
            );
            right_limit = rx - 10.0;
        }

        let name_x = rect.left() + 48.0;
        let max_w = (right_limit - name_x).max(40.0);
        let cat_title_str = cat_title(&cat.name);
        let cat_name = t(&cat_title_str);
        let src = sources(cat, findings);
        let line = if src.is_empty() {
            format!("{cat_name} · {total}")
        } else {
            format!("{cat_name} · {src} · {total}")
        };
        let mut job = egui::text::LayoutJob::simple_singleline(
            line,
            egui::FontId::proportional(type_scale::body()),
            TEXT(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
        let g = p.layout_job(job);
        p.galley(egui::pos2(name_x, cy - g.size().y * 0.5), g, TEXT());

        let a11y_cat = cat_name.to_owned();
        let resp = resp.on_hover_text(t(if is_open { "Hide items" } else { "Show items" }));
        resp.widget_info(move || {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, a11y_cat.as_str())
        });
        let cat_deletable: Vec<Finding> = cat
            .indices
            .iter()
            .map(|&idx| &findings[idx])
            .filter(|f| !f.report_only)
            .cloned()
            .collect();
        if !cat_deletable.is_empty() {
            resp.context_menu(|ui| {
                if ui
                    .button(
                        RichText::new(t("Delete category permanently…"))
                            .color(crate::theme::DANGER()),
                    )
                    .clicked()
                {
                    *delete_now = Some(cat_deletable.clone());
                    ui.close_menu();
                }
            });
        }
        if resp.clicked() {
            let on_cb = ui
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|h| cb.expand(6.0).contains(h));
            if on_cb {
                toggle_cat = Some((&cat.indices, !all));
            } else if is_open {
                next_expanded = None;
            } else {
                next_expanded = Some((group, cat.name.clone()));
            }
        }

        if is_open {
            let (_, _, hint) = badge(cat.risk);
            ui.indent(("cat_rows", &cat.name), |ui| {
                if group == JunkGroup::Review {
                    ui.label(widgets::caption(hint));
                    ui.add_space(2.0);
                }
                if cat.indices.len() > 1 {
                    draw_sort_bar(ui, &mut state.sort_key, &mut state.sort_dir);
                    ui.add_space(4.0);
                }
                let indices = sorted_cat_indices(
                    &mut state.sorted_cache,
                    state.report_version,
                    group,
                    cat,
                    findings,
                    &state.selection,
                    state.sort_key,
                    state.sort_dir,
                );
                draw_finding_rows(
                    ui,
                    group,
                    &cat.name,
                    indices,
                    findings,
                    &mut state.selection,
                    state.sort_key,
                    reveal,
                    &mut state.jump,
                    delete_now,
                );
                ui.add_space(4.0);
            });
        }
    }

    if let Some((indices, on)) = toggle_cat {
        for &idx in indices {
            state.selection.set(idx, &findings[idx], on);
        }
    }
    state.expanded_cat = next_expanded;
}

/// Which apps or tools the category's rules belong to ("xcode.derived-data" -> "xcode").
fn sources(cat: &CatAgg, findings: &[Finding]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for &i in &cat.indices {
        let id = findings[i].rule_id.as_str();
        let head = id.split(['.', '/', ':']).next().unwrap_or(id);
        if !names.contains(&head) {
            names.push(head);
        }
        if names.len() >= 3 {
            break;
        }
    }
    match names.len() {
        0 => String::new(),
        1 => names[0].to_owned(),
        2 => format!("{}, {}", names[0], names[1]),
        _ => format!("{}, {}…", names[0], names[1]),
    }
}

fn cmp_paths(a: &Path, b: &Path) -> std::cmp::Ordering {
    let sa = a.as_os_str().as_encoded_bytes();
    let sb = b.as_os_str().as_encoded_bytes();
    sa.iter()
        .map(u8::to_ascii_lowercase)
        .cmp(sb.iter().map(u8::to_ascii_lowercase))
        .then_with(|| sa.cmp(sb))
}

fn sort_finding_indices(
    indices: &mut [usize],
    findings: &[Finding],
    selection: &Selection,
    sort_key: FindingSortKey,
    sort_dir: SortDir,
) {
    indices.sort_by(|&a, &b| match sort_key {
        FindingSortKey::Size => {
            let ord = match sort_dir {
                SortDir::Desc => findings[b].bytes.cmp(&findings[a].bytes),
                SortDir::Asc => findings[a].bytes.cmp(&findings[b].bytes),
            };
            ord.then_with(|| a.cmp(&b))
        }
        FindingSortKey::Path => {
            let ord = match sort_dir {
                SortDir::Asc => cmp_paths(&findings[a].path, &findings[b].path),
                SortDir::Desc => cmp_paths(&findings[b].path, &findings[a].path),
            };
            ord.then_with(|| a.cmp(&b))
        }
        FindingSortKey::Age => match (findings[a].modified_unix, findings[b].modified_unix) {
            (Some(ta), Some(tb)) => {
                let ord = match sort_dir {
                    // Desc = oldest first (largest age = smallest timestamp)
                    SortDir::Desc => ta.cmp(&tb),
                    // Asc = newest first (smallest age = largest timestamp)
                    SortDir::Asc => tb.cmp(&ta),
                };
                ord.then_with(|| findings[b].bytes.cmp(&findings[a].bytes))
                    .then_with(|| a.cmp(&b))
            }
            // Unknown mtime always goes to the bottom in both directions
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => findings[b]
                .bytes
                .cmp(&findings[a].bytes)
                .then_with(|| a.cmp(&b)),
        },
        FindingSortKey::Selected => {
            let sa = selection.contains(a);
            let sb = selection.contains(b);
            let ord = match sort_dir {
                SortDir::Desc => sb.cmp(&sa),
                SortDir::Asc => sa.cmp(&sb),
            };
            ord.then_with(|| findings[b].bytes.cmp(&findings[a].bytes))
                .then_with(|| a.cmp(&b))
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn sorted_cat_indices<'a>(
    cache: &'a mut Option<SortedCatCache>,
    report_version: u64,
    group: JunkGroup,
    cat: &'a CatAgg,
    findings: &[Finding],
    selection: &Selection,
    sort_key: FindingSortKey,
    sort_dir: SortDir,
) -> &'a [usize] {
    if sort_key == FindingSortKey::Size && sort_dir == SortDir::Desc {
        return &cat.indices;
    }
    let sel_ver = if sort_key == FindingSortKey::Selected {
        selection.version
    } else {
        0
    };
    let valid = cache.as_ref().is_some_and(|c| {
        c.report_version == report_version
            && c.group == group
            && c.cat_name == cat.name
            && c.sort_key == sort_key
            && c.sort_dir == sort_dir
            && c.selection_version == sel_ver
    });
    if !valid {
        let mut indices = cat.indices.clone();
        sort_finding_indices(&mut indices, findings, selection, sort_key, sort_dir);
        *cache = Some(SortedCatCache {
            report_version,
            group,
            cat_name: cat.name.clone(),
            sort_key,
            sort_dir,
            selection_version: sel_ver,
            indices,
        });
    }
    &cache.as_ref().expect("populated cache").indices
}

fn draw_sort_bar(ui: &mut egui::Ui, sort_key: &mut FindingSortKey, sort_dir: &mut SortDir) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(widgets::caption("Sort:"));
        for key in FindingSortKey::ALL {
            let active = *sort_key == key;
            let shown_dir = if active { *sort_dir } else { key.default_dir() };
            let label = if active {
                let arrow = match *sort_dir {
                    SortDir::Desc => "↓",
                    SortDir::Asc => "↑",
                };
                format!("{} {arrow}", key.translated_label())
            } else {
                key.translated_label().to_owned()
            };
            if widgets::chip(ui, active, &label)
                .on_hover_text(key.translated_hint(shown_dir))
                .clicked()
            {
                if active {
                    *sort_dir = sort_dir.toggled();
                } else {
                    *sort_key = key;
                    *sort_dir = key.default_dir();
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_finding_rows(
    ui: &mut egui::Ui,
    group: JunkGroup,
    cat_name: &str,
    indices: &[usize],
    findings: &[Finding],
    selection: &mut Selection,
    sort_key: FindingSortKey,
    reveal: &mut Option<PathBuf>,
    jump: &mut widgets::RowJump,
    delete_now: &mut Option<Vec<Finding>>,
) {
    let spacing = ui.spacing().item_spacing.y;
    let row_height = ui
        .spacing()
        .interact_size
        .y
        .max(ui.spacing().icon_width)
        .max(24.0)
        .max(ui.fonts(|fonts| fonts.row_height(&egui::FontId::monospace(type_scale::mono()))));
    let stride = row_height + spacing;
    let total_height = (indices.len() as f32 * stride - spacing).max(0.0);
    let (_, rows_rect) = ui.allocate_space(egui::vec2(ui.available_width(), total_height));
    // Resolve against the active sort before clipping the virtual rows.
    if jump.pending {
        if let Some(offset) = indices.iter().position(|&id| Some(id) == jump.target) {
            let rect = egui::Rect::from_min_size(
                rows_rect.min + egui::vec2(0., offset as f32 * stride),
                egui::vec2(rows_rect.width(), row_height),
            );
            ui.scroll_to_rect(rect, Some(Align::Center));
            jump.pending = false;
        }
    }
    let visible = visible_rows(rows_rect, ui.clip_rect(), stride, indices.len());
    let visible_rect = egui::Rect::from_min_max(
        egui::pos2(
            rows_rect.left(),
            rows_rect.top() + visible.start as f32 * stride,
        ),
        rows_rect.right_bottom(),
    );
    let mut rows_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("junk_finding_rows", group, cat_name))
            .max_rect(visible_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mono_font = egui::FontId::monospace(type_scale::mono());
    let cap_font = egui::FontId::proportional(type_scale::caption());
    let size_col_w = widgets::text_width(ui, "1023.99 GiB", mono_font.clone())
        .max(widgets::text_width(ui, "1023,99 ГиБ", mono_font.clone()))
        .ceil()
        + 2.0;
    let age_col_w = if sort_key == FindingSortKey::Age {
        widgets::text_width(ui, "9999 days ago", cap_font.clone())
            .max(widgets::text_width(ui, "9999 дней назад", cap_font.clone()))
            .ceil()
            + 6.0
    } else {
        0.0
    };
    // One horizontal container per row, with IDs stable while scrolling.
    rows_ui.skip_ahead_auto_ids(visible.start);
    for row in visible {
        let index = indices[row];
        let finding = &findings[index];
        let age_text = finding
            .modified_unix
            .map(|ts| crate::i18n::age(now_unix.saturating_sub(ts)));
        let row_result = rows_ui.allocate_ui_with_layout(
            egui::vec2(rows_rect.width(), row_height),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_size(egui::vec2(rows_rect.width(), row_height));
                let mut included = selection.contains(index);
                if ui.checkbox(&mut included, "").changed() {
                    selection.set(index, finding, included);
                }
                let (size_rect, _) =
                    ui.allocate_exact_size(egui::vec2(size_col_w, row_height), Sense::hover());
                let size_g = ui.painter().layout_no_wrap(
                    crate::i18n::bytes(finding.bytes),
                    mono_font.clone(),
                    TEXT(),
                );
                ui.painter().galley(
                    egui::pos2(
                        size_rect.right() - size_g.size().x,
                        size_rect.center().y - size_g.size().y * 0.5,
                    ),
                    size_g,
                    TEXT(),
                );
                if sort_key == FindingSortKey::Age {
                    let age_str = age_text.as_deref().unwrap_or("—");
                    let (age_rect, _) =
                        ui.allocate_exact_size(egui::vec2(age_col_w, row_height), Sense::hover());
                    let age_g =
                        ui.painter()
                            .layout_no_wrap(age_str.to_owned(), cap_font.clone(), MUTED());
                    ui.painter().galley(
                        egui::pos2(
                            age_rect.right() - age_g.size().x,
                            age_rect.center().y - age_g.size().y * 0.5,
                        ),
                        age_g,
                        MUTED(),
                    );
                }
                ui.add_space(4.0);
                let path = finding.path.display().to_string();
                let hover = match &age_text {
                    Some(age) => format!("{path}\n{} · {age}", finding.rule_id),
                    None => format!("{path}\n{}", finding.rule_id),
                };
                let path_resp = ui
                    .add(
                        egui::Label::new(
                            RichText::new(&path)
                                .monospace()
                                .size(type_scale::mono())
                                .color(MUTED()),
                        )
                        .truncate()
                        .sense(Sense::click()),
                    )
                    .on_hover_text(hover);
                path_resp.context_menu(|ui| {
                    if !finding.report_only
                        && ui
                            .button(
                                RichText::new(t("Delete permanently…"))
                                    .color(crate::theme::DANGER()),
                            )
                            .clicked()
                    {
                        *delete_now = Some(vec![finding.clone()]);
                        ui.close_menu();
                    }
                    if ui.button(t("Show in Finder")).clicked() {
                        *reveal = Some(finding.path.clone());
                        ui.close_menu();
                    }
                });
            },
        );
        if jump.target == Some(index) {
            jump.show(ui, row_result.response.rect);
        }
    }
}

fn visible_rows(
    rows: egui::Rect,
    clip: egui::Rect,
    stride: f32,
    count: usize,
) -> std::ops::Range<usize> {
    if !rows.intersects(clip) {
        return 0..0;
    }
    let start = ((clip.top() - rows.top()).max(0.0) / stride).floor() as usize;
    let end = ((clip.bottom() - rows.top()).max(0.0) / stride).ceil() as usize;
    start.min(count)..end.min(count)
}

/// Readable name of a rule-pack category, shared with the rules window.
pub(crate) fn cat_title(cat: &str) -> String {
    match cat {
        "caches" | "cache" => "Caches".into(),
        "logs" | "app-logs" => "Logs".into(),
        "temp" => "Temp files".into(),
        "leftovers" => "Leftovers".into(),
        "dev" => "Developer".into(),
        "ai-agents" => "AI agents & assistants".into(),
        "cloud-devops" => "Cloud & DevOps".into(),
        "creative-cad" => "Creative, 3D & CAD".into(),
        "messengers" => "Messengers & meetings".into(),
        "electron-cef" => "Desktop web-app caches".into(),
        "mobile-embedded" => "Mobile & embedded SDKs".into(),
        "data-science" => "Data science & notebooks".into(),
        "testing-ci" => "Testing, browsers & CI".into(),
        "security-network" => "VPN, network & security".into(),
        "sandbox-containers" => "Sandboxed app caches".into(),
        "webview-cef" => "WebView2, Tauri & CEF caches".into(),
        "editors-ides" => "IDEs, editors & language servers".into(),
        "build-toolchains" => "Compilers, SDKs & build caches".into(),
        "devops-infra" => "Containers, Kubernetes & IaC".into(),
        "databases-bi" => "Database clients, BI & ETL".into(),
        "audio-video-daw" => "Audio, video, DAW & broadcast".into(),
        "gaming-emulators" => "Game launchers, shaders & emulators".into(),
        "science-gis-eda" => "Scientific, GIS & EDA tools".into(),
        "productivity-office" => "Office, notes, PDF & finance".into(),
        "package-cache" => "Package caches".into(),
        "browser-cache" => "Browser caches".into(),
        "app-cache" => "App caches".into(),
        "media-cache" => "Media caches".into(),
        "ml-cache" => "ML caches".into(),
        "ml-models" => "ML models".into(),
        "vm-cache" => "VM caches".into(),
        "vm-disk" => "VM disks".into(),
        "game-cache" => "Game caches".into(),
        "games-downloads" | "game-downloads" => "Game downloads".into(),
        "shader-cache" => "Shader caches".into(),
        "wine-cache" => "Wine caches".into(),
        "databases" => "Databases".into(),
        "app-data" => "App data".into(),
        "system" => "System".into(),
        "report" => "Report only".into(),
        "media-library" => "Media libraries".into(),
        "sample-library" => "Sample libraries".into(),
        "browser-privacy" => "Browser history and cookies".into(),
        "community-sources" => "Popular apps".into(),
        "node-projects" => "Node.js projects".into(),
        "dotnet-projects" => ".NET projects".into(),
        "language-projects" => "Other language projects".into(),
        "misc" => "Miscellaneous".into(),
        other => {
            let mut s = other.replace('-', " ");
            if let Some(c) = s.get_mut(0..1) {
                c.make_ascii_uppercase();
            }
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;

    fn finding_with_risk(
        category: &str,
        risk: &str,
        bytes: u64,
        report_only: bool,
        index: usize,
    ) -> Finding {
        Finding {
            rule_id: "benchmark-rule".into(),
            category: category.into(),
            risk: risk.into(),
            path: format!("/tmp/junk-panel/{index}/cache.bin").into(),
            bytes,
            is_dir: false,
            report_only,
            root: None,
            min_age_days: 0,
            modified_unix: None,
        }
    }

    #[test]
    fn lanes_and_inside_totals_are_reused_until_the_report_or_selection_changes() {
        let mut state = JunkPanelState::default();
        state.set_report(report(vec![
            finding("caches", 10, false, 1),
            finding("caches", 20, false, 2),
        ]));
        let safe = Some(JunkGroup::Safe);
        let dir = Path::new("/tmp/junk-panel");
        let first = state.lane_rows(safe);
        assert_eq!((first[0].count, first[0].selected), (2, 2));
        assert!(Arc::ptr_eq(&first, &state.lane_rows(safe)));
        assert_eq!(state.found_inside(dir), (30, 0));

        state.set_category_selected(JunkGroup::Safe, "caches", false);
        assert_eq!(state.lane_rows(safe)[0].selected, 0);
        state.clear_selection();
        state.set_group_selected(JunkGroup::Safe, true);
        assert_eq!(state.lane_rows(safe)[0].selected, 2);

        state.remove_paths(&["/tmp/junk-panel/1".into()]);
        assert_eq!(state.lane_rows(safe)[0].bytes, 20);
        assert_eq!(state.found_inside(dir), (20, 0));
        assert_eq!(state.found_inside(Path::new("/elsewhere")), (0, 0));

        state.set_report(report(vec![finding("caches", 5, false, 3)]));
        assert_eq!(state.lane_rows(safe)[0].bytes, 5);
        assert_eq!(state.found_inside(dir), (5, 0));
    }

    #[test]
    fn found_inside_counts_each_path_once_and_skips_listed_only_and_outside() {
        let at = |path: &str, risk: &str, bytes: u64, report_only: bool| Finding {
            path: path.into(),
            ..finding_with_risk("caches", risk, bytes, report_only, 0)
        };
        let findings = vec![
            at("/u/Library/Caches", "low", 100, false),
            // Nested in a counted finding: already part of its 100 bytes.
            at("/u/Library/Caches/app", "low", 40, false),
            at("/u/Library/Developer/Docker", "medium", 30, false),
            at("/u/Library/Mail", "low", 7, true),
            at("/u/Library", "low", 999, false),
            at("/u/Downloads/a.dmg", "high", 50, false),
            // A sibling whose name only starts like the folder.
            at("/u/LibraryOld/x", "low", 5, false),
        ];
        let dir = std::path::Path::new("/u/Library");
        assert_eq!(found_inside(&findings, dir), (100, 30));
        assert_eq!(
            found_inside(&findings, std::path::Path::new("/u")),
            (999 + 5, 50)
        );
        assert_eq!(
            found_inside(&findings, std::path::Path::new("/elsewhere")),
            (0, 0)
        );
    }

    fn finding(category: &str, bytes: u64, report_only: bool, index: usize) -> Finding {
        finding_with_risk(category, "low", bytes, report_only, index)
    }

    fn report(findings: Vec<Finding>) -> ScanReport {
        ScanReport {
            total_bytes: findings
                .iter()
                .map(|f| f.bytes)
                .fold(0, u64::saturating_add),
            findings,
            rules_matched: 1,
            rules_scanned: 1,
            skipped_roots: Vec::new(),
        }
    }

    fn draw_test_groups(
        ctx: &egui::Context,
        state: &mut JunkPanelState,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("junk_test_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut reveal = None;
                        let mut delete_now = None;
                        draw_group_card(ui, state, JunkGroup::Safe, &mut reveal, &mut delete_now);
                        draw_group_card(ui, state, JunkGroup::Review, &mut reveal, &mut delete_now);
                        black_box((reveal, delete_now));
                    });
            });
        })
    }

    #[test]
    fn safe_findings_are_preselected_while_medium_high_and_report_only_stay_unselected() {
        let mut state = JunkPanelState::default();
        state.set_report(report(vec![
            finding_with_risk("cache", "low", 40, false, 0),
            finding_with_risk("cache", "safe", 20, false, 1),
            finding_with_risk("cache", "medium", 80, false, 2),
            finding_with_risk("dev", "high", 100, false, 3),
            finding_with_risk("cache", "low", 9_000, true, 4),
        ]));

        // Only items 0 and 1 (low/safe, !report_only) are auto-selected.
        assert_eq!(state.selected_count(), 2);
        assert_eq!(state.selected_bytes(), 60);
        assert_eq!(state.group_stats(JunkGroup::Safe), (2, 60, 2, 60));
        assert_eq!(state.group_stats(JunkGroup::Review), (2, 180, 0, 0));

        // Same category string splits cleanly by group and excludes report_only.
        let r = state.report.as_ref().unwrap();
        assert_eq!(r.safe_categories.len(), 1);
        assert_eq!(r.safe_categories[0].indices, vec![0, 1]);
        assert_eq!(r.review_categories.len(), 2);
        assert_eq!(r.report_only_count, 1);
    }

    #[test]
    fn remove_paths_prunes_deleted_findings_in_place_and_preserves_manual_choices() {
        let mut state = JunkPanelState::default();
        state.set_report(report(vec![
            finding_with_risk("cache", "low", 40, false, 0),
            finding_with_risk("cache", "low", 20, false, 1),
            finding_with_risk("dev", "medium", 50, false, 2),
        ]));
        // Manually uncheck item 0, keep item 1 selected, and check item 2.
        state.exclude_paths(&["/tmp/junk-panel/0".into()]);
        state.set_group_selected(JunkGroup::Review, true);
        assert_eq!(state.selected_count(), 2);
        assert_eq!(state.selected_bytes(), 70);

        // Removing item 1 drops it without re-selecting manually unchecked item 0.
        state.remove_paths(&["/tmp/junk-panel/1".into()]);
        assert_eq!(state.report().unwrap().findings.len(), 2);
        assert_eq!(state.selected_count(), 1);
        assert_eq!(state.selected_bytes(), 50);
        assert_eq!(
            state.selected_findings()[0].path,
            std::path::Path::new("/tmp/junk-panel/2/cache.bin")
        );
    }

    #[test]
    fn selection_saturation_can_be_reversed_and_new_reports_replace_cache() {
        let mut state = JunkPanelState::default();
        state.set_report(report(vec![
            finding("cache", u64::MAX, false, 0),
            finding("temp", 7, false, 1),
        ]));
        assert_eq!(state.selected_bytes(), u64::MAX);
        state.exclude_paths(&["/tmp/junk-panel/0".into()]);
        assert_eq!(state.selected_bytes(), 7);
        state.set_report(report(vec![finding("report", 100, true, 2)]));
        assert_eq!(state.selected_bytes(), 0);
        assert!(state.selected_findings().is_empty());
        assert!(state.expanded_cat.is_none());
        assert_eq!(state.report.as_ref().unwrap().report_only_count, 1);
        state.set_report(report(vec![]));
        assert!(!state.has_cleanable_items());
        state.open_and_scan();
        assert!(state.loading);
        assert_eq!(state.selected_count(), 0);
    }

    #[test]
    fn visible_rows_include_partial_rows_and_clamp_to_content() {
        let rows = egui::Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(200.0, 100.0));
        let clip =
            |top, bottom| egui::Rect::from_min_max(egui::pos2(0.0, top), egui::pos2(200.0, bottom));
        assert_eq!(visible_rows(rows, clip(90.0, 119.0), 20.0, 5), 0..1);
        assert_eq!(visible_rows(rows, clip(121.0, 161.0), 20.0, 5), 1..4);
        assert_eq!(visible_rows(rows, clip(181.0, 230.0), 20.0, 5), 4..5);
        assert_eq!(visible_rows(rows, clip(0.0, 90.0), 20.0, 5), 0..0);
        assert_eq!(visible_rows(rows, clip(210.0, 300.0), 20.0, 5), 0..0);
        assert_eq!(visible_rows(rows, clip(90.0, 230.0), 20.0, 0), 0..0);
    }

    fn path_texts(output: &egui::FullOutput) -> Vec<&egui::epaint::TextShape> {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("/tmp/junk-panel/") => {
                    Some(text)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn large_panel_scrolls_to_last_finding_and_keeps_row_selection() {
        let _ui = crate::app::UI_GLOBALS_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut state = JunkPanelState::default();
        state.set_report(report(
            (0..2_000)
                .map(|index| finding("cache", 4_096, false, index))
                .collect(),
        ));
        state.clear_selection();
        state.safe_open = true;
        state.expanded_cat = Some((JunkGroup::Safe, "cache".into()));

        let ctx = egui::Context::default();
        let first = draw_test_groups(&ctx, &mut state, Vec::new());
        let texts = path_texts(&first);
        assert!(!texts.is_empty());
        assert!(texts.len() < 40, "only viewport rows should be painted");
        assert!(
            texts.last().unwrap().pos.y > 640.0,
            "rows should fill the viewport height without a bottom gap, got last y={}",
            texts.last().unwrap().pos.y
        );
        assert_eq!(texts[0].galley.text(), "/tmp/junk-panel/0/cache.bin");
        let first_row_y = texts[0].pos.y + texts[0].galley.size().y / 2.0;
        let checkbox_x = first
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(r)
                    if r.rect.width() > 8.0
                        && r.rect.width() < 30.0
                        && (r.rect.center().y - first_row_y).abs() < 4.0 =>
                {
                    Some(r.rect.center().x)
                }
                _ => None,
            })
            .next()
            .expect("checkbox rect of the first row");
        let checkbox = egui::pos2(checkbox_x, first_row_y);
        draw_test_groups(
            &ctx,
            &mut state,
            vec![
                egui::Event::PointerMoved(checkbox),
                egui::Event::PointerButton {
                    pos: checkbox,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        draw_test_groups(
            &ctx,
            &mut state,
            vec![egui::Event::PointerButton {
                pos: checkbox,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(state.selection.contains(0));
        assert_eq!(state.selection.count, 1);

        draw_test_groups(
            &ctx,
            &mut state,
            vec![
                egui::Event::PointerMoved(egui::pos2(400.0, 300.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -100_000.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let mut last = draw_test_groups(&ctx, &mut state, Vec::new());
        for _ in 0..30 {
            if path_texts(&last)
                .iter()
                .any(|text| text.galley.text() == "/tmp/junk-panel/1999/cache.bin")
            {
                break;
            }
            last = draw_test_groups(&ctx, &mut state, Vec::new());
        }
        let texts = path_texts(&last);
        assert!(texts.len() < 40);
        assert!(texts
            .iter()
            .any(|text| text.galley.text() == "/tmp/junk-panel/1999/cache.bin"));
        assert!(state.selection.contains(0));
        assert_eq!(state.selected_bytes(), 4_096);
        let final_row = texts
            .iter()
            .find(|text| text.galley.text() == "/tmp/junk-panel/1999/cache.bin")
            .unwrap();
        let checkbox = egui::pos2(
            checkbox_x,
            final_row.pos.y + final_row.galley.size().y / 2.0,
        );
        draw_test_groups(
            &ctx,
            &mut state,
            vec![
                egui::Event::PointerMoved(checkbox),
                egui::Event::PointerButton {
                    pos: checkbox,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        draw_test_groups(
            &ctx,
            &mut state,
            vec![egui::Event::PointerButton {
                pos: checkbox,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(state.selection.contains(1_999));
        assert_eq!(state.selection.count, 2);
    }

    #[test]
    fn selection_version_tracks_report_and_selection_updates() {
        let mut state = JunkPanelState::default();
        let v0 = state.selection_version();
        state.set_report(ScanReport {
            findings: vec![Finding {
                rule_id: "r1".into(),
                category: "Caches".into(),
                risk: "low".into(),
                path: PathBuf::from("/tmp/c1"),
                bytes: 500,
                is_dir: true,
                report_only: false,
                root: None,
                min_age_days: 0,
                modified_unix: None,
            }],
            total_bytes: 500,
            rules_matched: 1,
            rules_scanned: 1,
            skipped_roots: Vec::new(),
        });
        let v1 = state.selection_version();
        assert_ne!(v1, v0);

        state.clear_selection();
        let v2 = state.selection_version();
        assert_ne!(v2, v1);

        state.clear_selection();
        assert_eq!(state.selection_version(), v2);

        state.remove_paths(&[PathBuf::from("/tmp/c1")]);
        assert_ne!(state.selection_version(), v2);
    }

    #[test]
    fn finding_rows_sort_by_size_path_age_and_selected() {
        let mut f0 = finding("dev", 100, false, 0);
        f0.path = PathBuf::from("/proj/Zeta/target");
        f0.modified_unix = Some(300);

        let mut f1 = finding("dev", 300, false, 1);
        f1.path = PathBuf::from("/proj/alpha/target");
        f1.modified_unix = Some(100);

        let mut f2 = finding("dev", 200, false, 2);
        f2.path = PathBuf::from("/proj/Beta/target");
        f2.modified_unix = None;

        let mut f3 = finding("dev", 50, false, 3);
        f3.path = PathBuf::from("/proj/gamma/target");
        f3.modified_unix = Some(200);

        let mut state = JunkPanelState::default();
        state.set_report(report(vec![f0, f1, f2, f3]));
        state.clear_selection();
        // Check Zeta (index 0, 100 B) and gamma (index 3, 50 B).
        let report_ref = state.report.as_ref().unwrap();
        state.selection.set(0, &report_ref.scan.findings[0], true);
        state.selection.set(3, &report_ref.scan.findings[3], true);

        let paths_for = |state: &mut JunkPanelState, key: FindingSortKey, dir: SortDir| {
            let r = state.report.as_ref().unwrap();
            let cat = &r.safe_categories[0];
            let indices = sorted_cat_indices(
                &mut state.sorted_cache,
                state.report_version,
                JunkGroup::Safe,
                cat,
                &r.scan.findings,
                &state.selection,
                key,
                dir,
            );
            indices
                .iter()
                .map(|&i| r.scan.findings[i].path.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            paths_for(&mut state, FindingSortKey::Size, SortDir::Desc),
            vec![
                "/proj/alpha/target",
                "/proj/Beta/target",
                "/proj/Zeta/target",
                "/proj/gamma/target",
            ]
        );
        assert_eq!(
            paths_for(&mut state, FindingSortKey::Size, SortDir::Asc),
            vec![
                "/proj/gamma/target",
                "/proj/Zeta/target",
                "/proj/Beta/target",
                "/proj/alpha/target",
            ]
        );
        assert_eq!(
            paths_for(&mut state, FindingSortKey::Path, SortDir::Asc),
            vec![
                "/proj/alpha/target",
                "/proj/Beta/target",
                "/proj/gamma/target",
                "/proj/Zeta/target",
            ]
        );
        assert_eq!(
            paths_for(&mut state, FindingSortKey::Path, SortDir::Desc),
            vec![
                "/proj/Zeta/target",
                "/proj/gamma/target",
                "/proj/Beta/target",
                "/proj/alpha/target",
            ]
        );
        // Age Desc = oldest (smallest timestamp) first; None stays last.
        assert_eq!(
            paths_for(&mut state, FindingSortKey::Age, SortDir::Desc),
            vec![
                "/proj/alpha/target",
                "/proj/gamma/target",
                "/proj/Zeta/target",
                "/proj/Beta/target",
            ]
        );
        // Age Asc = newest (largest timestamp) first; None stays last.
        assert_eq!(
            paths_for(&mut state, FindingSortKey::Age, SortDir::Asc),
            vec![
                "/proj/Zeta/target",
                "/proj/gamma/target",
                "/proj/alpha/target",
                "/proj/Beta/target",
            ]
        );
        // Selected Desc = checked first (Zeta 100B, gamma 50B), then unchecked by size desc.
        assert_eq!(
            paths_for(&mut state, FindingSortKey::Selected, SortDir::Desc),
            vec![
                "/proj/Zeta/target",
                "/proj/gamma/target",
                "/proj/alpha/target",
                "/proj/Beta/target",
            ]
        );
        assert_eq!(
            paths_for(&mut state, FindingSortKey::Selected, SortDir::Asc),
            vec![
                "/proj/alpha/target",
                "/proj/Beta/target",
                "/proj/Zeta/target",
                "/proj/gamma/target",
            ]
        );

        // Selecting Beta (index 2, 200B) invalidates Selected cache via selection_version.
        let report_ref = state.report.as_ref().unwrap();
        state.selection.set(2, &report_ref.scan.findings[2], true);
        assert_eq!(
            paths_for(&mut state, FindingSortKey::Selected, SortDir::Desc),
            vec![
                "/proj/Beta/target",
                "/proj/Zeta/target",
                "/proj/gamma/target",
                "/proj/alpha/target",
            ]
        );
    }

    #[test]
    fn nested_findings_in_same_group_are_not_double_counted() {
        let mut parent = finding("cache", 100, false, 0);
        parent.path = PathBuf::from("/tmp/cache");
        parent.is_dir = true;

        let mut child = finding("cache", 60, false, 1);
        child.path = PathBuf::from("/tmp/cache/sub/a.bin");
        child.is_dir = false;

        let mut state = JunkPanelState::default();
        state.set_report(report(vec![parent, child]));
        assert_eq!(state.selected_bytes(), 100);
        assert_eq!(state.group_stats(JunkGroup::Safe), (1, 100, 1, 100));
    }

    #[test]
    fn finding_rows_align_size_and_path_columns() {
        let _ui = crate::app::UI_GLOBALS_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let sizes = [309_u64, 52_664, 178_995, 3_082_813, 1_060_000];
        let ages = [Some(100), Some(500_000), None, Some(10_000), Some(1)];
        let findings: Vec<_> = sizes
            .iter()
            .zip(ages)
            .enumerate()
            .map(|(i, (&bytes, modified_unix))| {
                let mut f = finding("cache", bytes, false, i);
                f.modified_unix = modified_unix;
                f
            })
            .collect();

        let mut state = JunkPanelState::default();
        state.set_report(report(findings));
        state.safe_open = true;
        state.expanded_cat = Some((JunkGroup::Safe, "cache".into()));

        let ctx = egui::Context::default();
        let out_size = draw_test_groups(&ctx, &mut state, Vec::new());
        let paths = path_texts(&out_size);
        assert_eq!(paths.len(), 5);
        let path_x = paths[0].pos.x;
        for p in &paths {
            assert!(
                (p.pos.x - path_x).abs() < 0.01,
                "expected aligned path x={path_x}, got {}",
                p.pos.x
            );
        }

        let size_rights: Vec<f32> = out_size
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => {
                    let s = text.galley.text();
                    let min_row_y = paths[0].pos.y - 4.0;
                    if text.pos.y >= min_row_y
                        && (s.ends_with(" B")
                            || s.ends_with(" KiB")
                            || s.ends_with(" MiB")
                            || s.ends_with(" GiB"))
                    {
                        Some(text.pos.x + text.galley.size().x)
                    } else {
                        None
                    }
                }
                _ => None,
            })
            .collect();
        assert_eq!(size_rights.len(), 5);
        let right0 = size_rights[0];
        for &r in &size_rights {
            assert!(
                (r - right0).abs() < 0.5,
                "expected right-aligned size edge {right0}, got {r}"
            );
        }

        state.sort_key = FindingSortKey::Age;
        let out_age = draw_test_groups(&ctx, &mut state, Vec::new());
        let age_paths = path_texts(&out_age);
        assert_eq!(age_paths.len(), 5);
        let age_path_x = age_paths[0].pos.x;
        for p in &age_paths {
            assert!(
                (p.pos.x - age_path_x).abs() < 0.01,
                "expected aligned path x={age_path_x} in Age mode, got {}",
                p.pos.x
            );
        }
    }
}
