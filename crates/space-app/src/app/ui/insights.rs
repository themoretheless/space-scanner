//! File type shares use the whole focus as the denominator, including
//! grouped small files and the tail omitted by the configured result cap.
use crate::{
    i18n::{bytes, t},
    theme,
    widgets::{caption, empty_state},
};
use eframe::egui::{self, Align, Layout, Sense};
use std::f32::consts::{FRAC_PI_2, TAU};

impl crate::app::SpaceApp {
    pub(super) fn comparison_controls(&mut self, ui: &mut egui::Ui, count: usize) {
        if ui
            .checkbox(&mut self.largest.siblings, t("Same folder only"))
            .changed()
        {
            self.invalidate_largest();
            self.schedule_largest();
            return;
        }
        if let Some(checked) = &self.largest.checked {
            ui.label(caption(crate::tr!(
                "BLAKE3 · {} checked · {} groups · {} skipped",
                checked.checked,
                checked.groups.len(),
                checked.skipped
            )));
            if ui.small_button(t("Show candidates")).clicked() {
                self.largest.set_checked(None);
            }
            return;
        }
        let warning = if self.largest.siblings {
            "Same folder and byte length. Names may differ. Symbolic links are skipped."
        } else {
            "Only name and size match. Symbolic links are skipped."
        };
        ui.label(caption(warning).color(theme::ACCENT()));
        if self.jobs.comparing.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(caption(t("Comparing contents…")));
                if ui.small_button(t("Cancel")).clicked() {
                    self.cancel_comparison();
                }
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        } else if ui.add_enabled(count >= 2 && !self.cache_offline && !self.busy,
            egui::Button::new(t("Check listed contents")))
            .on_hover_text(t(
                "Read candidate pairs locally and show only matching BLAKE3 hashes. This does not select files for removal.",
            ))
            .clicked()
        {
            self.compare_candidates();
        }
    }
}

pub(super) fn bucket_label(index: usize) -> &'static str {
    t([
        "Under 1 MiB",
        "1 to <10 MiB",
        "10 to <100 MiB",
        "100 MiB to <1 GiB",
        "1 to <10 GiB",
        "10 GiB and up",
    ][index])
}

pub(super) fn size_chart(ui: &mut egui::Ui, h: &crate::largest_files::Histogram) -> Option<usize> {
    let mut chosen = None;
    let peak = h.counts.iter().copied().max().unwrap_or_default();
    egui::ScrollArea::vertical()
        .id_salt("size_chart")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(caption(t(
                "Bar length shows file count. Choose a range to see its files.",
            )));
            ui.add_space(6.);
            for (i, &count) in h.counts.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(count > 0, egui::Button::new(bucket_label(i)).frame(false))
                        .clicked()
                    {
                        chosen = Some(i);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let amount = bytes(h.bytes[i].min(u64::MAX as u128) as u64);
                        ui.label(caption(format!("{count} · {amount}")).monospace());
                    });
                });
                let (track, response) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 10.), Sense::click());
                let label = crate::tr!("{} files", count);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        count > 0,
                        format!("{} · {label}", bucket_label(i)),
                    )
                });
                ui.painter().rect_filled(track, 3., theme::PANEL_2());
                if count > 0 {
                    let mut fill = track;
                    fill.max.x = fill.min.x + (track.width() * count as f32 / peak as f32).max(2.);
                    ui.painter().rect_filled(fill, 3., theme::ACCENT());
                    if response.clicked() {
                        chosen = Some(i);
                    }
                }
                response.on_hover_text(label);
                ui.add_space(8.);
            }
        });
    chosen
}

type TypeRow = (String, u64, u64);
const SLICES: usize = 6;

fn shares(types: &[TypeRow], focus: u64) -> (u128, u128) {
    let total = types
        .iter()
        .map(|r| r.1 as u128)
        .sum::<u128>()
        .max(focus as u128);
    let other = total - types.iter().take(SLICES).map(|r| r.1 as u128).sum::<u128>();
    (total, other)
}

