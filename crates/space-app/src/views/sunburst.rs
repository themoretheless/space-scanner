//! Sunburst: smooth arcs, geometry cached, cheap overlays.

use std::sync::Arc;

use egui::{epaint::Mesh, Align2, Color32, FontId, Pos2, Sense, Shape, Stroke, Ui, Vec2};
use space_core::NodeId;

use crate::i18n::t;
use crate::theme::{self, ACCENT, MUTED, TEXT};
use crate::views::{child_ids, truncate, DrawCtx, GeomCache, GeomKey, ViewAction};

/// ~8px at outer ring — hairline wedges become "Other".
const MIN_SWEEP_PX: f32 = 8.0;
const MAX_ARCS: usize = 160;
const STANDARD_ARCS: usize = 120;
const MAX_TOP: usize = 18;
/// Gap between rings (px).
const RING_GAP: f32 = 3.0;
/// Angular gap between siblings (radians).
const SIBLING_GAP: f32 = 0.012;
/// ~3px chord length target for smooth outer edges.
const PX_PER_STEP: f32 = 3.0;

#[derive(Clone, Copy)]
pub struct ArcHit {
    label_bounds: Option<egui::Rect>,
    color: Color32,
    pub id: Option<NodeId>,
    pub inner: f32,
    pub outer: f32,
    pub a0: f32,
    pub a1: f32,
}

pub(super) fn ring_click(
    tree: &space_core::SpaceTree,
    id: NodeId,
    focus: NodeId,
    mods: egui::Modifiers,
    single_open: bool,
    action: &mut ViewAction,
) {
    let cmd = mods.command || mods.ctrl;
    if single_open
        && !cmd
        && !mods.shift
        && tree.node(id).is_dir
        && id != focus
        && !tree.node(id).synthetic
    {
        action.navigate = Some(id);
    } else {
        super::click_map_node(tree, id, focus, cmd, mods.shift, action);
    }
}

