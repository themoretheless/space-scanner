//! Cascade (icicle): stacked horizontal bands by depth, width ∝ size, cached layout geometry.

use egui::{pos2, FontId, Rect, Sense, Stroke, Ui, Vec2};
use space_core::NodeId;

use crate::theme;
use crate::views::{child_ids, CascadeBand, DrawCtx, GeomCache, GeomKey, ViewAction};

pub fn draw(ui: &mut Ui, ctx: &mut DrawCtx<'_>) -> ViewAction {
    let mut action = ViewAction::none();
    let tree = ctx.tree;
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, theme::PANEL());

    if rect.width() < 16. || rect.height() < 24. {
        return action;
    }
    let max_depth = (ctx.cascade_depth as usize).clamp(2, 8);
    let max_row_h = ((rect.height() - 8.0) / max_depth as f32).max(24.0);
    let row_h = ctx
        .cascade_row_height
        .clamp(24.0, 64.0)
        .min(max_row_h)
        .max(24.0);

    let key = GeomKey::new(
        ctx,
        rect,
        super::Geometry::Bands(max_depth, row_h.round() as u16),
    );

    let need_rebuild = match ctx.geom.as_ref() {
        Some(GeomCache::Cascade { key: k, .. }) => *k != key,
        _ => true,
    };

    if need_rebuild {
        let mut bands = Vec::new();
        let focus_rect = Rect::from_min_size(
            pos2(rect.left() + 4.0, rect.top() + 4.0),
            Vec2::new(rect.width() - 8.0, row_h - 4.0),
        );
        bands.push(CascadeBand {
            id: ctx.focus,
            rect: focus_rect,
            depth: 0,
            color: theme::PANEL_2(),
        });
        layout_children(
            ctx,
            ctx.focus,
            focus_rect,
            theme::PANEL_2(),
            1,
            max_depth,
            row_h,
            &mut bands,
        );
        *ctx.geom = Some(GeomCache::Cascade { key, bands });
    }

    let Some(GeomCache::Cascade { bands, .. }) = ctx.geom.as_ref() else {
        return action;
    };

    if bands.len() == 1 && ctx.filter.is_active() && child_ids(ctx, ctx.focus).is_empty() {
        super::empty_filter_prompt(ui, rect, &mut action);
        return action;
    }

    let t_hov = if theme::reduce_motion() { 0.0 } else { 0.14 };
    let t_sel = if theme::reduce_motion() { 0.0 } else { 0.18 };
    for band in bands {
        let node = tree.node(band.id);
        let color = if band.depth == 0 {
            theme::PANEL_2()
        } else if theme::ChartPalette::active() != theme::ChartPalette::Default {
            band.color
        } else {
            theme::PANEL().lerp_to_gamma(band.color, 1.0 - band.depth as f32 * 0.08)
        };
        let is_hov = ctx.hovered == Some(band.id);
        let is_sel = ctx.selected == Some(band.id) || ctx.selected_set.contains(&band.id);
        let queued = ctx.review.contains(&band.id);
        let hov_t =
            ui.ctx()
                .animate_bool_with_time(ui.id().with(("cas_hov", band.id.0)), is_hov, t_hov);
        let sel_t =
            ui.ctx()
                .animate_bool_with_time(ui.id().with(("cas_sel", band.id.0)), is_sel, t_sel);
        let draw = band.rect.shrink(1.0);
        painter.rect_filled(draw, 3.0, color);
        if hov_t > 0.01 {
            painter.rect_filled(
                draw,
                3.0,
                crate::theme::ACCENT().gamma_multiply(hov_t * 0.14),
            );
        }
        painter.rect_stroke(
            draw,
            3.0,
            Stroke::new(
                1.0 + sel_t + hov_t * 0.8,
                if sel_t > 0.05 || hov_t > 0.05 {
                    crate::theme::ACCENT()
                        .gamma_multiply(((70.0 + sel_t * 170.0 + hov_t * 120.0) / 255.0).min(1.0))
                } else {
                    theme::BG()
                },
            ),
            egui::StrokeKind::Inside,
        );

        let label_width = draw.width() - if queued { 34. } else { 16. };
        if label_width > 24. {
            let ink = theme::ink_on(color);
            let layout = |text| {
                let mut job = egui::text::LayoutJob::simple_singleline(
                    text,
                    FontId::proportional(theme::type_scale::caption()),
                    ink,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(label_width);
                painter.layout_job(job)
            };
            let label = layout(crate::i18n::node_label(node).into_owned());
            let size = layout(if band.depth == 0 && node.parent.is_some() {
                crate::tr!(
                    "{}  ·  click to go up",
                    crate::i18n::bytes(node.size(ctx.mode))
                )
            } else {
                crate::i18n::bytes(node.size(ctx.mode))
            });
            let both = label.size().y + size.size().y;
            let show_size = !size.elided && both <= draw.height() - 2.;
            let height = if show_size { both } else { label.size().y };
            let origin = draw.left_center() + Vec2::new(8., -height / 2.);
            if show_size {
                painter.galley(origin + Vec2::new(0., label.size().y), size, ink);
            }
            if height <= draw.height() {
                painter.galley(origin, label, ink);
            }
        }

        if queued && draw.width() >= 21. && draw.height() >= 21. {
            super::queue_badge(&painter, draw.right_center() - Vec2::new(10., 0.));
        }
        let resp = ui.interact(band.rect, ui.id().with(("cas", band.id.0)), Sense::click());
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
            band.id,
            ctx.mode,
            ctx.selected == Some(band.id) || ctx.selected_set.contains(&band.id),
        );
        if resp.clicked() {
            super::click_map_node(
                ctx.tree,
                band.id,
                ctx.focus,
                ui.input(|i| i.modifiers.command || i.modifiers.ctrl),
                ui.input(|i| i.modifiers.shift),
                &mut action,
            );
        }
        if resp.double_clicked() {
            super::double_click_map_node(ctx.tree, band.id, &mut action);
        }
        let in_q = ctx.review.contains(&band.id);
        super::node_context_menu(&resp, ctx.tree, band.id, in_q, &mut action);
        if resp.hovered() {
            action.hover = Some(band.id);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            resp.on_hover_ui(|ui| super::node_hover_ui(ui, ctx, band.id, false));
        }
    }

    action
}