pub(super) fn extension_chart(
    ui: &mut egui::Ui,
    types: &[TypeRow],
    focus: u64,
    filter: &mut Option<String>,
) {
    let (total, other) = shares(types, focus);
    let colors = theme::sibling_palette(
        &types
            .iter()
            .take(SLICES)
            .map(|row| (row.0.as_str(), true))
            .collect::<Vec<_>>(),
    );
    egui::ScrollArea::vertical()
        .id_salt("insight_types_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if types.is_empty() {
                empty_state(
                    ui,
                    "No file types found",
                    "Select a folder with files to inspect extensions.",
                );
                return;
            }
            if total > 0 {
                let radius = (ui.available_width() * 0.3).min(49.);
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), radius * 2. + 12.),
                    Sense::hover(),
                );
                let mut mesh = egui::Mesh::default();
                let mut offset = 0u128;
                let angle = |value: u128| (value as f64 / total as f64) as f32 * TAU - FRAC_PI_2;
                let mut segment = |value: u128, color| {
                    if value > 0 {
                        crate::views::push_segment_mesh(
                            &mut mesh,
                            rect.center(),
                            radius * 0.56,
                            radius,
                            angle(offset),
                            angle(offset + value),
                            color,
                        );
                        offset += value;
                    }
                };
                for (row, &color) in types.iter().zip(&colors) {
                    segment(row.1 as u128, color);
                }
                segment(other, theme::MUTED());
                ui.painter().add(mesh);
                if other > 0 {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(6.);
                        ui.colored_label(theme::MUTED(), "●");
                        ui.label(caption(crate::tr!(
                            "Other and unlisted: {}",
                            format!("{:.1}%", percent(other, total))
                        )));
                    });
                }
            }
            for (i, (ext, size, count)) in types.iter().enumerate() {
                let active = filter.as_ref() == Some(ext);
                let label = if ext.is_empty() {
                    t("(no ext)").to_owned()
                } else {
                    format!(".{ext}")
                };
                ui.horizontal(|ui| {
                    ui.add_space(6.);
                    ui.colored_label(colors.get(i).copied().unwrap_or_else(theme::MUTED), "●");
                    let w = (ui.available_width() * 0.35).max(28.);
                    if ui
                        .add_sized(
                            [w, 24.],
                            egui::Button::new(&label)
                                .selected(active)
                                .frame(active)
                                .truncate(),
                        )
                        .on_hover_text(format!("{} · {}", label, crate::tr!("{} files", count)))
                        .clicked()
                    {
                        *filter = (!active).then(|| ext.clone());
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(6.);
                        ui.label(caption(bytes(*size)).monospace());
                        ui.label(caption(format!("{:.1}%", percent(*size as u128, total))));
                    });
                });
            }
        });
}

fn percent(n: u128, total: u128) -> f64 {
    if total == 0 {
        0.
    } else {
        100. * n as f64 / total as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_type_chart_has_percentages_and_bounds_long_extensions() {
        let _guard = crate::app::UI_GLOBALS_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let ctx = egui::Context::default();
        let types = vec![("example".repeat(20), 75, 2), ("".into(), 25, 1)];
        let mut filter = None;
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(250., 440.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    extension_chart(ui, &types, 100, &mut filter);
                });
            },
        );
        assert!(out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Mesh(mesh) if mesh.vertices.len()>48)));
        for label in ["75.0%", "25.0%"] {
            assert!(out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label && s.clip_rect.contains(t.pos))));
        }
        for (ext, name) in [
            ("", "README"),
            ("verylongextension", "pic.VERYLONGEXTENSION"),
        ] {
            let mut filter = crate::views::ViewFilter::default();
            filter.ext = Some(ext.into());
            assert!(filter.matches(name, false, 1));
            assert!(!filter.matches("x.txt", false, 1));
        }
    }

    #[test]
    fn pie_includes_both_grouped_files_and_results_below_the_cap() {
        let rows = vec![("x".into(), 10, 1); 8];
        assert_eq!(shares(&rows, 100), (100, 40));
        assert_eq!(shares(&rows[..3], 100), (100, 70));
        assert_eq!(shares(&rows, 0), (80, 20));
        assert_eq!(shares(&[], 0), (0, 0));
        assert_eq!(percent(0, 0), 0.);
        assert_eq!(percent(20, 80), 25.);
        assert_eq!(
            shares(&vec![("x".into(), u64::MAX, 1); 8], 0).0,
            8 * u64::MAX as u128
        );
    }
}
