//! Nested squarified treemap with extension legend filter.

use egui::{pos2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, Vec2};
use space_core::NodeId;

use crate::settings::TreemapMode;
use crate::theme::{self, ACCENT, MUTED, TEXT};
use crate::views::{child_ids, DrawCtx, ViewAction};

const MIN_PX: f32 = 10.0;
const MAX_TILES: usize = 180;

struct Tile {
    id: NodeId,
    rect: Rect,
    depth: usize,
}

fn tile_color(name: &str, is_dir: bool, depth: usize, levels: usize, muted: bool) -> Color32 {
    if is_dir && muted {
        theme::muted_folder()
    } else if is_dir && depth < levels.saturating_sub(1) {
        theme::DIR()
    } else {
        theme::color_for(name, is_dir)
    }
}

pub fn draw(ui: &mut Ui, ctx: &mut DrawCtx<'_>) -> ViewAction {
    let mut action = ViewAction::none();
    let tree = ctx.tree;
    let full = ui.available_size();
    let kids = child_ids(ctx, ctx.focus);
    // The type legend is about files; a folder map with no file children gets the full height
    // instead of an empty strip that would suggest missing data.
    let legend = theme::legend_for_names(kids.iter().map(|id| {
        let node = tree.node(*id);
        (node.name.as_str(), node.is_dir)
    }));
    let legend_h = if legend.is_empty() { 0.0 } else { 30.0 };
    let (map_rect, background) = ui.allocate_exact_size(
        egui::vec2(full.x, (full.y - legend_h).max(40.0)),
        Sense::click_and_drag(),
    );
    let (legend_rect, _) = ui.allocate_exact_size(egui::vec2(full.x, legend_h), Sense::hover());
    let painter = ui.painter_at(map_rect);
    painter.rect_filled(map_rect, 4.0, theme::PANEL());

    let max_nest = (ctx.treemap_depth as usize).clamp(1, 4);
    let key = super::GeomKey::new(
        ctx,
        map_rect,
        super::Geometry::Tiles(max_nest, ctx.treemap_mode),
    );

    let need = match ctx.geom.as_ref() {
        Some(crate::views::GeomCache::Treemap { key: k, .. }) => *k != key,
        _ => true,
    };

    if need {
        if kids.is_empty() {
            *ctx.geom = Some(crate::views::GeomCache::Treemap {
                key,
                marquee: None,
                tiles: Vec::new(),
            });
        } else {
            let mut tiles = Vec::new();
            layout_nested(
                ctx,
                &kids,
                map_rect.shrink(3.0),
                0,
                max_nest,
                ctx.treemap_mode,
                &mut tiles,
            );
            *ctx.geom = Some(crate::views::GeomCache::Treemap {
                key,
                marquee: None,
                tiles: tiles.into_iter().map(|t| (t.id, t.rect, t.depth)).collect(),
            });
        }
    }

    let Some(super::GeomCache::Treemap { tiles, .. }) = ctx.geom.as_ref() else {
        return action;
    };
    let tiles = tiles.as_slice();
    let mut started = background.drag_started_by(egui::PointerButton::Primary);
    let mut stopped = background.drag_stopped_by(egui::PointerButton::Primary);

    if tiles.is_empty() {
        if ctx.filter.is_active() {
            super::empty_filter_prompt(ui, map_rect, &mut action);
        } else {
            painter.text(
                map_rect.center(),
                Align2::CENTER_CENTER,
                crate::i18n::t("This folder has no children to show"),
                FontId::proportional(crate::theme::type_scale::body()),
                MUTED(),
            );
        }
        return action;
    }

    if !legend.is_empty() {
        let mut x = legend_rect.left() + 8.0;
        let y = legend_rect.center().y;
        ui.painter_at(legend_rect).text(
            egui::pos2(x, y),
            Align2::LEFT_CENTER,
            crate::i18n::t("Types"),
            FontId::proportional(theme::type_scale::caption()),
            MUTED(),
        );
        x += 48.0;
        for (ext, color) in &legend {
            let label = legend_label(ext);
            let chip = egui::Rect::from_min_size(
                egui::pos2(x, y - 12.0),
                Vec2::new(12.0 + label.len() as f32 * 7.5 + 16.0, 24.0),
            );
            let key = if ext == "(none)" { "" } else { ext.as_str() };
            let selected = ctx.filter.ext.as_deref() == Some(key)
                || ctx.filter.exts.iter().any(|e| e.eq_ignore_ascii_case(ext));
            let resp = ui.interact(chip, ui.id().with(("leg", ext.as_str())), Sense::click());
            if resp.has_focus() {
                theme::paint_focus_ring(&ui.painter_at(legend_rect), chip);
            }
            if selected {
                ui.painter().line_segment(
                    [chip.left_bottom(), chip.right_bottom()],
                    Stroke::new(2.0_f32, TEXT()),
                );
            }
            let ext_owned = ext.clone();
            resp.widget_info(move || {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    true,
                    selected,
                    ext_owned.as_str(),
                )
            });
            if resp.clicked() {
                action.filter_ext = Some(ext.clone());
            }
            resp.on_hover_text(crate::i18n::t(if selected {
                "Showing this type — click to show all"
            } else {
                "Show only this file type on the map"
            }));
            ui.painter().rect_filled(
                egui::Rect::from_center_size(egui::pos2(x + 6.0, y), Vec2::splat(10.0)),
                2.0,
                *color,
            );
            ui.painter().text(
                egui::pos2(x + 16.0, y),
                Align2::LEFT_CENTER,
                &label,
                FontId::proportional(theme::type_scale::caption()),
                if selected { ACCENT() } else { TEXT() },
            );
            x += chip.width() + 4.0;
            if x > legend_rect.right() - 40.0 {
                break;
            }
        }
    }

    let mut marks = Vec::new();
    let mut top_labels: Vec<(egui::Rect, NodeId)> = Vec::new();
    let t_hov = if theme::reduce_motion() { 0.0 } else { 0.14 };
    let t_sel = if theme::reduce_motion() { 0.0 } else { 0.18 };
    for &(id, rect, depth) in tiles {
        let node = tree.node(id);
        if rect.width() < 2.0 || rect.height() < 2.0 {
            continue;
        }
        let color = tile_color(
            &node.name,
            node.is_dir,
            depth,
            max_nest,
            ctx.settings.muted_folders,
        );
        let is_hov = ctx.hovered == Some(id);
        let is_sel = ctx.selected == Some(id) || ctx.selected_set.contains(&id);
        let hov_t =
            ui.ctx()
                .animate_bool_with_time(ui.id().with(("tm_hov", id.0, depth)), is_hov, t_hov);
        let sel_t =
            ui.ctx()
                .animate_bool_with_time(ui.id().with(("tm_sel", id.0, depth)), is_sel, t_sel);
        let shrink = if node.is_dir { 1.5 } else { 0.8 };
        let draw = rect.shrink(shrink);
        // Soft grow on hover.
        let grow = hov_t * 1.2;
        let draw =
            egui::Rect::from_center_size(draw.center(), draw.size() + egui::vec2(grow, grow));
        painter.rect_filled(draw, 2.0, color);
        let stroke_w = 0.6 + sel_t * 1.4 + hov_t * 1.0;
        let stroke_a = (90.0 + sel_t * 150.0 + hov_t * 100.0).min(255.0) as u8;
        painter.rect_stroke(
            draw,
            2.0,
            Stroke::new(
                stroke_w,
                if sel_t > 0.05 || hov_t > 0.05 {
                    crate::theme::ACCENT().gamma_multiply(stroke_a as f32 / 255.0)
                } else {
                    theme::BG()
                },
            ),
            egui::StrokeKind::Inside,
        );

        if needs_late_label(depth, rect) {
            top_labels.push((rect, id));
        }

        let resp = ui.interact(
            rect,
            ui.id().with(("tm", id.0, depth)),
            Sense::click_and_drag(),
        );
        started |= resp.drag_started_by(egui::PointerButton::Primary);
        stopped |= resp.drag_stopped_by(egui::PointerButton::Primary);
        if resp.has_focus() {
            theme::paint_focus_ring(&painter, draw);
        }
        let a11y_name = crate::i18n::node_label(node);
        resp.widget_info(move || {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, a11y_name.as_ref())
        });
        super::describe_node(
            &resp,
            ctx.tree,
            id,
            ctx.mode,
            ctx.selected == Some(id) || ctx.selected_set.contains(&id),
        );
        if resp.clicked() {
            super::click_map_node(
                ctx.tree,
                id,
                ctx.focus,
                ui.input(|i| i.modifiers.command || i.modifiers.ctrl),
                ui.input(|i| i.modifiers.shift),
                &mut action,
            );
        }
        if resp.double_clicked() {
            super::double_click_map_node(ctx.tree, id, &mut action);
        }
        let in_q = ctx.review.contains(&id);
        if in_q && draw.width() >= 21. && draw.height() >= 21. {
            marks.push(draw.right_bottom() - Vec2::splat(10.));
        }
        super::node_context_menu(&resp, ctx.tree, id, in_q, &mut action);
        if resp.hovered() {
            action.hover = Some(id);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            resp.on_hover_ui(|ui| super::node_hover_ui(ui, ctx, id, false));
        }
    }

    // Nested children are painted over their parent, so the names of the top-level tiles read
    // last, on a translucent plate that keeps them legible over any child colour.
    let plate = {
        let bg = theme::BG();
        Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 216)
    };
    for (rect, id) in top_labels {
        let node = tree.node(id);
        let font = FontId::proportional(theme::type_scale::caption());
        let pad = 4.;
        let available = (rect.width() - pad * 4.).max(1.);
        let mut name = egui::text::LayoutJob::simple_singleline(
            crate::i18n::node_label(node).into_owned(),
            font.clone(),
            TEXT(),
        );
        name.wrap = egui::text::TextWrapping::truncate_at_width(available);
        let name = painter.layout_job(name);
        let line = name.size().y;
        let size = (rect.height() >= line * 2. + pad * 3.)
            .then(|| painter.layout_no_wrap(crate::i18n::bytes(node.size(ctx.mode)), font, MUTED()))
            .filter(|g| g.size().x <= available);
        let width = name.size().x.max(size.as_ref().map_or(0., |s| s.size().x));
        let height = line + size.as_ref().map_or(0., |s| s.size().y);
        let plate_rect = Rect::from_min_size(
            rect.left_top() + Vec2::splat(pad),
            Vec2::new(width, height) + Vec2::splat(pad * 2.),
        );
        let label_painter = painter.with_clip_rect(rect);
        label_painter.rect_filled(plate_rect, 3., plate);
        let start = plate_rect.left_top() + Vec2::splat(pad);
        label_painter.galley(start, name, TEXT());
        if let Some(size) = size {
            label_painter.galley(start + Vec2::new(0., line), size, MUTED());
        }
    }
    for pos in marks {
        super::queue_badge(&painter, pos);
    }

    let Some(super::GeomCache::Treemap { tiles, marquee, .. }) = ctx.geom.as_mut() else {
        return action;
    };
    // The drag belongs to one layout. A rescan, filter or relayout cancels it.
    if started {
        *marquee = ui
            .input(|i| i.pointer.press_origin())
            .filter(|p| map_rect.contains(*p));
    }
    if let Some(start) = *marquee {
        let (down, current, focused) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.interact_pos(),
                i.focused,
            )
        });
        if !focused || !down {
            *marquee = None;
        }
        if let Some(pos) = current.filter(|_| focused && (down || stopped)) {
            let area = Rect::from_two_pos(start, map_rect.clamp(pos)).expand(0.5);
            action.hover = None;
            if stopped {
                action.select_many = Some(intersecting_tiles(tiles, area));
            } else {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                painter.rect_filled(area, 2., ACCENT().gamma_multiply(0.2));
                painter.rect_stroke(
                    area,
                    2.,
                    Stroke::new(1.5_f32, ACCENT()),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
    action
}

/// Layout is in pre-order. A tile followed by a deeper tile is the backing
/// plate of its children. Including it would silently select the entire folder.
fn intersecting_tiles(tiles: &[(NodeId, Rect, usize)], area: Rect) -> Vec<NodeId> {
    tiles
        .iter()
        .enumerate()
        .filter_map(|(i, &(id, rect, depth))| {
            let expanded = tiles.get(i + 1).is_some_and(|next| next.2 > depth);
            (!expanded && rect.width() >= 2. && rect.height() >= 2. && area.intersects(rect))
                .then_some(id)
        })
        .collect()
}

/// A top-level tile with room for its two-line label.
fn needs_late_label(depth: usize, rect: Rect) -> bool {
    depth == 0 && rect.width() > 54.0 && rect.height() > 28.0
}

/// The legend name of a file type: known extensions read as `.rs`, an extensionless file says so
/// instead of the internal `(none)` marker.
fn legend_label(ext: &str) -> String {
    if ext == "(none)" {
        crate::i18n::t("no extension").to_owned()
    } else {
        format!(".{ext}")
    }
}

fn layout_nested(
    ctx: &DrawCtx<'_>,
    ids: &[NodeId],
    rect: Rect,
    depth: usize,
    max_nest: usize,
    mode: TreemapMode,
    out: &mut Vec<Tile>,
) {
    if ids.is_empty() || rect.width() < MIN_PX || rect.height() < MIN_PX || out.len() >= MAX_TILES {
        return;
    }
    let mut items: Vec<_> = ids
        .iter()
        .map(|&id| (id, ctx.tree.node(id).size(ctx.mode).max(1) as f64))
        .collect();
    let flat = layout(&mut items, rect, mode, MAX_TILES - out.len());

    for tile in flat {
        if out.len() >= MAX_TILES {
            break;
        }
        let node = ctx.tree.node(tile.id);
        out.push(Tile {
            id: tile.id,
            rect: tile.rect,
            depth,
        });
        if node.is_dir && depth + 1 < max_nest {
            let kids = child_ids(ctx, tile.id);
            if !kids.is_empty()
                && tile.rect.width() > MIN_PX * 2.0
                && tile.rect.height() > MIN_PX * 2.0
            {
                layout_nested(
                    ctx,
                    &kids,
                    tile.rect.shrink(2.0),
                    depth + 1,
                    max_nest,
                    mode,
                    out,
                );
            }
        }
    }
}

struct FlatTile {
    id: NodeId,
    rect: Rect,
}

fn layout(
    items: &mut [(NodeId, f64)],
    rect: Rect,
    mode: TreemapMode,
    limit: usize,
) -> Vec<FlatTile> {
    let total = items.iter().map(|item| item.1).sum::<f64>();
    items.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut out = Vec::with_capacity(limit.min(items.len()));
    match mode {
        TreemapMode::Strip => strip_layout(items, total, rect, limit, &mut out),
        TreemapMode::Squarify => squarify(items, total, rect, limit, &mut out),
    }
    out
}

fn strip_layout(
    items: &[(NodeId, f64)],
    total: f64,
    rect: Rect,
    limit: usize,
    out: &mut Vec<FlatTile>,
) {
    let mut y = rect.top();
    let mut i = 0;
    let total_w = rect.width().max(1.0);
    let total_h = rect.height().max(1.0);
    while i < limit.min(items.len()) {
        let mut end = i + 1;
        let mut strip_sum = items[i].1;
        while end < items.len() && strip_sum < total * 0.25 && (end - i) < 5 {
            strip_sum += items[end].1;
            end += 1;
        }
        let strip_h = total_h * (strip_sum / total).clamp(0.0, 1.0) as f32;
        let mut x = rect.left();
        for &(id, frac) in &items[i..end.min(limit)] {
            let w = total_w * (frac / strip_sum) as f32;
            out.push(FlatTile {
                id,
                rect: Rect::from_min_size(pos2(x, y), Vec2::new(w, strip_h)),
            });
            x += w;
        }
        y += strip_h;
        i = end;
    }
}

// Lay rows along the short edge. Only the largest and smallest weights can
// produce the worst aspect ratio in a sorted row.
fn squarify(
    items: &[(NodeId, f64)],
    mut remaining: f64,
    mut rect: Rect,
    limit: usize,
    out: &mut Vec<FlatTile>,
) {
    let mut start = 0;
    while start < limit.min(items.len()) && rect.is_positive() {
        let vertical = rect.width() >= rect.height();
        let (short, long) = if vertical {
            (rect.height(), rect.width())
        } else {
            (rect.width(), rect.height())
        };
        let scale = remaining * f64::from(short) / f64::from(long);
        let largest = items[start].1;
        let worst = |sum: f64, smallest: f64| {
            let ratio = sum * sum / scale;
            (largest / ratio).max(ratio / smallest)
        };
        let mut sum = largest;
        let mut score = worst(sum, largest);
        let mut end = start + 1;
        while end < items.len() {
            let next = items[end].1;
            let trial = worst(sum + next, next);
            if trial > score {
                break;
            }
            sum += next;
            score = trial;
            end += 1;
        }

        // Each row consumes a fraction of the remaining weight. Snap the
        // final edges to the bounds so rounding cannot accumulate gaps.
        let axis = usize::from(!vertical);
        let cross = 1 - axis;
        let mut row = rect;
        if end < items.len() {
            row.max[axis] = (rect.min[axis] + long * (sum / remaining) as f32).min(rect.max[axis]);
        }
        let mut used = 0.0;
        for &(id, weight) in &items[start..end.min(limit)] {
            used += weight;
            let mut tile = row;
            tile.max[cross] = (rect.min[cross] + short * (used / sum) as f32).min(rect.max[cross]);
            if used == sum {
                tile.max[cross] = rect.max[cross];
            }
            out.push(FlatTile { id, rect: tile });
            row.min[cross] = tile.max[cross];
        }
        rect.min[axis] = row.max[axis];
        remaining -= sum;
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn squarified_rows_preserve_weight_and_cover_the_map() {
        for size in [
            Vec2::splat(100.),
            Vec2::new(800., 400.),
            Vec2::new(400., 800.),
        ] {
            let rect = Rect::from_min_size(pos2(17., 23.), size);
            let weights = [90., 5., 4., 1.];
            let mut items = weights.map(|weight| (NodeId(0), weight));
            for (index, item) in items.iter_mut().enumerate() {
                item.0 = NodeId(index as u32);
            }
            let tiles = layout(&mut items, rect, TreemapMode::Squarify, MAX_TILES);
            assert_eq!(tiles.len(), weights.len());
            for (index, tile) in tiles.iter().enumerate() {
                assert!(rect.contains_rect(tile.rect));
                assert!(
                    (f64::from(tile.rect.area() / rect.area())
                        - weights[tile.id.0 as usize] / 100.)
                        .abs()
                        < 1e-5
                );
                for previous in &tiles[..index] {
                    assert!(!previous.rect.intersect(tile.rect).is_positive());
                }
            }
        }
    }

    #[test]
    fn tile_budget_keeps_the_exact_prefix_even_mid_row() {
        let rect = Rect::from_min_size(pos2(0., 0.), Vec2::new(900., 600.));
        let items: Vec<_> = (0..512)
            .map(|i| (NodeId(i), f64::from(i % 13 + 1)))
            .collect();
        for mode in [TreemapMode::Strip, TreemapMode::Squarify] {
            let all = layout(&mut items.clone(), rect, mode, items.len());
            assert_eq!(all.len(), items.len());
            assert_eq!(all[0].id, NodeId(12));
            for limit in [0, 1, 3, 17, MAX_TILES] {
                let prefix = layout(&mut items.clone(), rect, mode, limit);
                assert_eq!(prefix.len(), limit);
                for (actual, expected) in prefix.iter().zip(&all) {
                    assert_eq!((actual.id, actual.rect), (expected.id, expected.rect));
                }
            }
        }
    }

    #[test]
    fn muted_folder_tiles_keep_file_colors_and_selection_independent() {
        let _lock = crate::app::UI_GLOBALS_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        for level in 0..4 {
            assert_eq!(
                tile_color("Archive", true, level, 4, true),
                theme::muted_folder()
            );
            assert_eq!(
                tile_color("Archive", false, level, 4, true),
                tile_color("Archive", false, level, 4, false)
            );
        }
        assert_eq!(
            tile_color("Work", true, 3, 4, false),
            theme::color_for("Work", true)
        );
        assert_eq!(tile_color("Work", true, 0, 4, false), theme::DIR());
        assert_ne!(theme::muted_folder(), theme::DIR());
    }

    #[test]
    fn only_roomy_top_level_tiles_get_a_late_label() {
        let roomy = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(120.0, 60.0));
        let narrow = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(40.0, 60.0));
        let short = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(120.0, 20.0));
        assert!(needs_late_label(0, roomy));
        // A child tile is covered by the next nesting level, not by a late label.
        assert!(!needs_late_label(1, roomy));
        assert!(!needs_late_label(0, narrow));
        assert!(!needs_late_label(0, short));
    }

    #[test]
    fn an_extensionless_type_reads_as_words_not_as_the_internal_marker() {
        let _ui = crate::app::UI_GLOBALS_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        assert_eq!(legend_label("rs"), ".rs");
        assert_eq!(
            legend_label("(none)"),
            match crate::i18n::get() {
                crate::i18n::Lang::En => "no extension",
                crate::i18n::Lang::Ru => "без расширения",
            }
        );
    }
}
