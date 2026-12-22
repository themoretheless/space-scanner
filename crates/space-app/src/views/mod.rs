mod cascade;
mod radial;
mod sunburst;
pub(crate) use sunburst::push_segment_mesh;
mod treemap;

use crate::i18n::t;
use std::borrow::Cow;
use std::hash::{Hash, Hasher};

use std::sync::Arc;

use egui::epaint::Mesh;
use egui::{Pos2, RichText, Ui};
use space_core::{NodeId, SizeMode, SpaceTree};

use crate::theme::{DANGER, MUTED};

use sunburst::ArcHit;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Radial,
    Container,
    Sunburst,
    Cascade,
}

impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Radial => "Circles",
            Self::Container => "Rectangles",
            Self::Sunburst => "Rings",
            Self::Cascade => "Bands",
        }
    }

    pub fn click_hint(self) -> &'static str {
        match self {
            Self::Sunburst => {
                "Click selects · double-click opens · ↑ parent · ⌘-click adds to review"
            }
            Self::Container => "Drag to select tiles · double-click to open",
            Self::Radial | Self::Cascade => {
                "Click selects · double-click opens · ↑ parent · ⌘-click adds to review"
            }
        }
    }

    pub const ALL: [ViewMode; 4] = [Self::Sunburst, Self::Container, Self::Radial, Self::Cascade];
}

/// Serialize view mode for settings.
impl serde::Serialize for ViewMode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match self {
            Self::Radial => "radial",
            Self::Container => "container",
            Self::Sunburst => "sunburst",
            Self::Cascade => "cascade",
        })
    }
}

impl<'de> serde::Deserialize<'de> for ViewMode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = <String as serde::Deserialize>::deserialize(deserializer)?;
        Ok(match s.as_str() {
            "radial" => Self::Radial,
            "container" => Self::Container,
            "cascade" => Self::Cascade,
            _ => Self::Sunburst,
        })
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ViewFilter {
    pub query: String,
    pub exclude: String,
    pub inverted: bool,
    #[serde(skip)]
    exclude_regex: Option<Arc<regex_automata::meta::Regex>>,
    #[serde(skip)]
    exclude_lower: String,
    #[serde(skip)]
    exclude_src: String,
    pub ext: Option<String>,
    pub exts: Vec<String>,
    pub only_dirs: bool,
    pub only_files: bool,
    pub min_size: u64,
    pub max_size: Option<u64>,
    pub use_regex: bool,
    #[serde(skip)]
    pub regex_invalid: bool,
    #[serde(skip)]
    query_lower: String,
    #[serde(skip)]
    query_lower_src: String,
    #[serde(skip)]
    compiled_regex: Option<Arc<regex_automata::meta::Regex>>,
}

impl ViewFilter {
    pub fn rebuild_regex(&mut self) {
        self.query_lower = self.query.to_lowercase();
        self.query_lower_src.clone_from(&self.query);
        self.exclude_lower = self.exclude.to_lowercase();
        self.exclude_src.clone_from(&self.exclude);
        let compile = |pattern: &str| {
            if !self.use_regex || pattern.is_empty() {
                return None;
            }
            let cfg = regex_automata::util::syntax::Config::new().case_insensitive(true);
            regex_automata::meta::Builder::new()
                .syntax(cfg)
                .build(pattern)
                .ok()
                .map(Arc::new)
        };
        self.compiled_regex = compile(&self.query);
        self.exclude_regex = compile(&self.exclude);
        self.regex_invalid = !self.patterns_ready();
    }

    fn patterns_ready(&self) -> bool {
        !self.use_regex
            || ((self.query.is_empty()
                || (self.query == self.query_lower_src && self.compiled_regex.is_some()))
                && (self.exclude.is_empty()
                    || (self.exclude == self.exclude_src && self.exclude_regex.is_some())))
    }