pub fn draw(ui: &mut Ui, ctx: &mut DrawCtx<'_>) -> ViewAction {
    let mut action = ViewAction::none();
    let tree = ctx.tree;
    let focus = ctx.focus;
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, t("Map")));
    let described = ctx
        .selected
        .filter(|id| tree.try_node(*id).is_some())
        .unwrap_or(focus);
    super::describe_node(
        &response,
        tree,
        described,
        ctx.mode,
        ctx.selected == Some(described),
    );
    let painter = ui.painter_at(rect);
    let center = rect.center();
    let max_depth = (ctx.sunburst_rings as usize).clamp(1, 4);
    let max_r = rect.width().min(rect.height()) * 0.46;
    let hole = max_r * 0.22;
    let ring_w = (max_r - hole) / max_depth as f32;

    // Quantize size and origin so sub-pixel layout jitter doesn't rebuild the mesh every frame.
    let key = GeomKey::new(
        ctx,
        rect,
        super::Geometry::Rings(max_depth, ctx.settings.ring_color),
    );

    let need_rebuild = match ctx.geom.as_ref() {
        Some(GeomCache::Sunburst { key: k, .. }) => *k != key,
        _ => true,
    };

    if need_rebuild {
        let mut mesh = Mesh::default();
        let budget = if max_depth > 2 {
            MAX_ARCS
        } else {
            STANDARD_ARCS
        };
        let mut hits: Vec<ArcHit> = Vec::with_capacity(budget);
        let mid_r = hole + ring_w * 0.5;
        let min_sweep = (MIN_SWEEP_PX / mid_r.max(1.0)).max(0.035);

        paint_children(
            ctx,
            focus,
            0,
            max_depth,
            -std::f32::consts::FRAC_PI_2,
            std::f32::consts::TAU,
            hole,
            ring_w,
            center,
            None,
            min_sweep,
            budget,
            &mut mesh,
            &mut hits,
        );

        *ctx.geom = Some(GeomCache::Sunburst {
            key,
            mesh: Arc::new(mesh),
            hits,
            center,
            hole,
            max_r,
        });
    }

    let Some(GeomCache::Sunburst {
        mesh,
        hits,
        center,
        hole,
        max_r,
        ..
    }) = ctx.geom.as_ref()
    else {
        return action;
    };
    let center = *center;
    let hole = *hole;
    let max_r = *max_r;

    painter.circle_filled(center, max_r + 2.0, theme::PANEL());
    painter.add(Shape::Mesh(Arc::clone(mesh)));

    if hits.is_empty() && ctx.filter.is_active() {
        super::empty_filter_prompt(ui, rect, &mut action);
    }

    let pointer = response.hover_pos().or_else(|| {
        // On the first frame after a panel resize egui may still use the last
        // widget rectangles. Only preview inside this visible, unobscured layer.
        if ui.rect_contains_pointer(rect) && !ui.ctx().is_using_pointer() {
            ui.ctx().pointer_hover_pos()
        } else {
            None
        }
    });
    let mut hover_id = None;
    let mut hover_other = false;
    if let Some(pos) = pointer {
        for hit in hits.iter().rev() {
            if point_in_arc(pos, center, hit) {
                match hit.id {
                    Some(id) => hover_id = Some(id),
                    None => hover_other = true,
                }
                break;
            }
        }
    }

    // Arcs do not have rectangular mouse targets. Expose an independent
    // action per segment without placing rectangles over adjacent wedges.
    if ui
        .ctx()
        .accesskit_node_builder(response.id, |node| {
            node.set_role(egui::accesskit::Role::Group)
        })
        .is_some()
    {
        for hit in hits {
            let Some(id) = hit.id else { continue };
            let key = egui::Id::new(("sunburst-segment", tree.root_path.as_str(), id.0));
            let pos =
                center + Vec2::angled(0.5 * (hit.a0 + hit.a1)) * (0.5 * (hit.inner + hit.outer));
            ui.ctx().accesskit_node_builder(key, |node| {
                node.set_role(egui::accesskit::Role::Button);
                node.set_label(crate::i18n::node_label(tree.node(id)).into_owned());
                node.set_bounds(egui::accesskit::Rect {
                    x0: (pos.x - 3.) as f64,
                    x1: (pos.x + 3.) as f64,
                    y0: (pos.y - 3.) as f64,
                    y1: (pos.y + 3.) as f64,
                });
                super::describe_accessible(
                    node,
                    tree,
                    id,
                    ctx.mode,
                    ctx.selected == Some(id) || ctx.selected_set.contains(&id),
                );
                node.add_action(egui::accesskit::Action::Click);
            });
            if ui.input(|i| i.has_accesskit_action_request(key, egui::accesskit::Action::Click)) {
                action.select = Some(id);
            }
        }
    }

    let active_hover = hover_id.or(ctx.hovered);
    let anim = |s: f32| if theme::reduce_motion() { 0.0 } else { s };
    // Soft animated highlight — stroke only (fill overlay was a broken shard).
    for (hi, hit) in hits.iter().enumerate() {
        let is_hov = match (active_hover, hit.id) {
            (Some(h), Some(id)) => h == id || (hover_id.is_none() && is_ancestor(tree, h, id)),
            (None, None) if hover_other => true,
            _ => false,
        };
        let is_sel = hit
            .id
            .is_some_and(|id| ctx.selected == Some(id) || ctx.selected_set.contains(&id));
        let hov_t =
            ui.ctx()
                .animate_bool_with_time(ui.id().with(("sb_hov", hi)), is_hov, anim(0.14));
        let sel_t =
            ui.ctx()
                .animate_bool_with_time(ui.id().with(("sb_sel", hi)), is_sel, anim(0.18));
        if hov_t > 0.01 {
            // Proper annular wash (same tessellation as wedges).
            let mut overlay = Mesh::default();
            push_segment_mesh(
                &mut overlay,
                center,
                hit.inner,
                hit.outer,
                hit.a0,
                hit.a1,
                crate::theme::ACCENT().gamma_multiply(hov_t * 0.28),
            );
            painter.add(Shape::Mesh(Arc::new(overlay)));
            stroke_wedge(
                &painter,
                center,
                hit,
                Stroke::new(
                    1.4 + hov_t,
                    crate::theme::ACCENT().gamma_multiply(hov_t * 0.9),
                ),
            );
        } else if sel_t > 0.01 {
            stroke_wedge(
                &painter,
                center,
                hit,
                Stroke::new(
                    1.8 + sel_t * 0.6,
                    crate::theme::ACCENT().gamma_multiply(sel_t * 0.94),
                ),
            );
        }
        if let Some(id) = hit.id.filter(|id| !ctx.review.contains(id)) {
            if let Some(bounds) = hit.label_bounds {
                let node = tree.node(id);
                if !node.synthetic {
                    let name = truncate(&node.name, 40);
                    let ink = theme::ink_on(hit.color);
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        name.replace(['\n', '\r', '\t'], " "),
                        FontId::proportional(theme::type_scale::caption()),
                        ink,
                    );
                    job.wrap = egui::text::TextWrapping::truncate_at_width(bounds.width());
                    let label = painter.layout_job(job);
                    if (!label.elided || bounds.width() >= 62.)
                        && label.size().y <= bounds.height()
                        && label.size().x <= bounds.width() + 0.5
                    {
                        painter.galley(bounds.center() - label.size() * 0.5, label, ink);
                    }
                }
            }
        } else if hit.id.is_some() {
            let radius = (hit.inner + hit.outer) * 0.5;
            if hit.outer - hit.inner > 24. && (hit.a1 - hit.a0) * hit.inner > 24. {
                super::queue_badge(
                    &painter,
                    center + Vec2::angled((hit.a0 + hit.a1) * 0.5) * radius,
                );
            }
        }
    }

    let focus_node = tree.node(focus);
    painter.circle_filled(center, hole - 2.0, theme::BG());
    // Fade-in hub label when focus changes (id-keyed animation resets).
    let name_alpha =
        ui.ctx()
            .animate_bool_with_time(ui.id().with(("sb_focus", focus.0)), true, anim(0.32));
    let label_a = (0.4 + 0.6 * name_alpha).clamp(0.0, 1.0);
    let mut title = egui::text::LayoutJob::simple_singleline(
        focus_node.name.clone(),
        FontId::proportional(crate::theme::type_scale::body() + 1.),
        TEXT(),
    );
    title.wrap = egui::text::TextWrapping::truncate_at_width((hole * 1.6 - 12.0).max(20.0));
    let title = painter.layout_job(title);
    painter.galley(
        center + Vec2::new(-title.size().x * 0.5, -10.0 - title.size().y * 0.5),
        title,
        Color32::from_rgba_unmultiplied(
            TEXT().r(),
            TEXT().g(),
            TEXT().b(),
            (label_a * 255.0) as u8,
        ),
    );
    painter.text(
        center + Vec2::new(0.0, 10.0),
        Align2::CENTER_CENTER,
        crate::i18n::bytes(focus_node.size(ctx.mode)),
        FontId::proportional(theme::type_scale::caption()),
        Color32::from_rgba_unmultiplied(
            MUTED().r(),
            MUTED().g(),
            MUTED().b(),
            (label_a * 220.0) as u8,
        ),
    );
    if focus_node.parent.is_some() {
        painter.text(
            center + Vec2::new(0.0, 26.0),
            Align2::CENTER_CENTER,
            t("↑  click to go up"),
            FontId::proportional(theme::type_scale::caption()),
            Color32::from_rgba_unmultiplied(
                ACCENT().r(),
                ACCENT().g(),
                ACCENT().b(),
                (label_a * 200.0) as u8,
            ),
        );
        let hub_rect = egui::Rect::from_center_size(center, Vec2::splat((hole * 1.4).max(24.0)));
        let hub_resp = ui.interact(hub_rect, ui.id().with(("sb_hub", focus.0)), Sense::click());
        if hub_resp.has_focus() {
            theme::paint_focus_ring(&painter, hub_rect);
        }
        let hub_name = format!("{} — {}", focus_node.name, t("↑  click to go up"));
        hub_resp.widget_info(move || {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, hub_name.as_str())
        });
        super::describe_node(
            &hub_resp,
            ctx.tree,
            focus,
            ctx.mode,
            ctx.selected == Some(focus) || ctx.selected_set.contains(&focus),
        );
        if hub_resp.clicked() {
            if let Some(parent) = focus_node.parent {
                action.navigate = Some(parent);
            }
        }
        if hub_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    if response.clicked()
        && !(response.double_clicked()
            && ctx.settings.ring_click_zoom
            && hover_id.is_some_and(|id| tree.node(id).is_dir))
    {
        if let Some(pos) = response.interact_pointer_pos() {
            let d = pos - center;
            if d.length() < hole {
                if let Some(parent) = focus_node.parent {
                    action.navigate = Some(parent);
                }
            } else {
                for hit in hits.iter().rev() {
                    if point_in_arc(pos, center, hit) {
                        if let Some(id) = hit.id {
                            ring_click(
                                tree,
                                id,
                                focus,
                                ui.input(|i| i.modifiers),
                                ctx.settings.ring_click_zoom,
                                &mut action,
                            );
                        }
                        break;
                    }
                }
            }
        }
    }
    if response.double_clicked()
        && !ui.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift)
        && !(ctx.settings.ring_click_zoom && hover_id.is_some_and(|id| tree.node(id).is_dir))
    {
        if let Some(id) = hover_id {
            super::double_click_map_node(tree, id, &mut action);
        }
    }
    super::hovered_node_context_menu(&response, tree, hover_id, ctx.review, &mut action);

    action.hover = hover_id;
    if let Some(id) = hover_id {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        response
            .clone()
            .on_hover_ui(|ui| super::node_hover_ui(ui, ctx, id, ctx.settings.ring_click_zoom));
    } else if hover_other {
        response.clone().on_hover_text(t(
            "Smaller items grouped here. Open a larger folder to see them.",
        ));
    }
    let label_t =
        ui.ctx()
            .animate_bool_with_time(ui.id().with("sb_label"), hover_id.is_some(), anim(0.18));
    if let Some(id) = hover_id {
        if label_t > 0.02 {
            let n = tree.node(id);
            let parent_size = n
                .parent
                .map(|p| tree.node(p).size(ctx.mode).max(1))
                .unwrap_or(1);
            let pct = (n.size(ctx.mode) as f32 / parent_size as f32) * 100.0;
            let label = format!(
                "{}  ·  {}  ·  {pct:.0}%",
                truncate(&crate::i18n::node_label(n), 28),
                crate::i18n::bytes(n.size(ctx.mode)),
            );
            let bar = egui::Rect::from_min_size(
                egui::pos2(rect.left() + 12.0, rect.bottom() - 28.0),
                egui::vec2(rect.width() - 24.0, 22.0),
            );
            let a = (label_t * 230.0) as u8;
            painter.rect_filled(
                bar,
                4.0,
                Color32::from_rgba_unmultiplied(
                    theme::PANEL_2().r(),
                    theme::PANEL_2().g(),
                    theme::PANEL_2().b(),
                    a,
                ),
            );
            painter.text(
                bar.left_center() + Vec2::new(10.0, 0.0),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(crate::theme::type_scale::mono()),
                Color32::from_rgba_unmultiplied(TEXT().r(), TEXT().g(), TEXT().b(), a),
            );
            if n.is_dir {
                painter.text(
                    bar.right_center() - Vec2::new(10.0, 0.0),
                    Align2::RIGHT_CENTER,
                    crate::tr!("{} files", n.file_count),
                    FontId::proportional(theme::type_scale::caption()),
                    Color32::from_rgba_unmultiplied(MUTED().r(), MUTED().g(), MUTED().b(), a),
                );
            }
        }
    }

    action
}

