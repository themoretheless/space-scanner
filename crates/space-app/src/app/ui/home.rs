//! Home: one answer to "how full is the disk and what can I free", with a
//! card per kind of finding that leads into Quick clean or Folders.

use eframe::egui::{self, Align, Layout, RichText};

use super::Density;
use crate::app::{Mode, SpaceApp};
use crate::i18n::t;
use crate::junk_panel::JunkGroup;
use crate::theme::metrics::{S2, S3, S4};
use crate::theme::type_scale;
use crate::theme::{ACCENT, BG, BORDER, MUTED, PANEL, PANEL_2, SAFE, TEXT};
use crate::volumes;
use crate::widgets::{caption, page_column, primary, secondary};

/// What the home page shows, gathered once per frame from app state.
struct HomeFacts {
    volume: Option<(String, u64, u64)>,
    scanning: bool,
    safe: (usize, u64),
    review: (usize, u64),
    largest: Vec<(String, u64)>,
    folder: Option<(String, u64)>,
}

impl SpaceApp {
    fn home_facts(&self) -> HomeFacts {
        let home = crate::downloads::user_folders().map(|(path, _)| path.as_path());
        let volume = volumes::home_volume(&self.volumes, home)
            .filter(|vol| vol.total > 0)
            .map(|vol| (vol.name.clone(), vol.available, vol.total));
        let group = |g| {
            let (n, bytes, _, _) = self.junk.group_stats(g);
            (n, bytes)
        };
        let downloads = (self.downloads.items().len(), self.downloads.total_bytes());
        let review = group(JunkGroup::Review);
        let (largest, folder) = match &self.tree {
            Some(tree) => {
                let root = tree.root;
                let rows = tree
                    .children(root)
                    .iter()
                    .map(|&id| tree.node(id))
                    .filter(|node| node.is_dir && !node.synthetic)
                    .take(4)
                    .map(|node| (node.name.clone(), node.size(self.size_mode)))
                    .collect();
                let top = tree.node(root);
                (
                    rows,
                    Some((tree.root_path.clone(), top.size(self.size_mode))),
                )
            }
            None => (Vec::new(), None),
        };
        HomeFacts {
            volume,
            scanning: self.junk.loading || self.downloads.loading,
            safe: group(JunkGroup::Safe),
            review: (review.0 + downloads.0, review.1.saturating_add(downloads.1)),
            largest,
            folder,
        }
    }

    pub(super) fn home_page(&mut self, ctx: &egui::Context, d: Density) {
        let facts = self.home_facts();
        let margin = if d == Density::Narrow { S3 } else { S4 };
        let mut go: Option<Mode> = None;
        let mut select_safe = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG()).inner_margin(egui::Margin {
                left: margin as i8,
                right: margin as i8,
                top: 16,
                bottom: 16,
            }))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("home_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        page_column(ui, 1040.0, |ui| {
                            headline(ui, &facts, &mut go, &mut select_safe);
                            ui.add_space(S4);
                            cards(ui, &facts, d, &mut go, &mut select_safe);
                        });
                    });
            });
        if select_safe {
            self.junk.set_group_selected(JunkGroup::Safe, true);
        }
        if let Some(mode) = go {
            self.set_mode(mode);
        }
    }
}

fn headline(ui: &mut egui::Ui, f: &HomeFacts, go: &mut Option<Mode>, select_safe: &mut bool) {
    let free_label = match f.volume {
        Some((ref name, available, total)) => {
            ui.label(caption(name.clone()));
            crate::tr!(
                "{} free of {}",
                crate::i18n::bytes(available),
                crate::i18n::bytes(total)
            )
        }
        None => t("Home folder").to_owned(),
    };
    ui.label(
        RichText::new(free_label)
            .size(type_scale::display() * 1.35)
            .strong()
            .color(TEXT()),
    );
    ui.add_space(S2);
    ui.horizontal_wrapped(|ui| {
        if f.scanning {
            ui.spinner();
            ui.label(RichText::new(t("Looking through caches, logs and temp…")).color(MUTED()));
        } else if f.safe.1 > 0 {
            ui.label(
                RichText::new(crate::tr!(
                    "{} can be freed without risk: apps rebuild these files themselves.",
                    crate::i18n::bytes(f.safe.1)
                ))
                .color(TEXT()),
            );
        } else {
            ui.label(RichText::new(t("Nothing to clean without checking first.")).color(MUTED()));
        }
    });
    if let Some((_, available, total)) = f.volume {
        ui.add_space(S3);
        disk_bar(ui, available, total, f.safe.1.saturating_add(f.review.1));
    }
    ui.add_space(S3);
    ui.horizontal_wrapped(|ui| {
        if f.safe.1 > 0
            && ui
                .add(primary(&crate::tr!(
                    "Free {}",
                    crate::i18n::bytes(f.safe.1)
                )))
                .on_hover_text(t(
                    "Select every safe finding and open Quick clean to review it",
                ))
                .clicked()
        {
            *select_safe = true;
            *go = Some(Mode::Clean);
        }
        if ui.add(secondary("See what takes space")).clicked() {
            *go = Some(Mode::Explore);
        }
    });
}