    fn contains_text(name: &str, query: &str, src: &str, lower: &str) -> bool {
        if name.is_ascii() && query.is_ascii() {
            return name
                .as_bytes()
                .windows(query.len())
                .any(|part| part.eq_ignore_ascii_case(query.as_bytes()));
        }
        let q: Cow<'_, str> = if query == src {
            Cow::Borrowed(lower)
        } else {
            Cow::Owned(query.to_lowercase())
        };
        name.to_lowercase().contains(q.as_ref())
    }

    pub fn matches_node(&self, node: &space_core::Node, mode: SizeMode) -> bool {
        !(self.only_files && node.synthetic)
            && self.matches(&node.name, node.is_dir, node.size(mode))
    }

    pub fn matches(&self, name: &str, is_dir: bool, size: u64) -> bool {
        // Invalid filters must stay empty in both directions.
        if !self.patterns_ready()
            || self.only_files && self.only_dirs
            || self.max_size.is_some_and(|max| max < self.min_size)
        {
            return false;
        }
        self.matches_conditions(name, is_dir, size) != self.inverted
    }

    fn matches_conditions(&self, name: &str, is_dir: bool, size: u64) -> bool {
        if !self.exclude.is_empty() {
            let excluded = if self.use_regex {
                self.exclude_regex
                    .as_ref()
                    .is_some_and(|re| re.is_match(name))
            } else {
                Self::contains_text(name, &self.exclude, &self.exclude_src, &self.exclude_lower)
            };
            if excluded {
                return false;
            }
        }
        if (self.only_dirs && !is_dir) || (self.only_files && is_dir) {
            return false;
        }
        if size < self.min_size {
            return false;
        }
        if let Some(max) = self.max_size {
            if size > max {
                return false;
            }
        }
        if self.ext.is_some() || !self.exts.is_empty() {
            if is_dir {
                return true;
            }
            let e = std::path::Path::new(name)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let matched = self
                .ext
                .as_deref()
                .is_some_and(|x| e.eq_ignore_ascii_case(x))
                || self.exts.iter().any(|x| e.eq_ignore_ascii_case(x));
            if !matched {
                return false;
            }
        }
        if !self.query.is_empty() {
            if self.use_regex {
                return !self.regex_invalid
                    && self
                        .compiled_regex
                        .as_ref()
                        .is_some_and(|re| re.is_match(name));
            }
            return Self::contains_text(
                name,
                &self.query,
                &self.query_lower_src,
                &self.query_lower,
            );
        }
        true
    }

    pub fn is_active(&self) -> bool {
        !self.query.is_empty()
            || self.inverted
            || !self.exclude.is_empty()
            || self.ext.is_some()
            || !self.exts.is_empty()
            || self.only_dirs
            || self.only_files
            || self.min_size > 0
            || self.max_size.is_some()
            || self.use_regex
    }

    pub fn active_count(&self) -> usize {
        let mut n = 0;
        if self.inverted {
            n += 1;
        }
        if !self.exclude.is_empty() {
            n += 1;
        }
        if !self.query.is_empty() {
            n += 1;
        }
        if self.ext.is_some() {
            n += 1;
        }
        n += self.exts.len();
        if self.only_dirs || self.only_files {
            n += 1;
        }
        if self.min_size > 0 {
            n += 1;
        }
        if self.max_size.is_some() {
            n += 1;
        }
        if self.use_regex {
            n += 1;
        }
        n
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn hash64(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.query.hash(&mut h);
        self.exclude.hash(&mut h);
        self.inverted.hash(&mut h);
        self.ext.hash(&mut h);
        self.exts.hash(&mut h);
        self.only_dirs.hash(&mut h);
        self.only_files.hash(&mut h);
        self.min_size.hash(&mut h);
        self.max_size.hash(&mut h);
        self.use_regex.hash(&mut h);
        self.regex_invalid.hash(&mut h);
        h.finish()
    }
}

pub fn quantize_px(px: f32) -> u16 {
    (px.clamp(0.0, u16::MAX as f32).round() as u16) & !1
}

pub fn quantize_pos(px: f32) -> i16 {
    (px.clamp(i16::MIN as f32, i16::MAX as f32).round() as i16) & !1
}

pub(crate) fn theme_bits() -> u64 {
    ((crate::theme::type_scale::body() as u64) << 8)
        | ((crate::theme::ChartPalette::active() as u64) << 4)
        | ((crate::theme::skin() as u64) << 1)
        | u64::from(crate::theme::high_contrast())
}

pub fn truncate(s: &str, max: usize) -> Cow<'_, str> {
    if max == 0 {
        return Cow::Borrowed("");
    }
    if s.len() <= max {
        return Cow::Borrowed(s);
    }
    let keep = max.saturating_sub(1);
    let mut cut_byte = None;
    for (count, (byte_idx, _)) in s.char_indices().enumerate() {
        if count == keep {
            cut_byte = Some(byte_idx);
        } else if count >= max {
            let cut = cut_byte.unwrap_or(0);
            return Cow::Owned(format!("{}…", &s[..cut]));
        }
    }
    Cow::Borrowed(s)
}

pub struct ViewAction {
    pub navigate: Option<NodeId>,
    pub select: Option<NodeId>,
    pub toggle_select: Option<NodeId>,
    pub select_many: Option<Vec<NodeId>>,
    pub hover: Option<NodeId>,
    pub toggle_review: Option<NodeId>,
    pub delete_permanent: Option<NodeId>,
    pub filter_ext: Option<String>,
    pub reveal: Option<NodeId>,
    pub quick_look: Option<NodeId>,
    pub open_terminal: Option<NodeId>,
    pub clear_filter: bool,
}

pub(crate) fn display_target(tree: &SpaceTree, id: NodeId) -> String {
    let n = tree.node(id);
    let target = if n.synthetic {
        n.parent.unwrap_or(tree.root)
    } else {
        id
    };
    tree.fs_path(target).display().to_string()
}