fn stroke_wedge(painter: &egui::Painter, center: Pos2, hit: &ArcHit, stroke: Stroke) {
    let sweep = (hit.a1 - hit.a0).abs();
    let steps = ((sweep * hit.outer / 6.0).ceil() as usize).clamp(4, 48);
    let mut outer_pts = Vec::with_capacity(steps + 1);
    let mut inner_pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = hit.a0 + sweep * t;
        outer_pts.push(center + Vec2::angled(a) * hit.outer);
        inner_pts.push(center + Vec2::angled(a) * hit.inner);
    }
    painter.add(Shape::line(outer_pts, stroke));
    painter.add(Shape::line(inner_pts, stroke));
    painter.line_segment(
        [
            center + Vec2::angled(hit.a0) * hit.inner,
            center + Vec2::angled(hit.a0) * hit.outer,
        ],
        stroke,
    );
    painter.line_segment(
        [
            center + Vec2::angled(hit.a1) * hit.inner,
            center + Vec2::angled(hit.a1) * hit.outer,
        ],
        stroke,
    );
}

fn sibling_colors(
    ctx: &DrawCtx<'_>,
    ids: &[NodeId],
    parent: Option<Color32>,
    circular: bool,
) -> Vec<Color32> {
    if ctx.settings.ring_color != crate::settings::RingColor::Automatic {
        return ids
            .iter()
            .map(|&id| {
                ctx.settings
                    .ring_color
                    .override_color(ctx.tree.node(id), ctx.tree.scanned_at_unix)
                    .unwrap_or_else(theme::DIR)
            })
            .collect();
    }
    if parent.is_none() && circular {
        // Top ring: same palette as the contents list, so swatches match wedges.
        let items: Vec<(&str, bool)> = ids
            .iter()
            .map(|&id| {
                let n = ctx.tree.node(id);
                (n.name.as_str(), n.is_dir)
            })
            .collect();
        return theme::sibling_palette(&items);
    }
    let mut out = Vec::with_capacity(ids.len());
    for (i, &id) in ids.iter().enumerate() {
        let n = ctx.tree.node(id);
        let mut avoid: Vec<Color32> = Vec::with_capacity(3);
        if let Some(&prev) = out.last() {
            avoid.push(prev);
        }
        let c = if let Some(p) = parent {
            // A limited palette needs a different fill on either side of the border.
            if theme::ChartPalette::active() != theme::ChartPalette::Default {
                avoid.push(p);
            }
            theme::color_child_of(p, i, &avoid)
        } else if n.is_dir {
            avoid.extend(out.iter().copied().take(2));
            theme::color_for_adjacent(&n.name, true, i, &avoid)
        } else {
            theme::color_for_adjacent(&n.name, false, i, &avoid)
        };
        out.push(c);
    }
    out
}

