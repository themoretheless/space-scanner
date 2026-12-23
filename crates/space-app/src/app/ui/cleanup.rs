//! Quick Clean: simple goal-oriented disk cleanup screen.

use std::path::PathBuf;

use eframe::egui::{self, Align, Layout, RichText};

use super::Density;
use crate::app::{Mode, SpaceApp};
use crate::downloads::DownloadKind;
use crate::i18n::t;
use crate::icons::{self, Icon};
use crate::junk_panel::{self, JunkGroup};
use crate::theme::metrics::{S2, S3, S4};
use crate::theme::type_scale;
use crate::theme::{ACCENT, BG, BORDER, DANGER, MUTED, PANEL, SAFE, TEXT};
use crate::volumes;
use crate::widgets::{caption, divider, empty_state, format_age, meter, page_column, secondary};

impl SpaceApp {
    pub(super) fn cleanup_page(&mut self, ctx: &egui::Context, d: Density) {
        let margin = if d == Density::Narrow { S3 } else { S4 };
        let mut rescan = false;
        let mut open_rules = false;
        let mut open_tm = false;
        let mut open_folders = false;
        let mut reveal: Option<PathBuf> = None;
        let mut delete_now_findings: Option<Vec<space_clean::Finding>> = None;
        let mut delete_now_download: Option<crate::app::BasketItem> = None;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG()).inner_margin(egui::Margin {
                left: margin as i8,
                right: margin as i8,
                top: 12,
                bottom: 12,
            }))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("quick_clean_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        page_column(ui, f32::INFINITY, |ui| {
                            ui.add_space(4.0);
                            self.quick_clean_header_card(ui, &mut rescan, &mut open_rules);
                            ui.add_space(S3);

                            if let Some(err) = &self.junk.error {
                                ui.label(RichText::new(err).color(DANGER()));
                                ui.add_space(S2);
                            }

                            if let Some(report) = self.junk.report() {
                                if !report.skipped_roots.is_empty() {
                                    let skipped_id = ui.id().with("junk_skipped_expanded");
                                    let mut open = ui.data(|d| d.get_temp::<bool>(skipped_id)).unwrap_or(false);
                                    let arrow = if open { "▾" } else { "▸" };
                                    let label = crate::tr!(
                                        "Skipped / inaccessible ({})",
                                        report.skipped_roots.len()
                                    );
                                    let resp = ui
                                        .add(
                                            egui::Button::new(
                                                crate::widgets::caption(format!("{arrow} {label}"))
                                                    .color(DANGER()),
                                            )
                                            .frame(false)
                                            .min_size(egui::vec2(24.0, 24.0)),
                                        )
                                        .on_hover_text(t(
                                            "Paths skipped during quick clean scan due to permissions or safety rules.",
                                        ));
                                    if resp.has_focus() {
                                        crate::theme::paint_focus_ring(ui.painter(), resp.rect);
                                    }
                                    if resp.clicked() {
                                        open = !open;
                                        ui.data_mut(|d| d.insert_temp(skipped_id, open));
                                    }
                                    if open {
                                        egui::ScrollArea::vertical()
                                            .id_salt("junk_skipped_list")
                                            .max_height(100.0)
                                            .show(ui, |ui| {
                                                for path in &report.skipped_roots {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(path)
                                                                .monospace()
                                                                .size(crate::theme::type_scale::caption())
                                                                .color(MUTED()),
                                                        )
                                                        .truncate(),
                                                    );
                                                }
                                            });
                                    }
                                    ui.add_space(S2);
                                }
                            }

                            if self.quick_clean_lanes(ui, d) {
                                // The Automatic section hides report-only rules.
                                self.rules.section = crate::rules_panel::Section::Manual;
                                self.rules.category = None;
                                open_rules = true;
                            }

                            junk_panel::draw_group_card(
                                ui,
                                &mut self.junk,
                                JunkGroup::Safe,
                                &mut reveal,
                                &mut delete_now_findings,
                            );
                            if self.junk.group_stats(JunkGroup::Safe).0 > 0 {
                                ui.add_space(S3);
                            }

                            let downloads_shown =
                                !self.downloads.items().is_empty() || self.downloads.loading;
                            self.downloads_card(ui, &mut reveal, &mut delete_now_download);
                            if downloads_shown {
                                ui.add_space(S3);
                            }

                            junk_panel::draw_group_card(
                                ui,
                                &mut self.junk,
                                JunkGroup::Review,
                                &mut reveal,
                                &mut delete_now_findings,
                            );
                            if let Some(findings) = delete_now_findings {
                                let items = findings
                                    .iter()
                                    .map(crate::app::SpaceApp::basket_item_from_finding)
                                    .collect();
                                self.request_delete_direct(
                                    items,
                                    space_clean::DeleteMethod::Permanent,
                                );
                            }
                            if let Some(item) = delete_now_download {
                                self.request_delete_direct(
                                    vec![item],
                                    space_clean::DeleteMethod::Permanent,
                                );
                            }
                            if self.junk.group_stats(JunkGroup::Review).0 > 0 {
                                ui.add_space(S3);
                            }

                            let (ro_count, _) = self.junk.report_only_stats();
                            if self.snapshots_card(ui) {
                                open_tm = true;
                            }

                            let all_empty = !self.junk.loading
                                && !self.downloads.loading
                                && !self.junk.has_cleanable_items()
                                && ro_count == 0
                                && self.downloads.items().is_empty();
                            if all_empty {
                                empty_state(
                                    ui,
                                    "Nothing to clean right now.",
                                    "Caches and temporary folders are already clean. Open Folders to inspect large files.",
                                );
                                ui.add_space(S3);
                                ui.vertical_centered(|ui| {
                                    if ui.add(secondary("Browse folders")).clicked() {
                                        open_folders = true;
                                    }
                                });
                            }
                            ui.add_space(S4);
                        });
                    });
            });

        if rescan {
            self.start_quick_clean_scan();
        }
        if open_rules {
            self.open_rules_panel();
        }
        if open_tm {
            self.open_tm_panel();
        }
        if open_folders {
            self.mode = Mode::Explore;
        }
        if let Some(path) = reveal {
            crate::widgets::reveal_in_os(&path);
        }
    }

    /// Three lanes: what is safe, what is worth a look, what is only shown.
    /// Returns true when "Review in Rules" was clicked.
    fn quick_clean_lanes(&mut self, ui: &mut egui::Ui, d: Density) -> bool {
        if self.junk.report().is_none() {
            return false;
        }
        let safe = self.junk.lane_rows(Some(JunkGroup::Safe));
        let review = self.junk.lane_rows(Some(JunkGroup::Review));
        let listed = self.junk.lane_rows(None);
        let downloads = (self.downloads.items().len(), self.downloads.total_bytes());
        if safe.is_empty() && review.is_empty() && listed.is_empty() && downloads.0 == 0 {
            return false;
        }
        let mut open_rules = false;
        let mut toggle: Option<(JunkGroup, String, bool)> = None;
        let mut focus: Option<(JunkGroup, String)> = None;
        let mut downloads_all: Option<bool> = None;
        let total = |rows: &[junk_panel::LaneRow]| {
            rows.iter().map(|r| r.bytes).fold(0u64, u64::saturating_add)
        };
        // (title, hint, color, group, rows, total bytes)
        type Lane<'a> = (
            &'a str,
            &'a str,
            egui::Color32,
            Option<JunkGroup>,
            &'a [junk_panel::LaneRow],
            u64,
        );
        let lanes: [Lane; 3] = [
            (
                "WITHOUT RISK",
                "Selected right away",
                SAFE(),
                Some(JunkGroup::Safe),
                &safe,
                total(&safe),
            ),
            (
                "WORTH A LOOK",
                "You decide",
                ACCENT(),
                Some(JunkGroup::Review),
                &review,
                total(&review).saturating_add(downloads.1),
            ),
            (
                "ONLY SHOWN",
                "Your data, never removed",
                MUTED(),
                None,
                &listed,
                total(&listed),
            ),
        ];
        let columns = if d == Density::Narrow { 1 } else { 3 };
        ui.columns(columns, |cols| {
            for (i, (title, hint, color, group, rows, bytes)) in lanes.into_iter().enumerate() {
                let ui = &mut cols[i % columns];
                egui::Frame::new()
                    .fill(PANEL())
                    .stroke(egui::Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::same(S3 as i8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(caption(title).color(color).strong());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if bytes > 0 {
                                    ui.label(RichText::new(crate::i18n::bytes(bytes)).strong());
                                }
                            });
                        });
                        ui.label(caption(hint));
                        ui.add_space(S2);
                        let empty = rows.is_empty()
                            && !(group == Some(JunkGroup::Review) && downloads.0 > 0);
                        if empty {
                            ui.label(caption("Nothing here"));
                        }
                        let row = |ui: &mut egui::Ui,
                                   check: Option<(bool, bool)>,
                                   name: &str,
                                   count: usize,
                                   bytes: u64|
                         -> (bool, bool) {
                            let (mut toggled, mut clicked) = (false, false);
                            ui.horizontal(|ui| {
                                if let Some((on, partial)) = check {
                                    let mut value = on;
                                    let response = ui.add(
                                        egui::Checkbox::without_text(&mut value)
                                            .indeterminate(partial),
                                    );
                                    response.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::WidgetType::Checkbox,
                                            true,
                                            on,
                                            name,
                                        )
                                    });
                                    toggled = response.changed();
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(crate::i18n::bytes(bytes)).color(TEXT()),
                                    );
                                    ui.label(caption(crate::i18n::count(count, "item")));
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        clicked = ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(name).color(TEXT()),
                                                )
                                                .frame(false)
                                                .truncate(),
                                            )
                                            .on_hover_text(t("Show the items below"))
                                            .clicked();
                                    });
                                });
                            });
                            (toggled, clicked)
                        };
                        for r in rows {
                            let name = t(&junk_panel::cat_title(&r.category)).to_owned();
                            let check = group.map(|_| {
                                (
                                    r.selected == r.count,
                                    r.selected > 0 && r.selected < r.count,
                                )
                            });
                            let (toggled, clicked) = row(ui, check, &name, r.count, r.bytes);
                            if let Some(g) = group {
                                if toggled {
                                    toggle = Some((g, r.category.clone(), r.selected < r.count));
                                }
                                if clicked {
                                    focus = Some((g, r.category.clone()));
                                }
                            }
                        }
                        if group == Some(JunkGroup::Review) && downloads.0 > 0 {
                            let sel = self.downloads.selected_count();
                            let (toggled, _) = row(
                                ui,
                                Some((sel == downloads.0, sel > 0 && sel < downloads.0)),
                                t("Downloads"),
                                downloads.0,
                                downloads.1,
                            );
                            if toggled {
                                downloads_all = Some(sel < downloads.0);
                            }
                        }
                        if group.is_none() && !rows.is_empty() {
                            ui.add_space(S2);
                            open_rules |= ui
                                .add(secondary("Review in Rules"))
                                .on_hover_text(t(
                                    "Open the Rules window to inspect list-only findings",
                                ))
                                .clicked();
                        }
                    });
                ui.add_space(S3);
            }
        });
        if let Some((group, category, on)) = toggle {
            self.junk.set_category_selected(group, &category, on);
        }
        if let Some((group, category)) = focus {
            self.junk.focus_category(group, &category);
        }
        if let Some(on) = downloads_all {
            self.downloads.set_all(on);
        }
        open_rules
    }

    fn quick_clean_header_card(
        &mut self,
        ui: &mut egui::Ui,
        rescan: &mut bool,
        open_rules: &mut bool,
    ) {
        let mut cancel = false;
        let home = crate::downloads::user_folders().map(|(path, _)| path.as_path());
        let primary_vol = volumes::home_volume(&self.volumes, home);
        let found_total = self
            .junk
            .total_cleanable_bytes()
            .saturating_add(self.downloads.total_bytes());
        let selected_total = self.basket_bytes();
        let selected_len = self.basket_len();
        let scanning = self.junk.loading || self.downloads.loading;

        egui::Frame::new()
            .fill(PANEL())
            .stroke(egui::Stroke::new(1.0_f32, BORDER()))
            .corner_radius(10)
            .inner_margin(egui::Margin::same(S4 as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                if let Some(vol) = primary_vol {
                    ui.horizontal(|ui| {
                        icons::show(ui, Icon::Disk, 18.0, ACCENT());
                        let title = if vol.total == 0 && home == Some(vol.mount.as_path()) {
                            t("Home folder")
                        } else {
                            &vol.name
                        };
                        ui.label(RichText::new(title).size(type_scale::lead()).strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if vol.total > 0 {
                                ui.label(caption(crate::tr!(
                                    "{} free of {}",
                                    crate::i18n::bytes(vol.available),
                                    crate::i18n::bytes(vol.total)
                                )));
                            } else if self.volumes_loading {
                                ui.spinner();
                            }
                        });
                    });
                    if vol.total > 0 {
                        ui.add_space(6.0);
                        let frac = vol.used() as f32 / vol.total.max(1) as f32;
                        meter(ui, frac, ACCENT(), 5.0);
                    }
                    ui.add_space(S3);
                    divider(ui);
                    ui.add_space(S3);
                }

                ui.horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        if scanning {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    RichText::new(t("Looking through caches, logs and temp…"))
                                        .size(type_scale::lead())
                                        .strong(),
                                );
                            });
                            let p = &self.junk.progress;
                            let elapsed = self
                                .junk
                                .scan_started
                                .map(|s| s.elapsed().as_secs())
                                .unwrap_or(0);
                            let stage = if p.rules_total == 0 {
                                t("Loading rules…").to_string()
                            } else {
                                crate::tr!("Scanning {}/{} rules", p.rules_done, p.rules_total)
                            };
                            ui.label(caption(crate::tr!(
                                "{} · {} ({}) · {}s",
                                stage,
                                crate::i18n::bytes(p.bytes_found),
                                p.findings_found,
                                elapsed
                            )));
                        } else {
                            let label = if !self.review.is_empty() {
                                t("Selected across tabs")
                            } else if selected_len > 0 {
                                t("Ready to clean")
                            } else {
                                t("Cleanup candidates")
                            };
                            ui.label(caption(label));
                            ui.horizontal_wrapped(|ui| {
                                let headline = if selected_len > 0 {
                                    selected_total
                                } else {
                                    found_total
                                };
                                let amount=ui.label(
                                    RichText::new(crate::i18n::bytes(headline))
                                        .size(type_scale::display())
                                        .strong()
                                        .color(if selected_len > 0 { ACCENT() } else { TEXT() }),
                                );
                                if selected_len>0 {
                                    amount.on_hover_ui(|ui| {
                                        ui.label(t("Checked in each section before combining paths"));
                                        super::source_breakdown(ui,
                                            (self.junk.selected_count(),self.junk.selected_bytes()),
                                            (self.downloads.selected_count(),self.downloads.selected_bytes()),
                                            (self.review.len(),self.review_bytes()));
                                        ui.label(caption(t("The basket counts each path once and includes a folder’s contents in its total.")));
                                    });
                                }
                                if selected_len > 0
                                    && (found_total > selected_total || !self.review.is_empty())
                                {
                                    ui.label(caption(crate::tr!(
                                        "· Quick clean found {}",
                                        crate::i18n::bytes(found_total)
                                    )));
                                }
                            });
                        }
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(secondary("Rules…"))
                            .on_hover_text(t("Turn individual rules on or off"))
                            .clicked()
                        {
                            *open_rules = true;
                        }
                        if scanning {
                            if ui.add(secondary("Cancel")).clicked() {
                                cancel = true;
                            }
                        } else if ui.add_enabled(!self.busy, secondary("Refresh")).clicked() {
                            *rescan = true;
                        }
                    });
                });

                if self.junk.loading {
                    ui.add_space(S2);
                    let p = &self.junk.progress;
                    let fraction = if p.roots_total > 0 {
                        p.roots_done as f32 / p.roots_total as f32
                    } else if p.rules_total > 0 {
                        p.rules_done as f32 / p.rules_total as f32
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(fraction.clamp(0.0, 1.0))
                            .desired_width(ui.available_width())
                            .animate(p.rules_total == 0),
                    );
                    if !p.current_path.as_os_str().is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(p.current_path.display().to_string())
                                    .size(type_scale::caption())
                                    .monospace()
                                    .color(MUTED()),
                            )
                            .truncate(),
                        );
                    }
                }
            });
        if cancel {
            self.cancel_quick();
        }
    }

    fn downloads_card(
        &mut self,
        ui: &mut egui::Ui,
        reveal: &mut Option<PathBuf>,
        delete_now: &mut Option<crate::app::BasketItem>,
    ) {
        if self.downloads.items().is_empty() {
            if self.downloads.loading {
                egui::Frame::new()
                    .fill(PANEL())
                    .stroke(egui::Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::same(S4 as i8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new(t("Downloads")).strong());
                            ui.label(caption("Scanning ~/Downloads…"));
                        });
                    });
            }
            return;
        }

        let total_count = self.downloads.items().len();
        let total_bytes = self.downloads.total_bytes();
        let selected_count = self.downloads.selected_count();
        let has_installers = self.downloads.has_installers();
        let mut open = self.downloads.open;
        let mut jump = self.downloads.jump;
        let mut toggle_all = None;
        let mut select_installers = false;
        let mut toggle_item: Option<(usize, bool)> = None;

        junk_panel::group_card(
            ui,
            t("Downloads"),
            t("Installers (.dmg, .pkg) and large files in ~/Downloads"),
            t("Check"),
            ACCENT(),
            t("Review files before moving to Trash"),
            total_count,
            total_bytes,
            selected_count,
            &mut open,
            |on| toggle_all = Some(on),
            |ui| {
                if has_installers {
                    ui.horizontal(|ui| {
                        ui.label(caption(
                            "Files in Downloads are never preselected automatically.",
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(secondary("Select installers (.dmg, .pkg)"))
                                .clicked()
                            {
                                select_installers = true;
                            }
                        });
                    });
                    ui.add_space(6.0);
                }

                ui.spacing_mut().item_spacing.y = 2.0;
                for (index, item) in self.downloads.items().iter().enumerate() {
                    let mut checked = self.downloads.is_selected(index);
                    let kind_text = match (item.kind, item.is_dir) {
                        (DownloadKind::Installer, _) => t("Installer"),
                        (DownloadKind::LargeItem, true) => t("Large folder"),
                        (DownloadKind::LargeItem, false) => t("Large file"),
                    };
                    let meta = match item.age_secs {
                        Some(secs) => format!("{kind_text} · {}", format_age(secs)),
                        None => kind_text.to_owned(),
                    };

                    let row = ui.horizontal(|ui| {
                        if ui.checkbox(&mut checked, "").changed() {
                            toggle_item = Some((index, checked));
                        }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let name_resp = ui
                                .add(
                                    egui::Label::new(RichText::new(&item.name).color(TEXT()))
                                        .truncate(),
                                )
                                .on_hover_text(item.path.display().to_string());
                            name_resp.context_menu(|ui| {
                                if ui
                                    .button(
                                        RichText::new(t("Delete permanently…"))
                                            .color(crate::theme::DANGER()),
                                    )
                                    .clicked()
                                {
                                    *delete_now = Some(crate::app::BasketItem {
                                        path: item.path.clone(),
                                        bytes: item.bytes,
                                        is_dir: item.is_dir,
                                        origin: crate::app::BasketOrigin::Download,
                                    });
                                    ui.close_menu();
                                }
                                if ui.button(t("Show in Finder")).clicked() {
                                    *reveal = Some(item.path.clone());
                                    ui.close_menu();
                                }
                            });
                            ui.label(caption(meta));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(caption("Finder"))
                                        .frame(false)
                                        .min_size(egui::vec2(0.0, 24.0)),
                                )
                                .on_hover_text(t("Show in Finder"))
                                .clicked()
                            {
                                *reveal = Some(item.path.clone());
                            }
                            ui.label(
                                RichText::new(crate::i18n::bytes(item.bytes))
                                    .monospace()
                                    .size(type_scale::mono())
                                    .color(if checked { ACCENT() } else { TEXT() }),
                            );
                        });
                    });
                    if jump.target == Some(index) {
                        jump.show(ui, row.response.rect);
                    }
                }
            },
        );
        self.downloads.jump = jump;
        self.downloads.open = open;
        if let Some(on) = toggle_all {
            self.downloads.set_all(on);
        }
        if select_installers {
            self.downloads.select_installers();
        }
        if let Some((idx, on)) = toggle_item {
            self.downloads.set_selected(idx, on);
        }
    }

    fn snapshots_card(&self, ui: &mut egui::Ui) -> bool {
        let tm_n = self.tm_snapshots.iter().filter(|s| s.is_tm()).count();
        if tm_n == 0 {
            return false;
        }
        let mut open = false;
        egui::Frame::new()
            .fill(PANEL())
            .stroke(egui::Stroke::new(1.0_f32, BORDER()))
            .corner_radius(10)
            .inner_margin(egui::Margin::same(S4 as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(t("Local Time Machine snapshots"))
                                    .size(type_scale::lead())
                                    .strong(),
                            );
                            ui.label(
                                RichText::new(crate::tr!("{} local snapshots", tm_n))
                                    .size(type_scale::caption())
                                    .color(ACCENT()),
                            );
                        });
                        ui.label(caption(
                            "Snapshots hold disk space that never appears as ordinary files. Deleting old Time Machine copies can release it.",
                        ));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(secondary("Manage snapshots…")).clicked() {
                            open = true;
                        }
                    });
                });
            });
        open
    }
}