pub(crate) fn describe_node(
    response: &egui::Response,
    tree: &SpaceTree,
    id: NodeId,
    mode: SizeMode,
    selected: bool,
) {
    response.ctx.accesskit_node_builder(response.id, |node| {
        describe_accessible(node, tree, id, mode, selected)
    });
}
fn describe_accessible(
    node: &mut egui::accesskit::Node,
    tree: &SpaceTree,
    id: NodeId,
    mode: SizeMode,
    selected: bool,
) {
    let n = tree.node(id);
    let path = display_target(tree, id);
    let location = if n.synthetic {
        format!("{} · {}", t("Containing folder"), path)
    } else {
        path
    };
    node.set_description(format!(
        "{} · {}",
        location,
        crate::i18n::bytes(n.size(mode))
    ));
    node.set_selected(selected);
}

pub(crate) fn hover_path(ui: &mut Ui, tree: &SpaceTree, id: NodeId) {
    let n = tree.node(id);
    ui.set_max_width(ui.available_width().clamp(120., 440.));
    if n.synthetic {
        ui.label(t("Containing folder"));
    }
    ui.add(egui::Label::new(RichText::new(display_target(tree, id)).monospace()).wrap());
}

/// The checkbox signifies a direct review item, while an outline denotes
/// selection. Tiny items expose both states through the shared tooltip.
fn queue_badge(painter: &egui::Painter, center: Pos2) {
    let rect = egui::Rect::from_center_size(center, egui::Vec2::splat(14.));
    painter.rect_filled(rect.expand(1.5), 5., crate::theme::PANEL());
    crate::widgets::paint_checkbox(painter, rect, crate::widgets::CheckVisual::Checked, false);
}

/// Same hover card in every map view so gestures stay discoverable.
pub fn node_hover_ui(ui: &mut Ui, ctx: &DrawCtx<'_>, id: NodeId, single_open: bool) {
    let (tree, focus, mode) = (ctx.tree, ctx.focus, ctx.mode);
    let n = tree.node(id);
    ui.label(RichText::new(crate::i18n::node_label(n).as_ref()).strong());
    hover_path(ui, tree, id);
    if ctx.selected == Some(id) || ctx.selected_set.contains(&id) {
        ui.label(t("Selected"));
    }
    if ctx.review.contains(&id) {
        ui.label(t("In basket"));
    }
    if n.permission_denied {
        ui.label(t("Access denied"));
    }
    let kind = t(if n.is_dir { "Folder" } else { "File" });
    let mut line = format!("{kind} · {}", crate::i18n::bytes(n.size(mode)));
    if n.is_dir && n.file_count > 0 {
        line.push_str(&format!(" · {}", crate::tr!("{} items", n.file_count)));
    }
    if let Some(parent) = n.parent {
        let ps = tree.node(parent).size(mode).max(1) as f32;
        let pct = n.size(mode) as f32 / ps * 100.0;
        line.push_str(&crate::tr!(" · {}% of parent", format!("{pct:.0}")));
    }
    if n.mtime_unix > 0 {
        line.push_str(&format!(" · {}", crate::i18n::date_ymd(n.mtime_unix)));
    }
    ui.label(line);
    let hint = if n.synthetic {
        "Grouped leftovers · click to select · right-click to filter by type"
    } else if n.is_dir && id == focus {
        "Click to select · ↑ to go up · ⌘-click adds to review"
    } else if n.is_dir && single_open {
        "Click opens folders · ⌘-click adds to review"
    } else if n.is_dir {
        "Click to select · double-click to open · ⌘-click adds to review"
    } else {
        "Click to select · double-click Finder · ⌘-click Trash queue"
    };
    ui.label(
        RichText::new(t(hint))
            .size(crate::theme::type_scale::caption())
            .color(MUTED()),
    );
}

pub fn click_map_node(
    tree: &SpaceTree,
    id: NodeId,
    focus: NodeId,
    cmd: bool,
    shift: bool,
    action: &mut ViewAction,
) {
    let n = tree.node(id);
    if cmd && tree.can_review_node(n) {
        action.toggle_review = Some(id);
        action.select = Some(id);
        return;
    }
    if shift && !n.synthetic {
        action.toggle_select = Some(id);
        return;
    }
    let _ = focus;
    action.select = Some(id);
}

pub fn double_click_map_node(tree: &SpaceTree, id: NodeId, action: &mut ViewAction) {
    if tree.node(id).synthetic {
        action.select = Some(id);
    } else if tree.node(id).is_dir {
        action.navigate = Some(id);
    } else {
        action.reveal = Some(id);
    }
}