/// Keep the unshown tail in the denominator and reserve sibling slots before
/// descending. A deep first branch cannot consume the remaining top-level arcs.
#[allow(clippy::too_many_arguments)]
fn paint_children(
    ctx: &DrawCtx<'_>,
    parent: NodeId,
    depth: usize,
    max_depth: usize,
    start: f32,
    span: f32,
    hole: f32,
    ring_w: f32,
    center: Pos2,
    parent_color: Option<Color32>,
    min_sweep: f32,
    budget: usize,
    mesh: &mut Mesh,
    hits: &mut Vec<ArcHit>,
) {
    if depth >= max_depth || hits.len() >= budget || span < min_sweep * 0.5 || ring_w <= RING_GAP {
        return;
    }
    let tree = ctx.tree;
    let kids = child_ids(ctx, parent);
    if kids.is_empty() {
        return;
    }
    let slots = budget - hits.len();
    let cap = (if depth == 0 { MAX_TOP } else { 16 }).min(slots);
    let size = |id: &NodeId| tree.node(*id).size(ctx.mode) as u128;
    let prefix = &kids[..cap.min(kids.len())];
    let prefix_sum = prefix.iter().map(size).sum::<u128>();
    let total = if prefix.len() == kids.len() {
        prefix_sum
    } else if ctx.filter.is_active() {
        prefix_sum + kids[prefix.len()..].iter().map(size).sum::<u128>()
    } else {
        size(&parent).max(prefix_sum)
    };
    if total == 0 {
        return;
    }
    let threshold = if depth == 0 {
        min_sweep
    } else {
        (min_sweep * (hole + ring_w * 1.5) / (hole + ring_w * 0.5).max(1.)).max(min_sweep)
    };
    let sweep = |v: u128| (v as f64 / total as f64 * span as f64) as f32;
    let mut visible = Vec::with_capacity(prefix.len());
    let mut other = total - prefix_sum;
    for &id in prefix {
        let value = size(&id);
        if sweep(value) < threshold {
            other += value;
        } else {
            visible.push(id);
        }
    }
    if sweep(other) >= threshold && visible.len() == slots {
        if let Some(last) = visible.pop() {
            other += size(&last);
        }
    }
    let colors = sibling_colors(ctx, &visible, parent_color, depth == 0);
    let rest = sweep(other) >= threshold;
    let mut a = start;
    let gap = if visible.len() < 2 {
        0.
    } else if depth == 0 {
        SIBLING_GAP
    } else {
        SIBLING_GAP * 0.6
    };
    let inner = hole + depth as f32 * ring_w;
    let outer = inner + ring_w - RING_GAP;
    let shade = match depth {
        _ if ctx.settings.ring_color == crate::settings::RingColor::ModifiedAge
            || theme::ChartPalette::active() != theme::ChartPalette::Default =>
        {
            1.
        }
        0 => 1.,
        1 => 0.88,
        2 => 0.78,
        _ => 0.70,
    };
    for (i, (&id, &color)) in visible.iter().zip(&colors).enumerate() {
        let length = sweep(size(&id));
        let a0 = a + gap * 0.5;
        let a1 = a + length - gap * 0.5;
        a += length;
        if a1 <= a0 {
            continue;
        }
        let tint = Color32::from_rgb(
            (color.r() as f32 * shade) as u8,
            (color.g() as f32 * shade) as u8,
            (color.b() as f32 * shade) as u8,
        );
        push_segment(mesh, hits, center, inner, outer, a0, a1, tint, Some(id));
        if tree.node(id).is_dir && depth + 1 < max_depth {
            let reserved = visible.len() - i - 1 + usize::from(rest);
            paint_children(
                ctx,
                id,
                depth + 1,
                max_depth,
                a0,
                a1 - a0,
                hole,
                ring_w,
                center,
                Some(tint),
                min_sweep,
                budget - reserved,
                mesh,
                hits,
            );
        }
    }
    if rest && a < start + span {
        push_segment(
            mesh,
            hits,
            center,
            inner,
            outer,
            a,
            start + span,
            crate::theme::DIR(),
            None,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn push_segment(
    mesh: &mut Mesh,
    hits: &mut Vec<ArcHit>,
    center: Pos2,
    inner: f32,
    outer: f32,
    a0: f32,
    a1: f32,
    color: Color32,
    id: Option<NodeId>,
) {
    push_segment_mesh(mesh, center, inner, outer, a0, a1, color);
    let mut hit = ArcHit {
        label_bounds: None,
        color,
        id,
        inner,
        outer,
        a0,
        a1,
    };
    if id.is_some() {
        hit.label_bounds = arc_label_bounds(center, &hit);
    }
    hits.push(hit);
}

pub(crate) fn push_segment_mesh(
    mesh: &mut Mesh,
    center: Pos2,
    inner: f32,
    outer: f32,
    a0: f32,
    a1: f32,
    color: Color32,
) {
    let sweep = (a1 - a0).abs();
    let steps = ((sweep * outer / PX_PER_STEP).ceil() as usize).clamp(4, 72);

    for i in 0..steps {
        let t0 = i as f32 / steps as f32;
        let t1 = (i + 1) as f32 / steps as f32;
        let aa = a0 + sweep * t0;
        let ab = a0 + sweep * t1;
        let p0 = center + Vec2::angled(aa) * outer;
        let p1 = center + Vec2::angled(ab) * outer;
        let p2 = center + Vec2::angled(ab) * inner;
        let p3 = center + Vec2::angled(aa) * inner;
        let idx = mesh.vertices.len() as u32;
        mesh.colored_vertex(p0, color);
        mesh.colored_vertex(p1, color);
        mesh.colored_vertex(p2, color);
        mesh.colored_vertex(p3, color);
        mesh.add_triangle(idx, idx + 1, idx + 2);
        mesh.add_triangle(idx, idx + 2, idx + 3);
    }
}

/// Find the widest horizontal caption wholly inside the annular sector.
/// Check the nearest point separately: four valid corners can straddle the hole.
fn arc_label_bounds(center: Pos2, hit: &ArcHit) -> Option<egui::Rect> {
    let mid = (hit.inner + hit.outer) * 0.5;
    if hit.outer - hit.inner < 29. || mid * (hit.a1 - hit.a0) < 61. {
        return None;
    }
    let anchor = center + Vec2::angled((hit.a0 + hit.a1) * 0.5) * mid;
    let bounds = |width| egui::Rect::from_center_size(anchor, Vec2::new(width, 20.));
    let fits = |width| {
        let r = bounds(width).expand(4.);
        r.distance_to_pos(center) >= hit.inner
            && [
                r.left_top(),
                r.left_bottom(),
                r.right_top(),
                r.right_bottom(),
            ]
            .into_iter()
            .all(|p| point_in_arc(p, center, hit))
    };
    if !fits(34.) {
        return None;
    }
    let (mut lo, mut hi) = (34., 174.);
    for _ in 0..8 {
        let width = (lo + hi) * 0.5;
        if fits(width) {
            lo = width;
        } else {
            hi = width;
        }
    }
    Some(bounds(lo.floor()))
}

fn point_in_arc(pos: Pos2, center: Pos2, hit: &ArcHit) -> bool {
    let d = pos - center;
    let r = d.length();
    if r < hit.inner || r > hit.outer {
        return false;
    }
    let mut a = d.angle();
    let a0 = hit.a0;
    let mut a1 = hit.a1;
    while a < a0 {
        a += std::f32::consts::TAU;
    }
    while a1 < a0 {
        a1 += std::f32::consts::TAU;
    }
    a <= a1 + 1e-4
}

fn is_ancestor(tree: &space_core::SpaceTree, mut node: NodeId, candidate: NodeId) -> bool {
    while let Some(parent) = tree.node(node).parent {
        if parent == candidate {
            return true;
        }
        node = parent;
    }
    false
}

#[cfg(test)]
mod label_tests {
    use super::*;
    #[test]
    fn label_bounds_avoid_hole_edges_and_thin_arcs() {
        let center = Pos2::new(332., 334.);
        let mut hit = ArcHit {
            label_bounds: None,
            id: Some(NodeId(1)),
            color: Color32::GOLD,
            inner: 80.,
            outer: 152.,
            a0: -1.57,
            a1: -1.5,
        };
        assert!(arc_label_bounds(center, &hit).is_none());
        hit.a1 = hit.a0 + 2.;
        for angle in 0..32 {
            hit.a0 = angle as f32 * 0.2 - 1.57;
            hit.a1 = hit.a0 + 2.;
            let r = arc_label_bounds(center, &hit).unwrap();
            for i in 0..=10 {
                for j in 0..=4 {
                    let p =
                        r.min + egui::vec2(r.width() * i as f32 / 10., r.height() * j as f32 / 4.);
                    assert!(point_in_arc(p, center, &hit));
                }
            }
        }
        hit.outer = 101.;
        assert!(arc_label_bounds(center, &hit).is_none());
        assert_eq!(theme::ink_on(Color32::BLACK), Color32::WHITE);
        assert_eq!(theme::ink_on(Color32::WHITE), Color32::BLACK);
    }
}