/// Used space, then what cleanup could return, then free space.
fn disk_bar(ui: &mut egui::Ui, available: u64, total: u64, freeable: u64) {
    let used = total.saturating_sub(available);
    let freeable = freeable.min(used);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 12.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 6.0, PANEL_2());
    let w = rect.width() / total.max(1) as f32;
    let kept = egui::Rect::from_min_size(rect.min, egui::vec2(w * (used - freeable) as f32, 12.0));
    p.rect_filled(kept, 6.0, MUTED());
    let back = egui::Rect::from_min_size(
        egui::pos2(kept.right(), rect.top()),
        egui::vec2(w * freeable as f32, 12.0),
    );
    p.rect_filled(back, 0.0, ACCENT());
    resp.on_hover_text(crate::tr!(
        "Used {} · can be freed {} · free {}",
        crate::i18n::bytes(used),
        crate::i18n::bytes(freeable),
        crate::i18n::bytes(available)
    ));
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        let legend = [
            (
                MUTED(),
                crate::tr!("Used {}", crate::i18n::bytes(used - freeable)),
            ),
            (
                ACCENT(),
                crate::tr!("Can be freed {}", crate::i18n::bytes(freeable)),
            ),
            (
                PANEL_2(),
                crate::tr!("Free space {}", crate::i18n::bytes(available)),
            ),
        ];
        for (i, (color, label)) in legend.into_iter().enumerate() {
            if i == 1 && freeable == 0 {
                continue;
            }
            let (dot, _) = ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
            ui.painter().rect_filled(dot, 2.0, color);
            ui.label(caption(label));
            ui.add_space(S2);
        }
    });
}

fn cards(
    ui: &mut egui::Ui,
    f: &HomeFacts,
    d: Density,
    go: &mut Option<Mode>,
    select_safe: &mut bool,
) {
    let columns = if d == Density::Narrow { 1 } else { 3 };
    let gap = S3;
    let width = (ui.available_width() - gap * (columns - 1) as f32) / columns as f32;
    let card = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
        egui::Frame::new()
            .fill(PANEL())
            .stroke(egui::Stroke::new(1.0_f32, BORDER()))
            .corner_radius(12)
            .inner_margin(egui::Margin::same(S4 as i8))
            .show(ui, |ui| {
                ui.set_width(width - 2.0 * S4 - 2.0);
                ui.vertical(|ui| {
                    ui.set_min_height(170.0);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    add(ui);
                });
            });
    };
    let amount =
        |ui: &mut egui::Ui, kicker: &str, color, bytes: Option<u64>, title: &str, text: String| {
            ui.label(
                RichText::new(t(kicker))
                    .size(type_scale::caption())
                    .strong()
                    .color(color),
            );
            match bytes {
                Some(bytes) => {
                    ui.label(
                        RichText::new(crate::i18n::bytes(bytes))
                            .size(type_scale::display())
                            .strong(),
                    );
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(caption(t("Checking…")));
                    });
                }
            }
            ui.label(RichText::new(t(title)).strong());
            if bytes.is_some() {
                ui.label(caption(text));
            }
        };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
        card(ui, &mut |ui| {
            amount(
                ui,
                "WITHOUT RISK",
                SAFE(),
                (!f.scanning).then_some(f.safe.1),
                "Caches, logs and temporary files",
                crate::tr!(
                    "{}. Apps recreate them when needed.",
                    crate::i18n::count(f.safe.0, "item")
                ),
            );
            if f.safe.1 > 0 && ui.add(secondary("Clean")).clicked() {
                *select_safe = true;
                *go = Some(Mode::Clean);
            }
        });
        card(ui, &mut |ui| {
            amount(
                ui,
                "WORTH A LOOK",
                ACCENT(),
                (!f.scanning).then_some(f.review.1),
                "Developer data and downloads",
                crate::tr!(
                    "{}. Usually not needed — decide group by group.",
                    crate::i18n::count(f.review.0, "item")
                ),
            );
            if f.review.1 > 0 && ui.add(secondary("Decide by group")).clicked() {
                *go = Some(Mode::Clean);
            }
        });
        card(ui, &mut |ui| match &f.folder {
            Some((path, bytes)) => {
                ui.label(
                    RichText::new(t("LARGEST FOLDERS"))
                        .size(type_scale::caption())
                        .strong()
                        .color(MUTED()),
                );
                ui.label(
                    RichText::new(crate::i18n::bytes(*bytes))
                        .size(type_scale::display())
                        .strong(),
                );
                ui.add(egui::Label::new(RichText::new(path).strong()).truncate());
                for (name, size) in &f.largest {
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(caption(name.clone())).truncate());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(caption(crate::i18n::bytes(*size)));
                        });
                    });
                }
                if ui.add(secondary("Show on the map")).clicked() {
                    *go = Some(Mode::Explore);
                }
            }
            None => {
                ui.label(
                    RichText::new(t("YOUR FILES"))
                        .size(type_scale::caption())
                        .strong()
                        .color(MUTED()),
                );
                ui.label(RichText::new(t("Large files only you can judge")).strong());
                ui.label(caption(t(
                    "Scan a folder to see what takes the most space.",
                )));
                if ui.add(secondary("Scan a folder")).clicked() {
                    *go = Some(Mode::Explore);
                }
            }
        });
    });
}