pub fn node_context_menu(
    resp: &egui::Response,
    tree: &SpaceTree,
    id: NodeId,
    in_review: bool,
    action: &mut ViewAction,
) {
    resp.context_menu(|ui| {
        let n = tree.node(id);
        if n.is_dir && ui.button(t("Open on map")).clicked() {
            action.navigate = Some(id);
            ui.close_menu();
        }
        if ui.button(t("Select")).clicked() {
            action.select = Some(id);
            ui.close_menu();
        }
        if tree.can_review_node(n) {
            let label = if in_review {
                t("Remove from review")
            } else {
                t("Add to review")
            };
            if ui.button(label).clicked() {
                action.toggle_review = Some(id);
                ui.close_menu();
            }
            if ui
                .button(RichText::new(t("Delete permanently…")).color(DANGER()))
                .clicked()
            {
                action.delete_permanent = Some(id);
                ui.close_menu();
            }
        }
        if ui.button(t("Show in Finder")).clicked() {
            action.reveal = Some(id);
            ui.close_menu();
        }
        if cfg!(target_os = "macos") && !n.synthetic && ui.button(t("Quick Look")).clicked() {
            action.quick_look = Some(id);
            ui.close_menu();
        }
        if cfg!(target_os = "macos") && !n.synthetic && ui.button(t("Open in Terminal")).clicked() {
            action.open_terminal = Some(id);
            ui.close_menu();
        }
    });
}

/// Maps with one hit surface must retain the clicked node while the pointer is
/// over the popup, where the surface no longer reports a hovered node.
pub fn hovered_node_context_menu(
    resp: &egui::Response,
    tree: &SpaceTree,
    hovered: Option<NodeId>,
    review: &[NodeId],
    action: &mut ViewAction,
) {
    let target_key = resp.id.with("context_menu_target");
    if resp.secondary_clicked() {
        resp.ctx.data_mut(|data| {
            if let Some(id) = hovered {
                data.insert_temp(target_key, id);
            } else {
                data.remove::<NodeId>(target_key);
            }
        });
    } else if !resp.context_menu_opened() {
        resp.ctx.data_mut(|data| data.remove::<NodeId>(target_key));
        return;
    }
    let target = resp.ctx.data(|data| data.get_temp::<NodeId>(target_key));
    if let Some(id) = target.filter(|&id| tree.try_node(id).is_some()) {
        node_context_menu(resp, tree, id, review.contains(&id), action);
    }
}

impl ViewAction {
    pub fn none() -> Self {
        Self {
            navigate: None,
            select: None,
            toggle_select: None,
            select_many: None,
            hover: None,
            toggle_review: None,
            delete_permanent: None,
            filter_ext: None,
            reveal: None,
            quick_look: None,
            open_terminal: None,
            clear_filter: false,
        }
    }
}

/// Empty map while a filter is on: one click clears it instead of hunting the sidebar.
pub fn empty_filter_prompt(ui: &mut Ui, rect: egui::Rect, action: &mut ViewAction) {
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(t("Nothing matches this filter"))
                        .size(crate::theme::type_scale::body() + 1.)
                        .color(MUTED()),
                );
                ui.add_space(8.0);
                if ui.button(t("Clear filter")).clicked() {
                    action.clear_filter = true;
                }
            });
        });
    });
}

/// Selection, hover and the review queue are overlays, never geometry.
/// Typed options keep new render settings from colliding in a bit field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Geometry {
    Rings(usize, crate::settings::RingColor),
    Tiles(usize, crate::settings::TreemapMode),
    Circles(crate::i18n::Lang, crate::settings::ByteUnit, u32),
    Bands(usize, u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeomKey {
    tree: usize,
    pub(crate) focus: NodeId,
    mode: SizeMode,
    filter: u64,
    origin: [i16; 2],
    size: [u16; 2],
    theme: u64,
    geometry: Geometry,
}

impl GeomKey {
    fn new(ctx: &DrawCtx<'_>, rect: egui::Rect, geometry: Geometry) -> Self {
        Self {
            // The app also invalidates its cache before mutating a tree in place.
            tree: std::ptr::from_ref(ctx.tree) as usize,
            focus: ctx.focus,
            mode: ctx.mode,
            filter: ctx.filter_hash,
            origin: [quantize_pos(rect.left()), quantize_pos(rect.top())],
            size: [quantize_px(rect.width()), quantize_px(rect.height())],
            theme: theme_bits(),
            geometry,
        }
    }
}

pub struct RadialBubble {
    pub label: Option<(Pos2, Arc<egui::Galley>)>,
    pub id: NodeId,
    pub pos: Pos2,
    pub r: f32,
    pub color: egui::Color32,
}

#[derive(Clone, Copy)]
pub struct CascadeBand {
    pub id: NodeId,
    pub rect: egui::Rect,
    pub depth: usize,
    pub color: egui::Color32,
}

pub enum GeomCache {
    Sunburst {
        key: GeomKey,
        mesh: Arc<Mesh>,
        hits: Vec<ArcHit>,
        center: Pos2,
        hole: f32,
        max_r: f32,
    },
    Treemap {
        key: GeomKey,
        marquee: Option<Pos2>,
        tiles: Vec<(NodeId, egui::Rect, usize)>,
    },
    Radial {
        key: GeomKey,
        bubbles: Vec<RadialBubble>,
        center: Pos2,
        orbit_r: f32,
        center_r: f32,
    },
    Cascade {
        key: GeomKey,
        bands: Vec<CascadeBand>,
    },
}

pub struct DrawCtx<'a> {
    pub settings: &'a crate::settings::AppSettings,
    pub tree: &'a SpaceTree,
    pub focus: NodeId,
    pub selected: Option<NodeId>,
    pub selected_set: &'a indexmap::IndexSet<NodeId>,
    pub hovered: Option<NodeId>,
    pub review: &'a [NodeId],
    pub mode: SizeMode,
    pub filter: &'a ViewFilter,
    pub filter_hash: u64,
    pub sunburst_rings: u8,
    pub treemap_depth: u8,
    pub treemap_mode: crate::settings::TreemapMode,
    pub cascade_depth: u8,
    pub cascade_row_height: f32,
    pub geom: &'a mut Option<GeomCache>,
}