// Preserve the space occupied by hidden bands instead of shifting or stretching siblings.
fn band_rect(parent: Rect, row_h: f32, start: u128, end: u128, total: u128) -> Option<Rect> {
    let edge = |offset: u128| {
        parent.left() + parent.width() * (offset.min(total) as f64 / total.max(1) as f64) as f32
    };
    let x = edge(start);
    let right = edge(end) - 2.0;
    (right - x >= 4.0).then(|| {
        Rect::from_min_size(
            pos2(x, parent.top() + row_h),
            Vec2::new(right - x, row_h - 4.),
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn layout_children(
    ctx: &DrawCtx<'_>,
    parent: NodeId,
    parent_rect: Rect,
    parent_color: egui::Color32,
    depth: usize,
    max_depth: usize,
    row_h: f32,
    out: &mut Vec<CascadeBand>,
) {
    if depth >= max_depth {
        return;
    }
    let kids = child_ids(ctx, parent);
    if kids.is_empty() {
        return;
    }
    let total = kids
        .iter()
        .map(|id| u128::from(ctx.tree.node(*id).size(ctx.mode)))
        .sum::<u128>();
    let mut offset = 0;

    let mut prev_color: Option<egui::Color32> = None;
    for (i, &id) in kids.iter().take(64).enumerate() {
        let start = offset;
        offset += u128::from(ctx.tree.node(id).size(ctx.mode));
        let Some(r) = band_rect(parent_rect, row_h, start, offset, total) else {
            continue;
        };
        let node = ctx.tree.node(id);
        let mut avoid = vec![parent_color];
        if let Some(p) = prev_color {
            avoid.push(p);
        }
        let color = theme::color_for_adjacent(&node.name, node.is_dir, i, &avoid);
        prev_color = Some(color);
        out.push(CascadeBand {
            id,
            rect: r,
            depth,
            color,
        });
        if node.is_dir && r.width() > 22.0 {
            layout_children(ctx, id, r, color, depth + 1, max_depth, row_h, out);
        }
    }
}

#[test]
fn thin_bands_do_not_steal_width_or_create_inverted_hit_boxes() {
    let parent = Rect::from_min_size(pos2(30., 4.), Vec2::new(100., 28.));
    for i in 0..60 {
        assert!(band_rect(parent, 32., i, i + 1, 1000).is_none());
    }
    let last = band_rect(parent, 32., 60, 1000, 1000).unwrap();
    assert_eq!((last.left(), last.right()), (36., 128.));
    assert!(band_rect(parent, 32., 0, 0, 0).is_none());
    assert_eq!(band_rect(parent, 32., 0, 6, 100).unwrap().width(), 4.);
}
