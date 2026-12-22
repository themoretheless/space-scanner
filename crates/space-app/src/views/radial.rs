//! Orbital bubbles with LOD (top N children), cached layout geometry.

use egui::{Align2, FontId, Sense, Stroke, Ui, Vec2};

use crate::theme::{self, ACCENT, MUTED, TEXT};
use crate::views::{child_ids, truncate, DrawCtx, GeomCache, GeomKey, RadialBubble, ViewAction};

const MAX_NODES: usize = 36;

fn review_mark(queued: bool, covered: bool) -> Option<(crate::widgets::CheckVisual, &'static str)> {
    use crate::widgets::CheckVisual;
    if queued {
        Some((CheckVisual::Checked, "In basket"))
    } else if covered {
        Some((CheckVisual::CoveredByParent, "Parent in basket"))
    } else {
        None
    }
}

/// Reserve space for the whole rectangular hit target, including hover growth.
fn hit_box(pos: egui::Pos2, r: f32) -> egui::Rect {
    egui::Rect::from_center_size(pos, Vec2::splat((2.4 * r).max(24.0)))
}

fn orbit_layout(rect: egui::Rect, hub: f32, count: usize) -> (Vec<egui::Pos2>, f32) {
    let center = rect.center();
    let radius = rect.width().min(rect.height()) * 0.5 - 4.;
    let room = radius - hub;
    for visible in (1..=count.min(MAX_NODES)).rev() {
        let mut best = (Vec::new(), 0.0_f32);
        for rings in 1..=3.min(visible) {
            let mut points: Vec<egui::Pos2> = Vec::with_capacity(visible);
            let mut half = 60.0_f32;
            let mut remaining = visible;
            // Allocate slots in proportion to the circumference of each orbit.
            for ring in (1..=rings).rev() {
                let distance = hub + room * (ring as f32 - 0.5) / rings as f32;
                let sum = ring as f32 * (hub + room * 0.5 * ring as f32 / rings as f32);
                let n = if ring == 1 {
                    remaining
                } else {
                    ((remaining as f32 * distance / sum).round() as usize)
                        .clamp(1, remaining - (ring - 1))
                };
                remaining -= n;
                for i in 0..n {
                    let angle = (i as f32 + 0.5 * ((rings - ring) % 2) as f32)
                        * std::f32::consts::TAU
                        / n as f32
                        - std::f32::consts::FRAC_PI_2;
                    let pos = center + Vec2::angled(angle) * distance;
                    let dist = |p: egui::Pos2| (pos.x - p.x).abs().max((pos.y - p.y).abs());
                    half = half.min(radius - dist(center)).min(dist(center) - hub);
                    for &prev in &points {
                        half = half.min(dist(prev) * 0.5);
                    }
                    points.push(pos);
                }
            }
            let usable = half - 1.5;
            if usable >= 12. && usable > best.1 {
                best = (points, usable);
            }
        }
        if best.1 > 0. {
            return (best.0, best.1 / 1.2);
        }
    }
    (Vec::new(), 0.)
}

fn place_caption(
    rect: egui::Rect,
    bubble: &RadialBubble,
    size: Vec2,
    occupied: &mut Vec<egui::Rect>,
) -> Option<egui::Pos2> {
    let offset = bubble.r * 1.2 + 4.;
    let dy = Vec2::new(0., offset + size.y / 2.);
    let dx = Vec2::new(offset + size.x / 2., 0.);
    for delta in [dy, -dy, dx, -dx] {
        let bounds = egui::Rect::from_center_size(bubble.pos + delta, size);
        if rect.contains_rect(bounds)
            && !occupied
                .iter()
                .any(|other| other.intersects(bounds.expand(1.0)))
        {
            occupied.push(bounds);
            return Some(bounds.min);
        }
    }
    None
}

fn empty_reason(denied: bool, has_children: bool) -> &'static str {
    if has_children {
        "Enlarge the map to show circles"
    } else if denied {
        "Access denied"
    } else {
        "No indexed items in this folder"
    }
}