pub fn draw(ui: &mut Ui, view: ViewMode, ctx: &mut DrawCtx<'_>) -> ViewAction {
    match view {
        ViewMode::Radial => radial::draw(ui, ctx),
        ViewMode::Container => treemap::draw(ui, ctx),
        ViewMode::Sunburst => sunburst::draw(ui, ctx),
        ViewMode::Cascade => cascade::draw(ui, ctx),
    }
}

/// Prefer borrowed children when filter is idle (no alloc).
pub fn child_ids<'a>(ctx: &DrawCtx<'a>, id: NodeId) -> Cow<'a, [NodeId]> {
    if !ctx.filter.is_active() {
        return Cow::Borrowed(ctx.tree.children(id));
    }
    Cow::Owned(
        ctx.tree
            .children(id)
            .iter()
            .copied()
            .filter(|&cid| {
                let n = ctx.tree.node(cid);
                ctx.filter.matches_node(n, ctx.mode)
            })
            .collect(),
    )
}

#[cfg(test)]
mod click_map_tests {
    use super::*;
    use space_core::Node;

    fn dir(name: &str, parent: Option<NodeId>, children: Vec<NodeId>) -> Node {
        Node {
            name: name.into(),
            apparent_size: 10,
            allocated_size: 10,
            file_count: 1,
            is_dir: true,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 0,
            children,
            parent,
        }
    }

    fn file(name: &str, parent: NodeId) -> Node {
        Node {
            name: name.into(),
            apparent_size: 3,
            allocated_size: 3,
            file_count: 1,
            is_dir: false,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 0,
            children: Vec::new(),
            parent: Some(parent),
        }
    }