pub fn draw(ui: &mut Ui, ctx: &mut DrawCtx<'_>) -> ViewAction {
    let mut action = ViewAction::none();
    let tree = ctx.tree;
    let focus = ctx.focus;
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let painter = ui.painter_at(rect);

    let key = GeomKey::new(
        ctx,
        rect,
        super::Geometry::Circles(
            crate::i18n::get(),
            crate::i18n::byte_unit(),
            ui.ctx().pixels_per_point().to_bits(),
        ),
    );

    let need_rebuild = match ctx.geom.as_ref() {
        Some(GeomCache::Radial { key: k, .. }) => *k != key,
        _ => true,
    };

    if need_rebuild {
        let center = rect.center();
        let kids = child_ids(ctx, focus);
        let max_size = kids
            .iter()
            .map(|id| tree.node(*id).size(ctx.mode))
            .max()
            .unwrap_or(1)
            .max(1);

        let orbit_r = rect.width().min(rect.height()) * 0.32;
        let center_r = (orbit_r * 0.38).clamp(22., 72.);
        let (positions, max_bubble) = orbit_layout(rect, center_r, kids.len());
        let show = positions.len();
        let parent_color = theme::PANEL_2();
        let ring_ids: Vec<_> = kids.iter().copied().take(show).collect();
        let mut colors = Vec::with_capacity(ring_ids.len());
        for (i, &id) in ring_ids.iter().enumerate() {
            let node = tree.node(id);
            let mut avoid = vec![parent_color];
            if let Some(&prev) = colors.last() {
                avoid.push(prev);
            }
            colors.push(theme::color_for_adjacent(
                &node.name,
                node.is_dir,
                i,
                &avoid,
            ));
        }
        if colors.len() >= 2 {
            let first = colors[0];
            let prev = colors[colors.len() - 2];
            let last_i = colors.len() - 1;
            let last_id = ring_ids[last_i];
            let nlast = tree.node(last_id);
            colors[last_i] = theme::color_for_adjacent(
                &nlast.name,
                nlast.is_dir,
                last_i,
                &[parent_color, prev, first],
            );
        }

        let mut bubbles = Vec::with_capacity(ring_ids.len());
        for (i, &id) in ring_ids.iter().enumerate() {
            let node = tree.node(id);
            let ratio = (node.size(ctx.mode) as f32 / max_size as f32)
                .sqrt()
                .clamp(0.15, 1.0);
            let r = ((0.3 + 0.7 * ratio) * max_bubble.min(48.)).max(10.);
            let pos = positions[i];
            let color = colors.get(i).copied().unwrap_or(parent_color);
            bubbles.push(RadialBubble {
                id,
                pos,
                r,
                color,
                label: None,
            });
        }

        let mut occupied: Vec<_> = bubbles.iter().map(|b| hit_box(b.pos, b.r)).collect();
        occupied.push(hit_box(center, center_r));
        for (i, bubble) in bubbles.iter_mut().enumerate() {
            if bubble.r < 22. && i >= 10 {
                continue;
            }
            let node = tree.node(bubble.id);
            let galley = painter.layout_no_wrap(
                format!(
                    "{} {}",
                    truncate(&crate::i18n::node_label(node), 14),
                    crate::i18n::bytes(node.size(ctx.mode))
                ),
                FontId::proportional(theme::type_scale::caption()),
                TEXT(),
            );
            bubble.label =
                place_caption(rect, bubble, galley.size(), &mut occupied).map(|pos| (pos, galley));
        }
        *ctx.geom = Some(GeomCache::Radial {
            key,
            bubbles,
            center,
            orbit_r,
            center_r,
        });
    }

    let Some(GeomCache::Radial {
        bubbles,
        center,
        orbit_r,
        center_r,
        ..
    }) = ctx.geom.as_ref()
    else {
        return action;
    };

    if bubbles.is_empty() {
        let node = tree.node(focus);
        if !node.children.is_empty() && ctx.filter.is_active() && child_ids(ctx, focus).is_empty() {
            super::empty_filter_prompt(ui, rect, &mut action);
            return action;
        }
        let reason = empty_reason(node.permission_denied, !node.children.is_empty());
        let message = egui::Rect::from_center_size(
            rect.center() - Vec2::new(0., 14.),
            Vec2::new(rect.width(), 34.),
        );
        ui.put(
            message,
            egui::Label::new(egui::RichText::new(crate::i18n::t(reason)).color(MUTED())).wrap(),
        );
        if let Some(parent) = node.parent {
            let button = egui::Rect::from_center_size(
                rect.center() + Vec2::new(0., 23.),
                Vec2::new(rect.width().min(156.), 30.),
            );
            if ui
                .put(button, egui::Button::new(crate::i18n::t("Up one folder")))
                .clicked()
            {
                action.navigate = Some(parent);
            }
        }
        return action;
    }

    let center = *center;
    let orbit_r = *orbit_r;
    let center_r = *center_r;
    let focus_node = tree.node(focus);

    for i in 1..=3 {
        let r = orbit_r * (0.45 + i as f32 * 0.22);
        painter.circle_stroke(
            center,
            r,
            Stroke::new(1.0_f32, theme::BORDER().gamma_multiply(0.6)),
        );
    }

    painter.circle_filled(center, center_r, theme::PANEL_2());
    painter.circle_stroke(center, center_r, Stroke::new(2.0_f32, ACCENT()));
    let hub_line = |text: String, y: f32, size: f32, color| {
        let mut job =
            egui::text::LayoutJob::simple_singleline(text, FontId::proportional(size), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(center_r * 1.65);
        let galley = painter.layout_job(job);
        let label = Align2::CENTER_CENTER.anchor_size(center + Vec2::new(0., y), galley.size());
        painter.galley(label.min, galley, color);
    };
    if center_r < 30. {
        hub_line(
            focus_node.name.clone(),
            0.,
            theme::type_scale::caption(),
            TEXT(),
        );
    } else {
        let dy = theme::type_scale::body() * 0.7;
        hub_line(
            focus_node.name.clone(),
            -dy,
            theme::type_scale::body() + 1.,
            TEXT(),
        );
        let mut size = crate::i18n::bytes(focus_node.size(ctx.mode));
        if focus_node.parent.is_some() {
            size.push_str(" · ↑");
        }
        hub_line(size, dy, theme::type_scale::caption(), MUTED());
    }

    let t_hov = if theme::reduce_motion() { 0.0 } else { 0.16 };
    let t_sel = if theme::reduce_motion() { 0.0 } else { 0.2 };
    let covered =
        !ctx.review.is_empty() && tree.path_to(focus).iter().any(|id| ctx.review.contains(id));
    for bubble in bubbles {
        let id = bubble.id;
        let node = tree.node(id);
        let is_hov = ctx.hovered == Some(id);
        let in_q = ctx.review.contains(&id);
        let mark = review_mark(in_q, covered);
        let is_sel = ctx.selected == Some(id) || ctx.selected_set.contains(&id);
        let hov_t = ui
            .ctx()
            .animate_bool_with_time(ui.id().with(("rad_hov", id.0)), is_hov, t_hov);
        let sel_t = ui
            .ctx()
            .animate_bool_with_time(ui.id().with(("rad_sel", id.0)), is_sel, t_sel);
        let r = bubble.r * (1.0 + hov_t * 0.12);
        painter.circle_filled(bubble.pos, r, bubble.color);
        painter.circle_stroke(
            bubble.pos,
            r,
            Stroke::new(
                1.0 + sel_t * 1.5 + hov_t,
                if sel_t > 0.05 || hov_t > 0.05 {
                    crate::theme::ACCENT()
                        .gamma_multiply(((80.0 + sel_t * 160.0 + hov_t * 120.0) / 255.0).min(1.0))
                } else {
                    theme::BORDER()
                },
            ),
        );

        if let Some((state, _)) = mark {
            let badge = egui::Rect::from_center_size(bubble.pos, Vec2::splat((r * 1.2).min(18.0)));
            painter.rect_filled(badge.expand(1.5), 5.0, theme::PANEL());
            crate::widgets::paint_checkbox(&painter, badge, state, false);
        }

        if let Some((pos, label)) = &bubble.label {
            painter.galley(*pos, label.clone(), TEXT());
        }
        let hit = hit_box(bubble.pos, bubble.r);
        let resp = ui.interact(hit, ui.id().with(("radial", id.0)), Sense::click());
        if resp.has_focus() {
            theme::paint_focus_ring(&painter, hit);
        }
        let mut a11y_name = crate::i18n::node_label(node);
        if let Some((_, label)) = mark {
            a11y_name.to_mut().push_str(" · ");
            a11y_name.to_mut().push_str(crate::i18n::t(label));
        }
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
                tree,
                id,
                focus,
                ui.input(|i| i.modifiers.command || i.modifiers.ctrl),
                ui.input(|i| i.modifiers.shift),
                &mut action,
            );
        }
        if resp.double_clicked() {
            super::double_click_map_node(tree, id, &mut action);
        }
        super::node_context_menu(&resp, tree, id, in_q, &mut action);
        if resp.hovered() {
            action.hover = Some(id);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            resp.on_hover_ui(|ui| super::node_hover_ui(ui, ctx, id, false));
        }
    }

    let center_hit = egui::Rect::from_center_size(center, Vec2::splat((center_r * 2.0).max(24.0)));
    let center_resp = ui.interact(center_hit, ui.id().with("radial-center"), Sense::click());
    if center_resp.has_focus() {
        theme::paint_focus_ring(&painter, center_hit);
    }
    let center_name = focus_node.name.clone();
    center_resp.widget_info(move || {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, center_name.as_str())
    });
    super::describe_node(
        &center_resp,
        ctx.tree,
        focus,
        ctx.mode,
        ctx.selected == Some(focus) || ctx.selected_set.contains(&focus),
    );
    if center_resp.clicked() || center_resp.double_clicked() {
        if let Some(parent) = focus_node.parent {
            action.navigate = Some(parent);
        }
    }
    if center_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    center_resp.on_hover_text(crate::i18n::t("Click to go up"));

    action
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn orbit_hit_areas_and_captions_are_disjoint() {
        for side in [120., 180., 270., 360., 580., 900.] {
            let rect = egui::Rect::from_min_size(egui::pos2(22., 35.), Vec2::splat(side));
            let hub = (side * 0.32 * 0.38).clamp(22., 72.);
            for count in [1, 2, 8, 16, 24, 36, 1000] {
                let (points, max) = orbit_layout(rect, hub, count);
                if side >= 580. {
                    assert_eq!(points.len(), count.min(MAX_NODES));
                }
                let mut occupied = vec![egui::Rect::from_center_size(
                    rect.center(),
                    Vec2::splat(hub * 2.),
                )];
                for &pos in &points {
                    let hit = hit_box(pos, max);
                    assert!(rect.contains_rect(hit));
                    assert!(!occupied.iter().any(|o| o.intersects(hit)));
                    occupied.push(hit);
                }
                for pos in points {
                    let b = RadialBubble {
                        id: space_core::NodeId(1),
                        pos,
                        r: max,
                        color: TEXT(),
                        label: None,
                    };
                    let _ = place_caption(rect, &b, Vec2::new(84., 16.), &mut occupied);
                }
                for (index, r) in occupied.iter().enumerate() {
                    assert!(!occupied[..index].iter().any(|o| o.intersects(*r)));
                }
            }
        }
    }

    #[test]
    fn empty_folders_do_not_mask_permission_or_space_limits() {
        assert_eq!(
            empty_reason(false, false),
            "No indexed items in this folder"
        );
        assert_eq!(empty_reason(true, false), "Access denied");
        assert_eq!(empty_reason(false, true), "Enlarge the map to show circles");
    }

    #[test]
    fn basket_badge_is_separate_from_selection() {
        use crate::widgets::CheckVisual;
        assert_eq!(review_mark(false, false), None);
        assert_eq!(review_mark(true, false).unwrap().0, CheckVisual::Checked);
        assert_eq!(
            review_mark(false, true).unwrap().0,
            CheckVisual::CoveredByParent
        );
    }
}