    fn sample() -> SpaceTree {
        SpaceTree {
            root_path: "/tmp".into(),
            nodes: vec![
                dir("root", None, vec![NodeId(1)]),
                dir("child", Some(NodeId(0)), vec![NodeId(2)]),
                file("a.txt", NodeId(1)),
            ],
            root: NodeId(0),
            scanned_at_unix: 0,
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
    fn geometry_keys_remain_stable_for_overlay_and_subpixel_changes() {
        let _guard = crate::app::UI_GLOBALS_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tree = sample();
        let settings = crate::settings::AppSettings::default();
        for mode in ViewMode::ALL {
            let ctx = egui::Context::default();
            let mut geom = None;
            let mut draw_frame = |width: f32, selected: Option<NodeId>, filter: ViewFilter| {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 600.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let _ = draw(
                                ui,
                                mode,
                                &mut DrawCtx {
                                    settings: &settings,
                                    tree: &tree,
                                    focus: tree.root,
                                    selected,
                                    selected_set: &selected.into_iter().collect(),
                                    hovered: selected,
                                    review: selected.as_slice(),
                                    mode: SizeMode::OnDisk,
                                    filter: &filter,
                                    filter_hash: filter.hash64(),
                                    sunburst_rings: 2,
                                    treemap_depth: 2,
                                    treemap_mode: crate::settings::TreemapMode::Squarify,
                                    cascade_depth: 5,
                                    cascade_row_height: 32.,
                                    geom: &mut geom,
                                },
                            );
                        });
                    },
                );
                match geom.as_ref().unwrap() {
                    GeomCache::Sunburst { key, .. }
                    | GeomCache::Radial { key, .. }
                    | GeomCache::Cascade { key, .. }
                    | GeomCache::Treemap { key, .. } => *key,
                }
            };
            let base = draw_frame(800., None, Default::default());
            assert_eq!(
                base,
                draw_frame(800.125, Some(NodeId(1)), Default::default()),
                "{mode:?}"
            );
            assert_ne!(base, draw_frame(860., None, Default::default()), "{mode:?}");
            assert_ne!(
                base,
                draw_frame(
                    800.,
                    None,
                    ViewFilter {
                        min_size: 2,
                        ..Default::default()
                    }
                ),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn ring_context_menu_survives_pointer_entering_popup_and_keeps_clicked_target() {
        let _ui = crate::app::UI_GLOBALS_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let tree = sample();
        let ctx = egui::Context::default();
        let mut geom = None;
        let filter = ViewFilter::default();
        let mut action = ViewAction::none();
        let mut frame = |events: Vec<egui::Event>| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        action = draw(
                            ui,
                            ViewMode::Sunburst,
                            &mut DrawCtx {
                                settings: &crate::settings::AppSettings::default(),
                                tree: &tree,
                                focus: tree.root,
                                selected: None,
                                selected_set: &Default::default(),
                                hovered: None,
                                review: &[],
                                mode: SizeMode::OnDisk,
                                filter: &filter,
                                filter_hash: filter.hash64(),
                                sunburst_rings: 2,
                                treemap_depth: 2,
                                treemap_mode: crate::settings::TreemapMode::Squarify,
                                cascade_depth: 5,
                                cascade_row_height: 32.0,
                                geom: &mut geom,
                            },
                        );
                    });
                },
            )
        };
        // The single child occupies the entire first ring.
        frame(vec![]);
        let origin = egui::pos2(520.0, 300.0);
        let button = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![
            egui::Event::PointerMoved(origin),
            button(origin, egui::PointerButton::Secondary, true),
        ]);
        frame(vec![button(origin, egui::PointerButton::Secondary, false)]);
        let output = frame(vec![]);
        let select = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "Select" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("right click opens the node menu");
        for _ in 0..3 {
            let output = frame(vec![egui::Event::PointerMoved(select)]);
            assert!(
                output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.job.text == "Select")),
                "menu must stay drawn while the pointer is over its items"
            );
        }
        frame(vec![button(select, egui::PointerButton::Primary, true)]);
        frame(vec![button(select, egui::PointerButton::Primary, false)]);
        assert_eq!(
            action.select,
            Some(NodeId(1)),
            "action uses the right-clicked node, not the node behind the menu"
        );
    }

    #[test]
    fn stable_ring_color_depends_on_name_and_not_rank() {
        use crate::settings::RingColor;
        let tree = sample();
        let folder = tree.node(NodeId(1));
        assert_eq!(
            RingColor::Automatic.override_color(folder, tree.scanned_at_unix),
            None
        );
        let color = RingColor::Folder
            .override_color(folder, tree.scanned_at_unix)
            .unwrap();
        let mut moved = folder.clone();
        moved.parent = None;
        moved.allocated_size += 1;
        assert_eq!(
            RingColor::Folder.override_color(&moved, tree.scanned_at_unix),
            Some(color)
        );
        assert_eq!(color, crate::theme::color_for(&folder.name, true));
    }

    #[test]
    fn ring_zoom_is_opt_in_and_respects_modifiers() {
        let tree = sample();
        for (zoom, mods, open) in [
            (false, egui::Modifiers::NONE, false),
            (true, egui::Modifiers::NONE, true),
            (true, egui::Modifiers::SHIFT, false),
            (true, egui::Modifiers::CTRL, false),
        ] {
            let mut action = ViewAction::none();
            sunburst::ring_click(&tree, NodeId(1), tree.root, mods, zoom, &mut action);
            assert_eq!(action.navigate, open.then_some(NodeId(1)));
            assert_eq!(action.toggle_review.is_some(), mods.ctrl);
            assert_eq!(action.toggle_select.is_some(), mods.shift);
        }
    }

    #[test]
    fn hover_path_names_the_real_file_or_rollup_parent() {
        let ctx = egui::Context::default();
        let mut tree = sample();
        for (synthetic, target) in [(false, 2), (true, 1)] {
            tree.node_mut(NodeId(2)).synthetic = synthetic;
            let expected = tree.fs_path(NodeId(target)).display().to_string();
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| hover_path(ui, &tree, NodeId(2)));
            });
            assert!(out
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==expected)));
        }
    }

    #[test]
    fn files_only_skips_folders_and_grouped_rows() {
        let mut tree = sample();
        let mut filter = ViewFilter {
            only_files: true,
            ..Default::default()
        };
        let version = filter.hash64();
        assert!(filter.is_active());
        assert_eq!(filter.active_count(), 1);
        assert!(!filter.matches_node(tree.node(NodeId(1)), SizeMode::OnDisk));
        assert!(filter.matches_node(tree.node(NodeId(2)), SizeMode::OnDisk));
        tree.node_mut(NodeId(2)).synthetic = true;
        assert!(!filter.matches_node(tree.node(NodeId(2)), SizeMode::OnDisk));
        filter.clear();
        assert_ne!(version, filter.hash64());
        assert!(!filter.is_active());
    }

    #[test]
    fn click_child_folder_selects_without_navigation() {
        let tree = sample();
        let mut action = ViewAction::none();
        click_map_node(&tree, NodeId(1), NodeId(0), false, false, &mut action);
        assert_eq!(action.navigate, None);
        assert_eq!(action.select, Some(NodeId(1)));
    }

    #[test]
    fn click_current_folder_selects_without_navigation() {
        let tree = sample();
        let mut action = ViewAction::none();
        click_map_node(&tree, NodeId(1), NodeId(1), false, false, &mut action);
        assert_eq!(action.navigate, None);
        assert_eq!(action.select, Some(NodeId(1)));
    }

    #[test]
    fn click_file_selects() {
        let tree = sample();
        let mut action = ViewAction::none();
        click_map_node(&tree, NodeId(2), NodeId(1), false, false, &mut action);
        assert_eq!(action.select, Some(NodeId(2)));
        assert_eq!(action.navigate, None);
    }

    #[test]
    fn shift_click_toggles_multi_selection() {
        let tree = sample();
        let mut action = ViewAction::none();
        click_map_node(&tree, NodeId(2), NodeId(1), false, true, &mut action);
        assert_eq!(action.toggle_select, Some(NodeId(2)));
        assert_eq!(action.select, None);
    }

    #[test]
    fn double_click_file_reveals() {
        let tree = sample();
        let mut action = ViewAction::none();
        double_click_map_node(&tree, NodeId(2), &mut action);
        assert_eq!(action.reveal, Some(NodeId(2)));
        assert_eq!(action.navigate, None);
    }

    #[test]
    fn click_synthetic_does_not_drill_in() {
        let mut tree = sample();
        tree.nodes[1].synthetic = true;
        let mut action = ViewAction::none();
        click_map_node(&tree, NodeId(1), NodeId(0), false, false, &mut action);
        assert_eq!(action.select, Some(NodeId(1)));
        assert_eq!(action.navigate, None);
    }

    #[test]
    fn cmd_click_queues_trash() {
        let tree = sample();
        let mut action = ViewAction::none();
        click_map_node(&tree, NodeId(2), NodeId(1), true, false, &mut action);
        assert_eq!(action.toggle_review, Some(NodeId(2)));
        assert_eq!(action.navigate, None);
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    #[test]
    fn query_matching_preserves_lowercase_substring_semantics() {
        let names = [
            "",
            "Cache.BIN",
            "a file.log",
            "abc",
            "abcABC",
            "résumé.TXT",
            "İstanbul",
            "ΣΟΣ",
            "Привет.LOG",
            "😺cache",
            "cache\0temp",
        ];
        let queries = [
            "",
            "a",
            "A",
            "CACHE",
            " file",
            "longer-than-the-name",
            "abcABC",
            "résumé",
            "RÉSUMÉ",
            "i",
            "İ",
            "Σ",
            "σος",
            "ПРИ",
            "😺",
            "\0",
        ];
        for name in names {
            for query in queries {
                let filter = ViewFilter {
                    query: query.into(),
                    ..Default::default()
                };
                assert_eq!(
                    filter.matches(name, false, 10),
                    name.to_lowercase().contains(&query.to_lowercase()),
                    "name={name:?}, query={query:?}",
                );
            }
        }
    }

    #[test]
    fn inverted_filter_complements_valid_conditions_only() {
        let mut f = ViewFilter {
            query: "part".into(),
            exclude: "draft".into(),
            only_files: true,
            min_size: 5,
            max_size: Some(9),
            ..Default::default()
        };
        f.rebuild_regex();
        let normal = f.hash64();
        let count = f.active_count();
        for (name, dir, bytes) in [
            ("part", false, 6),
            ("part", true, 6),
            ("part", false, 10),
            ("note", false, 6),
            ("part draft", false, 6),
        ] {
            f.inverted = false;
            let expected = !f.matches(name, dir, bytes);
            f.inverted = true;
            assert_eq!(f.matches(name, dir, bytes), expected);
        }
        assert_ne!(normal, f.hash64());
        assert_eq!(f.active_count(), count + 1);
        f.max_size = Some(4);
        assert!(!f.matches("part", false, 3));
        f.max_size = None;
        f.use_regex = true;
        f.query = "(".into();
        f.rebuild_regex();
        assert!(!f.matches("nothing", false, 0));
        f.clear();
        assert!(!f.inverted && !f.is_active());
    }

    #[test]
    fn exclude_matches_precede_extension_navigation_and_bad_regex_fails_closed() {
        let mut f = ViewFilter::default();
        let key = f.hash64();
        f.exclude = "Врем".into();
        f.rebuild_regex();
        assert!(f.is_active());
        assert_eq!(f.active_count(), 1);
        assert_ne!(key, f.hash64());
        assert!(!f.matches("временный", true, 5));
        assert!(f.matches("cache.log", false, 5));
        f.ext = Some("LOG".into());
        f.query = "cache".into();
        f.exclude = "tmp".into();
        assert!(!f.matches("TMP", true, 5));
        assert!(f.matches("data", true, 5));
        assert!(!f.matches("cacheTMP.log", false, 5));
        f.use_regex = true;
        f.exclude = r"(-temp|\.bak)\.".into();
        f.rebuild_regex();
        assert!(!f.matches("Cache-TEMP.LOG", false, 5));
        assert!(f.matches("Cache.log", false, 5));
        let mut restored: ViewFilter =
            serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert!(!restored.matches("Cache.log", false, 5));
        restored.rebuild_regex();
        assert_eq!(restored.hash64(), f.hash64());
        f.exclude = "(".into();
        f.rebuild_regex();
        assert!(f.regex_invalid);
        assert!(!f.matches("data", true, 5));
        assert!(!f.matches("cache.log", false, 5));
        f.clear();
        assert_eq!(f.hash64(), key);
    }

    #[test]
    fn query_optimization_preserves_size_and_extension_filters() {
        let filter = ViewFilter {
            query: "CACHE".into(),
            min_size: 10,
            max_size: Some(20),
            ext: Some("LOG".into()),
            ..Default::default()
        };
        assert!(filter.matches("cache.log", false, 10));
        assert!(!filter.matches("cache.log", false, 9));
        assert!(!filter.matches("cache.log", false, 21));
        assert!(!filter.matches("cache.bin", false, 15));
        assert!(!filter.matches("other.log", false, 15));
        // Directory navigation bypasses query matching with an extension filter.
        assert!(filter.matches("other", true, 15));
    }

    #[test]
    fn regex_multi_ext_dirs_only_and_quantize_work() {
        let mut filter = ViewFilter {
            query: r"^cache-\d+\.log$".into(),
            use_regex: true,
            ..Default::default()
        };
        filter.rebuild_regex();
        assert!(!filter.regex_invalid);
        assert!(filter.matches("Cache-42.LOG", false, 100));
        assert!(!filter.matches("cache-abc.log", false, 100));

        filter.query = "[unclosed".into();
        filter.rebuild_regex();
        assert!(filter.regex_invalid);
        assert!(!filter.matches("anything", false, 100));

        let exts = ViewFilter {
            exts: vec!["dmg".into(), "iso".into()],
            only_dirs: false,
            ..Default::default()
        };
        assert!(exts.matches("Ubuntu.ISO", false, 1));
        assert!(exts.matches("Installer.dmg", false, 1));
        assert!(!exts.matches("notes.txt", false, 1));

        let dirs = ViewFilter {
            only_dirs: true,
            ..Default::default()
        };
        assert!(dirs.matches("src", true, 1));
        assert!(!dirs.matches("src.rs", false, 1));

        assert_eq!(quantize_px(800.4), quantize_px(801.1));
        assert_eq!(quantize_pos(-10.4), quantize_pos(-10.1));
        assert!(matches!(truncate("short", 10), Cow::Borrowed("short")));
        assert!(matches!(truncate("ééé", 3), Cow::Borrowed("ééé")));
        assert_eq!(truncate("abcdef", 4).as_ref(), "abc…");
    }

    #[test]
    fn query_lower_cache_matches_unicode_without_stale_results() {
        let mut filter = ViewFilter {
            query: "RÉSUMÉ".into(),
            ..Default::default()
        };
        filter.rebuild_regex();
        assert!(filter.matches("résumé.txt", false, 1));
        assert!(!filter.matches("other.txt", false, 1));

        // Direct struct mutation without rebuild_regex must stay accurate via fallback.
        filter.query = "ÜBER".into();
        assert!(!filter.matches("résumé.txt", false, 1));
        assert!(filter.matches("über.log", false, 1));
        filter.rebuild_regex();
        assert!(filter.matches("über.log", false, 1));
    }

    #[test]
    #[ignore = "manual release profile: filter_query_profile -- --ignored --nocapture"]
    fn filter_query_profile() {
        use std::{hint::black_box, time::Instant};
        let names: Vec<_> = (0..50_000)
            .map(|index| format!("Cache_File_{index:05}.bin"))
            .collect();
        for query in ["FILE", "missing"] {
            let filter = ViewFilter {
                query: query.into(),
                ..Default::default()
            };
            let expected = names
                .iter()
                .filter(|name| name.to_lowercase().contains(&query.to_lowercase()))
                .count();
            let mut samples = Vec::new();
            for sample in 0..12 {
                let start = Instant::now();
                let count = names
                    .iter()
                    .filter(|name| black_box(&filter).matches(black_box(name), false, 10))
                    .count();
                black_box(count);
                assert_eq!(count, expected);
                if sample > 0 {
                    samples.push(start.elapsed());
                }
            }
            samples.sort();
            println!(
                "query={query}: 50,000 names, {expected} matches, median {:?}",
                samples[5]
            );
        }
    }
}
