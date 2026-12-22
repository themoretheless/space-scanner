//! Disk usage workspace: the size-ranked contents list is the dependable way to
//! navigate, the map explains proportions, details appear only on selection.

use crate::i18n::t;
use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::{self, Align, Color32, Layout, RichText, Sense};
use space_core::{NodeId, SizeMode, SpaceTree as Tree};

use super::Density;
use crate::app::caches::{TreeRow, MAX_TREE_ROWS};
use crate::app::SpaceApp;
use crate::icons::{self, Icon};
use crate::review;
use crate::theme::metrics::{APP_BAR_H, S2, S3, S4, SIDE_W, TREE_INDENT, TREE_W};
use crate::theme::type_scale;
use crate::theme::{ACCENT, BG, BORDER, MUTED, PANEL, PANEL_2, TEXT};
use crate::views::{self, DrawCtx, ViewMode};
use crate::widgets::{
    badge, block, caption, count_noun, danger_secondary, divider, empty_state, ghost,
    paint_checkbox, primary, secondary, segmented, stat, text_width, CheckVisual,
};

impl SpaceApp {
    pub(super) fn usage_page(&mut self, ctx: &egui::Context, d: Density) {
        if self.choosing_target || (self.tree.is_none() && self.scan.is_none() && !self.busy) {
            self.scan_page(ctx);
            return;
        }
        if self.tree.is_none() {
            egui::CentralPanel::default().show(ctx, |ui| self.scan_wait(ui));
            return;
        }
        let split = d != Density::Narrow;
        if split {
            egui::SidePanel::left("contents")
                .exact_width(
                    if d == Density::Medium
                        && !(self.settings.modified_column && self.settings.extension_column)
                    {
                        320.0
                    } else {
                        TREE_W
                    },
                )
                .resizable(false)
                .frame(
                    egui::Frame::new()
                        .fill(PANEL())
                        .stroke(egui::Stroke::new(1.0_f32, BORDER())),
                )
                .show(ctx, |ui| self.contents(ui));
        }
        if self.selected.is_some() {
            if d == Density::Wide {
                egui::SidePanel::right("details")
                    .exact_width(SIDE_W + 10.0)
                    .resizable(false)
                    .frame(
                        egui::Frame::new()
                            .fill(PANEL())
                            .stroke(egui::Stroke::new(1.0_f32, BORDER()))
                            .inner_margin(egui::Margin::same(S4 as i8 + 2)),
                    )
                    .show(ctx, |ui| self.details(ui));
            } else {
                self.details_drawer(ctx);
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG()))
            .show(ctx, |ui| {
                if !split && !self.compact_map {
                    egui::Frame::new().fill(PANEL()).show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        self.contents(ui);
                    });
                } else {
                    super::Pane::Map.show(ui, |ui| self.map_area(ctx, ui));
                }
            });
    }

    pub(super) fn details_drawer(&mut self, ctx: &egui::Context) {
        // This foreground area otherwise intercepts clicks meant for the dialog.
        if self.selected.is_none() || self.any_modal_open() {
            return;
        }
        let screen = ctx.screen_rect();
        let w = (screen.width() - 2.0 * S3).clamp(240.0, 340.0);
        let top = APP_BAR_H + 48.0 + S3;
        egui::Area::new(egui::Id::new("details_drawer"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(screen.right() - w - S3, top))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL())
                    .stroke(egui::Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::same(S4 as i8 + 2))
                    .shadow(egui::Shadow {
                        offset: [0, 8],
                        blur: 24,
                        spread: 0,
                        color: Color32::from_black_alpha(110),
                    })
                    .show(ui, |ui| {
                        ui.set_width(w - 36.0);
                        egui::ScrollArea::vertical()
                            .max_height((screen.height() - top - S3 - 36.0).max(160.0))
                            .show(ui, |ui| self.details(ui));
                    });
            });
    }

    /// While the first scan runs there is nothing to explore yet.
    pub(super) fn scan_wait(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(72.0);
            let paused=self.scan.as_ref().is_some_and(|s|s.is_paused());
            if !paused{ui.spinner();}
            ui.add_space(S3);
            ui.label(
                RichText::new(if paused{t("Scan paused.")}else{&self.status})
                    .size(type_scale::lead())
                    .color(self.status_color(TEXT())),
            );
            if let Some(p) = &self.progress {
                ui.label(caption(crate::tr!(
                    "{} files · {} so far",
                    p.files_seen,
                    crate::i18n::bytes(p.bytes_seen)
                )));
                if let (Some(rate),Some(mb)) = (p.files_per_second(),p.indexed_mb_per_second()) {
                    ui.label(caption(crate::tr!("{} files/s · {} MB/s indexed",rate.round() as u64,format!("{mb:.1}"))))
                        .on_hover_text(t("Allocated sizes counted per second, including hard links. This is not disk read speed."));
                }
                if p.resumed_dirs>0 {
                    ui.label(caption(crate::tr!("Resumed {} folders",p.resumed_dirs)));
                }
                if let Some(total) = p.expected_items {
                    ui.label(caption(crate::tr!("Previous scan · {} files", total)));
                    if let Some(eta) = p.eta() {
                        ui.label(caption(crate::tr!("About {} s remaining", eta.as_secs())));
                    }
                }
            }
            ui.add_space(S4);
            if ui
                .add(secondary("Cancel scan").min_size(egui::vec2(160.0, 36.0)))
                .clicked()
            {
                self.cancel_folder();
            }
            ui.add_space(S2);
            ui.label(caption(
                "Wrong folder? Cancel, then choose another folder or disk.",
            ));
        });
    }

    // ---------------------------------------------------------------- contents

    fn contents(&mut self, ui: &mut egui::Ui) {
        super::Pane::List.show(ui, |ui| self.contents_body(ui));
    }

    fn contents_body(&mut self, ui: &mut egui::Ui) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let focus = self.focus;
        let mode = self.size_mode;
        let Some(focus_node) = tree.try_node(focus) else {
            return;
        };
        let folder_size = focus_node.size(mode);

        egui::TopBottomPanel::bottom("contents_footer")
            .frame(
                egui::Frame::new()
                    .fill(PANEL())
                    .inner_margin(egui::Margin::symmetric(S4 as i8, S3 as i8))
                    .stroke(egui::Stroke::new(1.0_f32, BORDER())),
            )
            .show_inside(ui, |ui| {
                if self.from_cache || self.cache_offline {
                    ui.horizontal_wrapped(|ui| {
                        if self.cache_offline {
                            badge(
                                ui,
                                "Offline disk",
                                crate::theme::MUTED(),
                                crate::app::volume_watch::NOTICE,
                            );
                        } else if self.cache_stale {
                            badge(
                                ui,
                                "Out of date",
                                crate::theme::DANGER(),
                                "Saved result is older than your cache limit — files may have changed. Rescan to refresh.",
                            );
                        } else {
                            badge(
                                ui,
                                "Saved result",
                                ACCENT(),
                                "Opened from cache — files may have changed. Rescan to refresh.",
                            );
                        }
                        if !self.cache_offline
                            && !self.busy
                            && self.scan.is_none()
                            && ui
                                .add(crate::widgets::ghost("Rescan"))
                                .on_hover_text(format!("{} ({})",t("Scan again now"),self.settings.bindings.label(crate::app::Shortcut::Rescan)))
                                .clicked()
                        {
                            self.rescan_current();
                        }
                    });
                    ui.add_space(4.0);
                }
                ui.add(egui::Label::new(caption(crate::tr!(
                    "Indexed {} items · {}",
                    tree.item_count,
                    crate::i18n::bytes(tree.total_size_mode(mode))
                )))
                .truncate());
                if !self.review.is_empty(){
                    let summary=crate::tr!("From Folders · {} · {}",count_noun(self.review.len(),"item"),crate::i18n::bytes(self.review_bytes()));
                    ui.add(egui::Label::new(caption(&summary).color(ACCENT())).truncate()).on_hover_text(summary);
                }
                if let Some(gap) = self.scan_gap_label() {
                    let hint = t("Unindexed disk usage can include permissions, snapshots and filesystem accounting");
                    if cfg!(target_os = "macos") {
                        if ui.add(egui::Button::new(caption(gap).color(ACCENT())).frame(false))
                            .on_hover_text(hint).clicked() {
                            self.open_tm_panel();
                        }
                    } else {
                        ui.label(caption(gap)).on_hover_text(hint);
                    }
                }
                if let Some(depth)=tree.max_depth {
                    ui.label(caption(crate::tr!("Depth {} · partial totals, folders protected",depth)).color(ACCENT()));
                }
                if tree.skipped_errors > 0 {
                    ui.label(caption(crate::tr!("Partial scan · {} skipped", tree.skipped_errors)).color(crate::theme::DANGER()));
                }
                if !tree.skipped_roots.is_empty() {
                    ui.add_space(2.0);
                    let toggle_label = crate::tr!(
                        "Skipped / inaccessible ({})",
                        tree.skipped_roots.len()
                    );
                    let arrow = if self.skipped_expanded { "▾" } else { "▸" };
                    let resp = ui
                        .add(
                            egui::Button::new(
                                caption(format!("{arrow} {toggle_label}"))
                                    .color(crate::theme::DANGER()),
                            )
                            .frame(false)
                            .min_size(egui::vec2(24.0, 24.0)),
                        )
                        .on_hover_text(t(
                            "Folders that could not be opened due to permissions, exclusion rules, or filesystem boundaries.",
                        ));
                    if resp.has_focus() {
                        crate::theme::paint_focus_ring(ui.painter(), resp.rect);
                    }
                    if resp.clicked() {
                        self.skipped_expanded = !self.skipped_expanded;
                    }
                    if self.skipped_expanded {
                        egui::ScrollArea::vertical()
                            .id_salt("skipped_roots_list")
                            .max_height(110.0)
                            .show(ui, |ui| {
                                for path in &tree.skipped_roots {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(path)
                                                .monospace()
                                                .size(crate::theme::type_scale::caption())
                                                .color(crate::theme::MUTED()),
                                        )
                                        .truncate(),
                                    );
                                }
                            });
                    }
                }
            });

        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 16,
                right: 16,
                top: 14,
                bottom: 10,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    icons::show(ui, Icon::Usage, 16.0, MUTED());
                    ui.label(
                        RichText::new(t("Contents"))
                            .size(type_scale::lead())
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(crate::i18n::bytes(folder_size))
                                .size(type_scale::mono())
                                .monospace()
                                .color(MUTED()),
                        );
                    });
                });
                ui.add_space(S2);
                if let Some(i) = segmented(
                    ui,
                    &["Folder contents", "Insights"],
                    self.show_largest as usize,
                ) {
                    if i == 0 && self.largest.is_loading() {
                        self.cancel_insights()
                    } else {
                        self.show_largest = i == 1;
                    }
                }
                if self.show_largest {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for tab in crate::largest_files::InsightTab::ALL {
                            if ui
                                .selectable_label(self.insight_tab == tab, t(tab.label()))
                                .clicked()
                            {
                                self.insight_tab = tab;
                            }
                        }
                    });
                }
            });
        divider(ui);

        self.schedule_largest();
        let flat = self.show_largest || self.filter.is_active();
        if !flat {
            self.reveal_in_tree(&tree);
        }
        let listing = self.caches.contents_listing(
            &tree,
            focus,
            mode,
            &self.filter,
            &self.expanded,
            flat,
            self.show_largest,
            self.insight_tab,
            &self.largest,
        );
        self.tree_rows = std::rc::Rc::clone(&listing.row_ids);

        // Say what the filter is doing: scope, count, and a way out.
        if self.filter.is_active() || !self.filter_draft.is_empty() {
            egui::Frame::new()
                .fill(PANEL_2())
                .inner_margin(egui::Margin::symmetric(S4 as i8, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let scope = if self.show_largest {
                            t(self.insight_tab.label()).to_string()
                        } else {
                            crate::tr!("in {}", focus_node.name)
                        };
                        ui.add(
                            egui::Label::new(caption(crate::tr!(
                                "{} of {} shown {}",
                                listing
                                    .histogram
                                    .as_ref()
                                    .map_or(listing.ids.len(), |h| h.counts.iter().sum()),
                                listing
                                    .histogram
                                    .as_ref()
                                    .map_or(listing.before, |h| h.indexed),
                                scope
                            )))
                            .truncate(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(ghost("Clear").min_size(egui::vec2(0.0, 24.0)))
                                .clicked()
                            {
                                self.reset_filters();
                            }
                        });
                    });
                });
        }
        if self.show_largest {
            let mut refresh = false;
            ui.horizontal_wrapped(|ui| {
                ui.add_space(S2);
                let gate = if self.largest.minimum == 0 {
                    t("Any size").to_owned()
                } else {
                    format!("≥ {}", crate::i18n::bytes(self.largest.minimum))
                };
                ui.menu_button(gate, |ui| {
                    for mib in [0_u64, 1, 10, 100, 1024, 10240] {
                        let label = if mib == 0 {
                            t("Any size").to_owned()
                        } else {
                            format!("≥ {}", crate::i18n::bytes(mib << 20))
                        };
                        if ui
                            .selectable_value(&mut self.largest.minimum, mib << 20, label)
                            .clicked()
                        {
                            refresh = true;
                            ui.close_menu();
                        }
                    }
                })
                .response
                .on_hover_text(t("Minimum size for all insights in this session"));
                if self.largest.is_loading() {
                    ui.spinner();
                    if ui.small_button(t("Cancel")).clicked() {
                        self.cancel_insights();
                    }
                } else {
                    refresh |= ui
                        .small_button(t("Refresh"))
                        .on_hover_text(t(
                            "Rebuild insights from this scan. Rescan the folder for disk changes.",
                        ))
                        .clicked();
                    if ui
                        .add(ghost("Export CSV…").min_size(egui::vec2(0., 24.)))
                        .clicked()
                    {
                        self.export_insights_csv(&listing);
                    }
                }
            });
            if refresh {
                self.invalidate_largest();
                self.schedule_largest();
                ui.ctx().request_repaint();
                return;
            }
            let limit = self.settings.largest_limit.clamp(10, 500);
            let hint = match self.insight_tab {
                crate::largest_files::InsightTab::Files
                | crate::largest_files::InsightTab::Folders => {
                    crate::tr!("Top {} · up to 8,000 entries", limit)
                }
                crate::largest_files::InsightTab::Sizes => t("Indexed files").to_owned(),
                crate::largest_files::InsightTab::Consumers => {
                    crate::tr!("Top {} · direct contents", limit)
                }
                _ => crate::tr!("Up to {} results", limit),
            };
            ui.label(caption(hint));
            if self.insight_tab == crate::largest_files::InsightTab::Duplicates {
                self.comparison_controls(ui, listing.ids.len());
            }
            if self.insight_tab == crate::largest_files::InsightTab::Consumers {
                ui.horizontal(|ui| {
                    ui.add_space(S4);
                    ui.label(caption("Consumer"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(S4);
                        ui.add_sized([68., 18.], egui::Label::new(caption("Size")));
                        ui.label(caption("Share of folder"));
                    });
                });
                divider(ui);
            }
            if self.insight_tab == crate::largest_files::InsightTab::Sizes {
                if self.largest.data().extensions.truncated {
                    ui.label(caption(t("Sizes cover the first 150,000 entries.")));
                }
                if let Some(hist) = &listing.histogram {
                    if let Some(bucket) = super::insights::size_chart(ui, hist) {
                        self.largest.choose_bucket(Some(bucket));
                    }
                    return;
                }
                if let Some(bucket) = self.largest.bucket {
                    if ui
                        .small_button(crate::tr!(
                            "All sizes · {}",
                            super::insights::bucket_label(bucket)
                        ))
                        .clicked()
                    {
                        self.largest.choose_bucket(None);
                    }
                }
            }
            if self.insight_tab == crate::largest_files::InsightTab::Types {
                if self.largest.data().extensions.truncated {
                    ui.label(caption(t("Types cover the first 150,000 entries.")));
                }
                super::insights::extension_chart(
                    ui,
                    &self.largest.data().types,
                    focus_node.size(mode),
                    &mut self.filter.ext,
                );
                return;
            }
        }

        let review_sets = self.caches.review_sets(&tree, &self.review, mode);
        let mut similar = None;
        let mut open_file = None;
        let scroll_to = std::mem::take(&mut self.tree_scroll);
        let (
            mut pick,
            mut shift_pick,
            mut enter,
            mut reveal,
            mut quick_look_id,
            mut term_id,
            mut queue,
            mut delete_perm,
            mut toggle,
            mut row_hover,
        ) = (None, false, None, None, None, None, None, None, None, None);
        ui.add_space(4.0);
        let scroll_out = if listing.row_ids.is_empty() {
            egui::ScrollArea::vertical()
                .id_salt("contents_list")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    empty_state(
                        ui,
                        if listing.before == 0 {
                            "This folder is empty"
                        } else {
                            "Nothing matches"
                        },
                        if listing.before == 0 {
                            "No indexed items here."
                        } else {
                            "Change or clear the filter."
                        },
                    );
                })
        } else {
            let columns = RowColumns {
                modified: self.settings.modified_column,
                extension: self.settings.extension_column,
            };
            if columns.enabled() {
                columns.header(ui);
            }
            let row_h = self.settings.row_height();
            let spacing = ui.spacing().item_spacing.y;
            let selected_idx =
                scroll_to.and_then(|sel| listing.row_ids.iter().position(|&id| id == sel));
            egui::ScrollArea::vertical()
                .id_salt("contents_list")
                .auto_shrink([false, false])
                .max_height((MAX_TREE_ROWS-2) as f32*row_h)
                .show_rows(ui, row_h - spacing, listing.row_ids.len(), |ui, row_range| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if let Some(idx) = selected_idx {
                        if !row_range.contains(&idx) {
                            let y =
                                ui.min_rect().top() + (idx as f32 - row_range.start as f32) * row_h;
                            let target_rect = egui::Rect::from_min_size(
                                egui::pos2(ui.min_rect().left(), y),
                                egui::vec2(ui.available_width().max(1.0), row_h),
                            );
                            ui.scroll_to_rect(target_rect, None);
                        }
                    }
                    let visible_rows=listing.rows(&tree,&self.expanded,row_range);
                    for row in visible_rows.iter() {
                        let id = row.id;
                        let n = tree.node(id);
                        let selected = self.selected == Some(id) || self.selected_set.contains(&id);
                        let deletable = tree.can_review_node(n);
                        let queued = review_sets.queued.contains(&id);
                        let check = if !deletable {
                            None
                        } else if queued {
                            Some(CheckVisual::Checked)
                        } else if review::has_ancestor_in_set(&tree, &review_sets.queued, id) {
                            Some(CheckVisual::CoveredByParent)
                        } else if review_sets.partial.contains(&id) {
                            Some(CheckVisual::Partial)
                        } else {
                            Some(CheckVisual::Unchecked)
                        };
                        let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), row_h));
                        let resp =
                            ui.interact(rect, egui::Id::new(("contents-row", tree.root_path.as_str(), id.0)), Sense::click());
                        if scroll_to==Some(id) {
                            resp.scroll_to_me(None);
                        }
                        let outcome = paint_tree_row(
                            ui,
                            rect,
                            &resp,
                            row,
                            n,
                            RowVisual {
                                columns,
                                color: if self.view == ViewMode::Sunburst {
                                    self.settings
                                        .ring_color
                                        .override_color(n,tree.scanned_at_unix)
                                        .unwrap_or(row.color)
                                } else if self.view==ViewMode::Container && self.settings.muted_folders {
                                    if n.is_dir {crate::theme::muted_folder()} else {crate::theme::color_for(&n.name,false)}
                                } else {
                                    row.color
                                },
                                selected,
                                check,
                                linked_hover: self.hovered == Some(id),
                            },
                        );
                        if outcome.chevron {
                            toggle = Some(id);
                        }
                        if outcome.check {
                            queue = Some(id);
                        }
                        if resp.hovered() {
                            row_hover = Some(id);
                        }

                        let row_name = crate::i18n::node_label(n);
                        let resp = resp.on_hover_ui(|ui|{
                            if selected {ui.label(t("Selected"));}
                            if queued {ui.label(t("In basket"));}
                            if check==Some(CheckVisual::CoveredByParent){ui.label(t("Parent in basket"));}
                            if n.permission_denied {ui.label(t("Access denied"));}
                            views::hover_path(ui,&tree,id);
                            if !n.synthetic {
                                ui.label(t(if n.is_dir {
                                    "Click to select · double-click to open · check box to queue"
                                } else {
                                    "Click to select · double-click to show in Finder · check box to queue"
                                }));
                            }
                        });
                        resp.widget_info(move || {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                row_name.as_ref(),
                            )
                        });
                        views::describe_node(&resp,&tree,id,mode,selected);
                        ui.ctx().accesskit_node_builder(resp.id,|node|{
                            use egui::accesskit::{Role,Toggled};
                            node.set_role(Role::TreeItem);
                            node.set_level(row.depth + 1);
                            if columns.modified {
                                let date=crate::tr!("Modified · {}",crate::i18n::date_ymd(n.mtime_unix));
                                node.set_description(format!("{} · {date}",node.description().unwrap_or_default()));
                            }
                            if columns.extension && !n.extension().is_empty() {
                                let ext=crate::tr!("Extension · {}",n.extension());
                                node.set_description(format!("{} · {ext}",node.description().unwrap_or_default()));
                            }
                            if row.has_kids {node.set_expanded(row.open);}
                            if let Some(check)=check{
                                node.set_toggled(match check {
                                    CheckVisual::Checked|CheckVisual::CoveredByParent=>Toggled::True,
                                    CheckVisual::Partial=>Toggled::Mixed,
                                    CheckVisual::Unchecked=>Toggled::False,
                                });
                            }
                        });
                        if resp.clicked() && !outcome.chevron && !outcome.check {
                            if ui.input(|i| i.modifiers.command) && deletable {
                                queue = Some(id);
                            }
                            shift_pick = ui.input(|i| i.modifiers.shift);
                            pick = Some(id);
                        }
                        if resp.double_clicked()
                            && !outcome.check
                            && !outcome.chevron
                            && !n.synthetic
                        {
                            if n.is_dir && !n.synthetic {
                                enter = Some(id);
                            } else {
                                reveal = Some(id);
                            }
                        }
                        resp.context_menu(|ui| {
                            if row.has_kids
                                && ui
                                    .button(t(if row.open { "Collapse" } else { "Expand" }))
                                    .clicked()
                            {
                                toggle = Some(id);
                                ui.close_menu();
                            }
                            if n.is_dir && !n.synthetic && ui.button(t("Open folder")).clicked() {
                                enter = Some(id);
                                ui.close_menu();
                            }
                            if !n.synthetic && !n.is_dir && ui.button(t("Open file")).clicked() {
                                open_file=Some(id);
                                ui.close_menu();
                            }
                            if deletable {
                                let q = if queued {
                                    "Remove from selection"
                                } else {
                                    "Add to selection"
                                };
                                if ui.button(t(q)).clicked() {
                                    queue = Some(id);
                                    ui.close_menu();
                                }
                                if !n.extension().is_empty() && ui.add_enabled(!self.busy&&!self.cache_offline,egui::Button::new(t("Queue same extension here")))
                                    .on_hover_text(t("Add files from this file’s folder with the same extension and current filter."))
                                    .clicked(){
                                    similar=Some(id);
                                    ui.close_menu();
                                }
                                let multi_ids: Vec<NodeId> = if self.selected_set.len() > 1
                                    && self.selected_set.contains(&id)
                                {
                                    self.selected_set
                                        .iter()
                                        .copied()
                                        .filter(|&sid| {
                                            tree.can_review(sid)
                                        })
                                        .collect()
                                } else {
                                    Vec::new()
                                };
                                if multi_ids.len() > 1 {
                                    let label = crate::tr!(
                                        "Delete {} permanently…",
                                        count_noun(multi_ids.len(), "item")
                                    );
                                    if ui
                                        .button(RichText::new(label).color(crate::theme::DANGER()))
                                        .clicked()
                                    {
                                        delete_perm = Some(multi_ids);
                                        ui.close_menu();
                                    }
                                } else if ui
                                    .button(
                                        RichText::new(t("Delete permanently…"))
                                            .color(crate::theme::DANGER()),
                                    )
                                    .clicked()
                                {
                                    delete_perm = Some(vec![id]);
                                    ui.close_menu();
                                }
                                if ui.button(t("Show in Finder")).clicked() {
                                    reveal = Some(id);
                                    ui.close_menu();
                                }
                            }
                            if cfg!(target_os = "macos") && !n.synthetic {
                                if ui.button(t("Quick Look")).clicked() {
                                    quick_look_id = Some(id);
                                    ui.close_menu();
                                }
                                if ui.button(t("Open in Terminal")).clicked() {
                                    term_id = Some(id);
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                })
        };
        if (row_hover.is_some() || ui.rect_contains_pointer(scroll_out.inner_rect))
            && self.hovered != row_hover
        {
            self.hovered = row_hover;
            ui.ctx().request_repaint();
        }
        if let Some(id) = toggle {
            if !self.expanded.remove(&id) {
                if ui.input(|i| i.modifiers.alt) {
                    expand_all(&tree, id, &mut self.expanded);
                } else {
                    self.expanded.insert(id);
                }
            }
        }
        if let Some(id) = pick {
            if shift_pick {
                self.select_range_in_rows(id);
            } else {
                self.select_single(id);
            }
        }
        if let Some(id) = queue {
            review::toggle_in_tree(&tree, &mut self.review, id);
        }
        if let Some(ids) = delete_perm {
            self.request_delete_nodes(&ids, space_clean::DeleteMethod::Permanent);
        }
        if let Some(id) = reveal {
            self.select_single(id);
            self.reveal_selected();
        }
        if let Some(id) = similar {
            self.queue_same_extension(id);
        }
        if let Some(id) = open_file {
            self.select_single(id);
            self.open_path(ui.ctx(), tree.fs_path(id), false);
        }
        if let Some(id) = quick_look_id {
            self.select_single(id);
            self.quick_look_selected();
        }
        if let Some(id) = term_id {
            self.select_single(id);
            self.open_terminal_selected();
        }
        if let Some(id) = enter {
            self.navigate(id, true);
        }
    }

    // ----------------------------------------------------------------- details

    pub(super) fn details(&mut self, ui: &mut egui::Ui) {
        super::Pane::Details.show(ui, |ui| self.details_body(ui));
    }

    fn details_body(&mut self, ui: &mut egui::Ui) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        if self.selected_set.len() > 1 {
            let mut count = 0usize;
            let sum_bytes = review::selection_bytes(&tree, &self.selected_set, self.size_mode);
            let mut deletable_ids = Vec::new();
            for &sid in &self.selected_set {
                if let Some(n) = tree.try_node(sid) {
                    count += 1;
                    if tree.can_review_node(n) {
                        deletable_ids.push(sid);
                    }
                }
            }
            ui.horizontal(|ui| {
                icons::show(ui, Icon::Folder, 18.0, ACCENT());
                ui.label(caption("MULTI-SELECTION"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icons::button(ui, Icon::Close, 28.0, "Clear selection", true).clicked() {
                        self.clear_selection();
                    }
                });
            });
            ui.label(
                RichText::new(crate::tr!("{} items selected", count))
                    .size(type_scale::title())
                    .strong(),
            );
            ui.add_space(S2);
            stat(ui, &crate::i18n::bytes(sum_bytes), t("total in selection"));
            ui.add_space(S3);
            if ui
                .add_enabled(
                    !deletable_ids.is_empty() && !self.busy,
                    block(ui, primary("Add selected to basket")),
                )
                .clicked()
            {
                review::add_many(&tree, &mut self.review, deletable_ids.iter().copied());
            }
            ui.add_space(S2);
            if ui
                .add_enabled(
                    !deletable_ids.is_empty() && !self.busy,
                    block(ui, danger_secondary("Delete selected permanently…")),
                )
                .on_hover_text(t("Bypass Trash and remove from disk immediately (⌥⌘⌫)"))
                .clicked()
            {
                self.request_delete_nodes(&deletable_ids, space_clean::DeleteMethod::Permanent);
            }
            ui.add_space(S2);
            if ui.add(block(ui, secondary("Clear selection"))).clicked() {
                self.clear_selection();
            }
            return;
        }
        let Some(id) = self.selected else {
            return;
        };
        let Some(node) = tree.try_node(id) else {
            self.clear_selection();
            return;
        };
        let size = node.size(self.size_mode);
        let path = tree.path_string(if node.synthetic {
            node.parent.unwrap_or(id)
        } else {
            id
        });
        let name = crate::i18n::node_label(node);
        let queued = self.review.contains(&id);

        ui.horizontal(|ui| {
            icons::show(
                ui,
                if node.is_dir {
                    Icon::Folder
                } else {
                    Icon::File
                },
                18.0,
                MUTED(),
            );
            ui.label(caption(if node.synthetic {
                "SMALL FILES"
            } else if node.is_dir {
                "FOLDER"
            } else {
                "FILE"
            }));
            if queued {
                badge(ui, "Selected", ACCENT(), "Marked to move to Trash");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icons::button(ui, Icon::Close, 28.0, "Close details", true).clicked() {
                    self.clear_selection();
                }
                let hint = if node.synthetic {
                    "Copy containing folder path"
                } else {
                    "Copy path"
                };
                let copy = icons::button(ui, Icon::Copy, 28., hint, true);
                if copy.clicked() {
                    self.copy_node_path(ui.ctx(), id);
                }
                if node.is_dir {
                    copy.context_menu(|ui| {
                        if ui.button(t("Copy folder link")).clicked() {
                            if let Some(url) = crate::links::folder_url(&tree.fs_path(id)) {
                                ui.ctx().copy_text(url);
                                self.status = t("Folder link copied").into();
                            } else {
                                self.show_error(t("This path cannot be copied as text.").into());
                            }
                            ui.close_menu();
                        }
                    });
                }
            });
        });
        ui.add(
            egui::Label::new(
                RichText::new(name.as_ref())
                    .size(type_scale::title())
                    .strong(),
            )
            .truncate(),
        )
        .on_hover_text(name.as_ref());
        ui.add(
            egui::Label::new(
                RichText::new(&path)
                    .size(type_scale::caption())
                    .monospace()
                    .color(MUTED()),
            )
            .wrap(),
        );
        ui.add_space(S3);

        ui.columns(2, |cols| {
            stat(
                &mut cols[0],
                &crate::i18n::bytes(size),
                &match self.percent_of_parent(id) {
                    Some(p) => crate::tr!("{}% of parent", format!("{p:.0}")),
                    None => t("whole scan").to_string(),
                },
            );
            stat(
                &mut cols[1],
                &node.file_count.to_string(),
                t(if node.is_dir { "files inside" } else { "file" }),
            );
        });
        ui.add_space(S3);

        if node.synthetic {
            ui.label(caption(t(
                "Aggregated small-file rows cannot be deleted directly",
            )));
            return;
        }

        if let Some(created) = node.birthtime_unix {
            ui.label(caption(crate::tr!(
                "Created · {}",
                crate::i18n::date_ymd(created.get())
            )));
            ui.add_space(S2);
        }
        if let Some((category, label, color, hint)) = self.junk.risk_hint(&PathBuf::from(&path)) {
            egui::Frame::new()
                .fill(PANEL_2())
                .stroke(egui::Stroke::new(1.0_f32, color.gamma_multiply(0.5)))
                .corner_radius(10)
                .inner_margin(egui::Margin::same(S3 as i8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(format!("{} · {}", t(label), t(&category)))
                            .color(color)
                            .strong(),
                    );
                    ui.label(caption(crate::tr!(
                        "{}. A rule match is guidance, not a guarantee.",
                        t(hint)
                    )));
                });
            ui.add_space(S3);
        }

        let is_dir = node.is_dir;
        let (inside_safe, inside_review) = if is_dir {
            self.junk.found_inside(&PathBuf::from(&path))
        } else {
            (0, 0)
        };
        if inside_safe > 0 || inside_review > 0 {
            egui::Frame::new()
                .fill(PANEL_2())
                .stroke(egui::Stroke::new(1.0_f32, ACCENT().gamma_multiply(0.5)))
                .corner_radius(10)
                .inner_margin(egui::Margin::same(S3 as i8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(t("Quick clean found inside"))
                            .color(ACCENT())
                            .strong(),
                    );
                    if inside_safe > 0 {
                        ui.label(crate::tr!(
                            "{} without risk",
                            crate::i18n::bytes(inside_safe)
                        ));
                    }
                    if inside_review > 0 {
                        ui.label(crate::tr!(
                            "{} worth a look",
                            crate::i18n::bytes(inside_review)
                        ));
                    }
                    if ui
                        .add(secondary("Review in Quick clean"))
                        .on_hover_text(t(
                            "Quick clean lists each item with its rule before anything is moved",
                        ))
                        .clicked()
                    {
                        self.set_mode(crate::app::Mode::Clean);
                    }
                });
            ui.add_space(S3);
        }
        let deletable = tree.can_review_node(node);
        if is_dir {
            if ui.add(block(ui, primary("Open folder"))).clicked() {
                self.navigate(id, true);
            }
        } else {
            if ui.add(block(ui, primary("Show in Finder"))).clicked() {
                self.reveal_selected();
            }
            ui.add_space(S2);
            if ui
                .add(block(ui, secondary("Open with default app")))
                .clicked()
            {
                self.open_path(ui.ctx(), tree.fs_path(id), false);
            }
        }
        ui.add_space(S2);
        let label = if queued {
            "Remove from selection"
        } else {
            "Add to selection"
        };
        if ui
            .add_enabled(deletable && !self.busy, block(ui, secondary(label)))
            .on_hover_text(t(
                "Selecting never removes anything — confirm in Move to Trash",
            ))
            .clicked()
        {
            review::toggle_in_tree(&tree, &mut self.review, id);
        }
        ui.add_space(S2);
        if deletable && !node.extension().is_empty() {
            if ui
                .add_enabled(
                    !self.busy && !self.cache_offline,
                    block(ui, secondary("Queue same extension here")),
                )
                .on_hover_text(t(
                    "Add files from this file’s folder with the same extension and current filter.",
                ))
                .clicked()
            {
                self.queue_same_extension(id);
            }
            ui.add_space(S2);
        }
        if ui
            .add_enabled(
                deletable && !self.busy,
                block(ui, danger_secondary("Delete permanently…")),
            )
            .on_hover_text(t("Bypass Trash and remove from disk immediately (⌥⌘⌫)"))
            .clicked()
        {
            self.request_delete_nodes(&[id], space_clean::DeleteMethod::Permanent);
        }
        ui.add_space(S2);
        let w = (ui.available_width() - S2) * 0.5;
        let font = egui::FontId::proportional(type_scale::body());
        let fits = ["Show in Finder", "Rescan folder"]
            .iter()
            .all(|l| text_width(ui, t(l), font.clone()) + 28.0 <= w);
        let row = |ui: &mut egui::Ui| {
            let w = if fits { w } else { ui.available_width() };
            if is_dir
                && ui
                    .add_sized([w, 32.0], egui::Button::new(t("Show in Finder")))
                    .clicked()
            {
                self.reveal_selected();
            }
            if is_dir
                && ui
                    .add_enabled(
                        self.scan.is_none() && !self.busy,
                        egui::Button::new(t("Rescan folder")).min_size(egui::vec2(w, 32.0)),
                    )
                    .on_hover_text(t("Rebuild the index for the folder in view"))
                    .clicked()
            {
                self.incremental_rescan_dir(id);
            }
        };
        if fits {
            ui.horizontal(row);
        } else {
            ui.vertical(row);
        }
        if !cfg!(target_os = "macos") {
            return;
        }
        ui.add_space(S2);
        ui.horizontal(|ui| {
            if ui
                .add_sized([w, 32.0], egui::Button::new(t("Quick Look")))
                .clicked()
            {
                self.quick_look_selected();
            }
            if ui
                .add_sized([w, 32.0], egui::Button::new(t("Open in Terminal")))
                .clicked()
            {
                self.open_terminal_selected();
            }
        });
    }

    // --------------------------------------------------------------------- map

    fn map_area(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        self.map_controls(ui);
        let mut map = ui.available_rect_before_wrap();
        self.map_hint(ui, &mut map);
        let fhash = self.filter.hash64();

        if let Some(tr) = &self.transition {
            if tr.done() {
                self.transition = None;
            } else {
                ctx.request_repaint();
            }
        }
        let (opacity, scale) = self
            .transition
            .as_ref()
            .map(|t| (t.opacity(), t.scale()))
            .unwrap_or((1.0, 1.0));
        let draw_rect = egui::Rect::from_center_size(map.center(), map.size() * scale);

        ui.set_opacity(opacity);
        let action = ui
            .allocate_new_ui(egui::UiBuilder::new().max_rect(draw_rect), |ui| {
                views::draw(
                    ui,
                    self.view,
                    &mut DrawCtx {
                        settings: &self.settings,
                        tree: &tree,
                        focus: self.focus,
                        selected: self.selected,
                        selected_set: &self.selected_set,
                        hovered: self.hovered,
                        review: &self.review,
                        mode: self.size_mode,
                        filter: &self.filter,
                        filter_hash: fhash,
                        sunburst_rings: self.settings.sunburst_rings as u8,
                        treemap_depth: self.settings.treemap_depth as u8,
                        treemap_mode: self.settings.treemap_mode,
                        cascade_depth: self.settings.cascade_depth as u8,
                        cascade_row_height: self.settings.cascade_row_height,
                        geom: &mut self.geom,
                    },
                )
            })
            .inner;
        ui.set_opacity(1.0);

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) && self.scan.is_none() && !self.busy {
            ui.painter()
                .rect_filled(map, 0.0, ACCENT().gamma_multiply(0.16));
            ui.painter().text(
                map.center(),
                egui::Align2::CENTER_CENTER,
                "Drop to scan this folder",
                egui::FontId::proportional(type_scale::title()),
                ACCENT(),
            );
        }
        if self.scan.is_some() || self.busy {
            ui.painter().rect_filled(map, 0.0, BG().gamma_multiply(0.6));
            ui.painter().text(
                map.center(),
                egui::Align2::CENTER_CENTER,
                &self.status,
                egui::FontId::proportional(type_scale::lead()),
                self.status_color(TEXT()),
            );
        }

        let ptr = ctx.input(|i| i.pointer.hover_pos());
        let in_map = ptr.is_some_and(|p| map.contains(p));
        if action.hover.is_some() || in_map {
            if self.hovered != action.hover {
                self.hovered = action.hover;
                if let Some(target) = action.hover {
                    if !self.filter.is_active() && !self.show_largest {
                        self.expand_to_row(&tree, target);
                    }
                    self.tree_scroll = Some(target);
                }
                ctx.request_repaint();
            }
        } else if ptr.is_none() {
            self.hovered = None;
        }
        if let Some(ids) = action.select_many {
            self.select_many(ids);
        }
        if let Some(id) = action.toggle_select {
            self.toggle_select_node(id);
        }
        if let Some(id) = action.select {
            self.select_single(id);
        }
        if let Some(id) = action.navigate {
            self.navigate(id, true);
        }
        if let Some(id) = action.toggle_review {
            review::toggle_in_tree(&tree, &mut self.review, id);
        }
        if let Some(id) = action.delete_permanent {
            self.request_delete_nodes(&[id], space_clean::DeleteMethod::Permanent);
        }
        if let Some(id) = action.reveal {
            self.select_single(id);
            self.reveal_selected();
        }
        if let Some(id) = action.quick_look {
            self.select_single(id);
            self.quick_look_selected();
        }
        if let Some(id) = action.open_terminal {
            self.select_single(id);
            self.open_terminal_selected();
        }
        if let Some(ext) = action.filter_ext {
            let ext = if ext == "(none)" { String::new() } else { ext };
            self.filter.ext = if self.filter.ext.as_deref() == Some(ext.as_str()) {
                None
            } else {
                Some(ext)
            };
            self.geom = None;
        }
        if action.clear_filter {
            self.reset_filters();
        }
    }

    /// Quiet workspace settings outside the map's interactive drawing area.
    fn map_controls(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            for visual in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                visual.bg_stroke = egui::Stroke::NONE;
                visual.weak_bg_fill = Color32::TRANSPARENT;
            }
            ui.horizontal(|ui| {
                let mut view = self.view;
                // Every view one click away; the active one stands out like a tab.
                egui::Frame::new()
                    .fill(PANEL())
                    .stroke(egui::Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(crate::theme::metrics::RADIUS_CONTROL)
                    .inner_margin(egui::Margin::same(2))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for mode in ViewMode::ALL {
                            let on = view == mode;
                            let label = RichText::new(t(mode.label()))
                                .size(type_scale::caption())
                                .color(if on { TEXT() } else { MUTED() });
                            let button = egui::Button::new(label)
                                .fill(if on { PANEL_2() } else { Color32::TRANSPARENT })
                                .corner_radius(crate::theme::metrics::RADIUS_CONTROL);
                            let response = ui.add(button);
                            let name = t(mode.label()).to_owned();
                            response.widget_info(move || {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    true,
                                    on,
                                    name.as_str(),
                                )
                            });
                            if response.clicked() {
                                view = mode;
                            }
                        }
                    });
                if view != self.view {
                    self.set_view(view);
                }
                let mut size_mode = self.size_mode;
                let size_label = t(if size_mode == SizeMode::OnDisk {
                    "On disk"
                } else {
                    "File size"
                });
                ui.menu_button(caption(format!("{size_label} ▾")), |ui| {
                    for (mode, label) in [
                        (SizeMode::OnDisk, "On disk"),
                        (SizeMode::Apparent, "File size"),
                    ] {
                        if ui.selectable_label(size_mode == mode, t(label)).clicked() {
                            size_mode = mode;
                            ui.close_menu();
                        }
                    }
                    #[cfg(target_os="macos")]
                    {
                        ui.separator();
                        ui.set_max_width(248.);
                        ui.label(caption(t("APFS clones can share blocks. Deleting a copy may free less than shown.")));
                    }
                });
                self.set_size_mode(size_mode);
                if !matches!(self.view, ViewMode::Radial) {
                    let mut opts_changed = false;
                    ui.menu_button(caption(format!("{} ▾", t("Options"))), |ui| {
                        match self.view {
                            ViewMode::Sunburst => {
                                use crate::settings::RingColor;
                                ui.label(caption("Ring colors"));
                                for (value, label) in [
                                    (RingColor::Automatic, "Separate neighbors"),
                                    (RingColor::Folder, "Stable by folder name"),
                                    (RingColor::ModifiedAge,"Age at scan time"),
                                ] {
                                    opts_changed |= ui
                                        .selectable_value(
                                            &mut self.settings.ring_color,
                                            value,
                                            t(label),
                                        )
                                        .changed();
                                }
                                if self.settings.ring_color==RingColor::ModifiedAge {
                                    ui.label(caption(t("Time since last modification")));
                                    for (color,label) in RingColor::age_legend(){
                                        ui.horizontal(|ui|{
                                            let (rect,_)=ui.allocate_exact_size(egui::vec2(10.,10.),egui::Sense::hover());
                                            ui.painter().circle_filled(rect.center(),4.5,color);
                                            ui.label(caption(t(label)));
                                        });
                                    }
                                }
                                ui.label(caption("Rings"));
                                ui.horizontal(|ui| {
                                    for n in 1..=4usize {
                                        if ui
                                            .selectable_label(
                                                self.settings.sunburst_rings == n,
                                                format!("{n}"),
                                            )
                                            .clicked()
                                        {
                                            self.settings.sunburst_rings = n;
                                            opts_changed = true;
                                        }
                                    }
                                });
                            }
                            ViewMode::Container => {
                                opts_changed |= ui.checkbox(&mut self.settings.muted_folders,t("Mute folder colors")).changed();
                                ui.label(caption("Layout"));
                                ui.horizontal(|ui| {
                                    for (m, label) in [
                                        (crate::settings::TreemapMode::Squarify, "Squarified"),
                                        (crate::settings::TreemapMode::Strip, "Strip"),
                                    ] {
                                        if ui
                                            .selectable_label(
                                                self.settings.treemap_mode == m,
                                                t(label),
                                            )
                                            .clicked()
                                        {
                                            self.settings.treemap_mode = m;
                                            opts_changed = true;
                                        }
                                    }
                                });
                                ui.label(caption("Depth"));
                                ui.horizontal(|ui| {
                                    for n in 1..=4usize {
                                        if ui
                                            .selectable_label(
                                                self.settings.treemap_depth == n,
                                                format!("{n}"),
                                            )
                                            .clicked()
                                        {
                                            self.settings.treemap_depth = n;
                                            opts_changed = true;
                                        }
                                    }
                                });
                            }
                            ViewMode::Cascade => {
                                ui.label(caption("Depth"));
                                ui.horizontal(|ui| {
                                    for n in 2..=8usize {
                                        if ui
                                            .selectable_label(
                                                self.settings.cascade_depth == n,
                                                format!("{n}"),
                                            )
                                            .clicked()
                                        {
                                            self.settings.cascade_depth = n;
                                            opts_changed = true;
                                        }
                                    }
                                });
                                ui.label(caption("Row height"));
                                if ui
                                    .add(
                                        egui::Slider::new(
                                            &mut self.settings.cascade_row_height,
                                            24.0..=64.0,
                                        )
                                        .step_by(2.0)
                                        .suffix(" px"),
                                    )
                                    .changed()
                                {
                                    opts_changed = true;
                                }
                            }
                            ViewMode::Radial => {}
                        }
                    });
                    if opts_changed {
                        self.settings.clamp();
                        self.settings.save();
                        self.geom = None;
                    }
                }
            });
        });
        ui.add_space(4.0);
    }

    /// One dismissible hint, bottom-centre.
    fn map_hint(&mut self, ui: &mut egui::Ui, map: &mut egui::Rect) {
        if !self.settings.flags.show_shortcuts_hint || self.scan.is_some() || self.busy {
            return;
        }
        let hint = if self.view == ViewMode::Sunburst && self.settings.ring_click_zoom {
            t("Click opens folders · ⌘-click adds to review")
        } else {
            t(self.view.click_hint())
        };
        let text_w = ui.ctx().fonts(|f| {
            f.layout_no_wrap(
                hint.to_owned(),
                egui::FontId::proportional(type_scale::caption()),
                Color32::WHITE,
            )
            .size()
            .x
        });
        // Needs the text, a close button and padding; otherwise stay out of the way.
        let width = text_w + 80.;
        if width > map.width() || map.height() < 270. {
            return;
        }
        let rect = egui::Rect::from_center_size(
            egui::pos2(map.center().x, map.bottom() - 21.),
            egui::vec2(width, 34.),
        );
        map.max.y -= 44.;
        let mut hint_ui = ui.new_child(egui::UiBuilder::new().id_salt("map_hint").max_rect(rect));
        let mut dismissed = false;
        egui::Frame::new()
            .fill(PANEL())
            .stroke(egui::Stroke::new(1.0_f32, BORDER()))
            .corner_radius(crate::theme::metrics::RADIUS_CONTROL)
            .inner_margin(egui::Margin::symmetric(S4 as i8, 4))
            .show(&mut hint_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(caption(hint));
                    dismissed =
                        icons::button(ui, Icon::Close, 24., "Hide this hint", true).clicked();
                });
            });
        if dismissed {
            self.settings.flags.show_shortcuts_hint = false;
            self.settings.save();
        }
    }
}

// -------------------------------------------------------------------- tree

pub(super) fn expand_all(tree: &Tree, id: NodeId, expanded: &mut HashSet<NodeId>) {
    let mut stack = vec![id];
    let mut budget = 500;
    while let Some(x) = stack.pop() {
        if budget == 0 {
            break;
        }
        let n = tree.node(x);
        if n.is_dir && !n.synthetic && !tree.children(x).is_empty() {
            expanded.insert(x);
            budget -= 1;
            stack.extend_from_slice(tree.children(x));
        }
    }
}

struct RowOutcome {
    chevron: bool,
    check: bool,
}

#[derive(Clone, Copy, Default)]
struct RowColumns {
    extension: bool,
    modified: bool,
}

impl RowColumns {
    fn enabled(&self) -> bool {
        self.modified || self.extension
    }
    fn meta_right(&self, rect: egui::Rect) -> f32 {
        rect.right() - S4 - 91.
    }
    fn extension_right(&self, rect: egui::Rect) -> f32 {
        self.meta_right(rect) - if self.modified { 87. } else { 0. }
    }
    fn name_limit(&self, rect: egui::Rect) -> f32 {
        self.extension_right(rect) - if self.extension { 58. } else { 0. }
    }
    fn header(&self, ui: &mut egui::Ui) {
        let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), 18.));
        let put = |x, align, text: &str| {
            ui.painter().text(
                egui::pos2(x, rect.center().y),
                align,
                t(text),
                egui::FontId::proportional(type_scale::caption()),
                MUTED(),
            );
        };
        put(rect.left() + S4, egui::Align2::LEFT_CENTER, "Name");
        if self.extension {
            put(
                self.extension_right(rect),
                egui::Align2::RIGHT_CENTER,
                "Ext.",
            );
        }
        if self.modified {
            put(
                self.meta_right(rect),
                egui::Align2::RIGHT_CENTER,
                "Modified",
            );
        }
        put(rect.right() - S4, egui::Align2::RIGHT_CENTER, "Size");
        divider(ui);
    }
}

struct RowVisual {
    columns: RowColumns,
    color: Color32,
    selected: bool,
    check: Option<CheckVisual>,
    linked_hover: bool,
}

/// One tree row: checkbox · guides · chevron · swatch · name · share bar + % · size.
fn paint_tree_row(
    ui: &egui::Ui,
    rect: egui::Rect,
    resp: &egui::Response,
    row: &TreeRow,
    n: &space_core::Node,
    visual: RowVisual,
) -> RowOutcome {
    let p = ui.painter();
    if visual.selected {
        p.rect_filled(rect, 0.0, PANEL_2());
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())),
            0.0,
            ACCENT(),
        );
    } else if resp.hovered() || visual.linked_hover {
        p.rect_filled(rect, 0.0, PANEL_2().gamma_multiply(0.6));
    }
    if resp.has_focus() {
        crate::theme::paint_focus_ring(p, rect);
    }
    let cy = rect.center().y;
    let mut check = false;
    if let Some(vis) = visual.check {
        let cb = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 17.0, cy),
            egui::vec2(14.0, 14.0),
        );
        let hit = cb.expand(5.0);
        let hot = resp.hovered()
            && ui
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|h| hit.contains(h));
        paint_checkbox(p, cb, vis, hot);
        check = resp.clicked()
            && ui
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|h| hit.contains(h));
    }

    let left = rect.left() + 32.0;
    // Indent guides: a hairline per ancestor level that still has siblings below.
    let reserve = if visual.columns.enabled() {
        rect.right() - visual.columns.name_limit(rect) + 132.
    } else {
        245.
    };
    let visible_depth = row
        .depth
        .min(((rect.width() - reserve).max(0.) / TREE_INDENT) as usize)
        .min(row.guides.len());
    let guides = &row.guides[row.guides.len() - visible_depth..];
    for (lvl, &more) in guides.iter().enumerate() {
        let x = left + lvl as f32 * TREE_INDENT + 8.0;
        let last = lvl + 1 == guides.len();
        if more || last {
            let bottom = if more { rect.bottom() } else { cy };
            p.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, bottom)],
                egui::Stroke::new(1.0_f32, BORDER()),
            );
        }
    }
    let x0 = left + visible_depth as f32 * TREE_INDENT;
    let chev = egui::Rect::from_center_size(egui::pos2(x0 + 8.0, cy), egui::vec2(16.0, 16.0));
    let mut chevron = false;
    if row.has_kids {
        let hot = resp.hovered()
            && ui
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|h| chev.expand(4.0).contains(h));
        icons::paint(
            p,
            if row.open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            },
            chev.shrink(2.0),
            if hot { TEXT() } else { MUTED() },
        );
        chevron = resp.clicked()
            && !check
            && ui
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|h| chev.expand(4.0).contains(h));
    }
    p.rect_filled(
        egui::Rect::from_center_size(egui::pos2(x0 + 24.0, cy), egui::vec2(10.0, 10.0)),
        3.0,
        visual.color,
    );

    let queued = matches!(
        visual.check,
        Some(CheckVisual::Checked | CheckVisual::CoveredByParent)
    );
    let pad = S4;
    let size_g = p.layout_no_wrap(
        row.size_text.clone(),
        egui::FontId::monospace(type_scale::mono()),
        if queued {
            ACCENT()
        } else if visual.selected {
            TEXT()
        } else {
            MUTED()
        },
    );
    let size_x = rect.right() - pad - size_g.size().x;
    p.galley(
        egui::pos2(size_x, cy - size_g.size().y / 2.0),
        size_g,
        MUTED(),
    );

    let name_x = x0 + 36.0;
    if visual.columns.extension && !n.extension().is_empty() {
        let right = visual.columns.extension_right(rect);
        let mut job = egui::text::LayoutJob::simple_singleline(
            views::truncate(n.extension(), 20).replace(['\t', '\r', '\n'], " "),
            egui::FontId::monospace(type_scale::caption()),
            MUTED(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(50.);
        let ext = p.layout_job(job);
        p.galley(
            egui::pos2(right - ext.size().x, cy - ext.size().y / 2.),
            ext,
            MUTED(),
        );
    }
    if visual.columns.modified {
        let date = crate::i18n::date_ymd(n.mtime_unix);
        let right = visual.columns.meta_right(rect);
        p.text(
            egui::pos2(right, cy),
            egui::Align2::RIGHT_CENTER,
            date,
            egui::FontId::monospace(type_scale::caption()),
            MUTED(),
        );
    }
    let numbers_right = if visual.columns.enabled() {
        visual.columns.name_limit(rect)
    } else {
        size_x
    };
    let bar_x = if !visual.columns.enabled() || numbers_right - name_x >= 154. {
        // Reserve the measured widths of both numbers, including 100% and TiB sizes.
        let pct_g = p.layout_no_wrap(
            row.percent.clone(),
            egui::FontId::monospace(type_scale::mono()),
            MUTED(),
        );
        let pct_x = numbers_right - 10.0 - pct_g.size().x;
        let bar_w = 28.0;
        let bar_x = pct_x - 8.0 - bar_w;
        let track = egui::Rect::from_min_size(egui::pos2(bar_x, cy - 2.0), egui::vec2(bar_w, 4.0));
        p.rect_filled(track, 2.0, BORDER());
        let mut fill = track;
        fill.set_width(bar_w * row.share.clamp(0.0, 1.0));
        p.rect_filled(fill, 2.0, visual.color);
        p.galley(egui::pos2(pct_x, cy - pct_g.size().y / 2.0), pct_g, MUTED());

        bar_x
    } else {
        numbers_right
    };
    let name_w = (bar_x - 10.0 - name_x).max(20.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        crate::i18n::node_label(n).into_owned(),
        egui::FontId::proportional(type_scale::body()),
        if n.synthetic { MUTED() } else { TEXT() },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(name_w);
    let g = p.layout_job(job);
    let name_end = (name_x + g.size().x).min(bar_x - 10.0);
    let underline_y = cy + g.size().y * 0.5 + 1.0;
    p.with_clip_rect(egui::Rect::from_min_max(
        rect.min,
        egui::pos2((bar_x - 10.0).max(rect.left()), rect.bottom()),
    ))
    .galley(egui::pos2(name_x, cy - g.size().y / 2.0), g, TEXT());
    if (resp.hovered() || visual.linked_hover) && name_end > name_x {
        p.line_segment(
            [
                egui::pos2(name_x, underline_y),
                egui::pos2(name_end, underline_y),
            ],
            egui::Stroke::new(1.0_f32, ACCENT()),
        );
    }
    RowOutcome { chevron, check }
}

impl SpaceApp {
    /// Open every ancestor of a selection made elsewhere (map, search) so the
    /// tree shows it.
    fn reveal_in_tree(&mut self, tree: &Tree) {
        if self.selected == self.tree_revealed {
            return;
        }
        self.tree_revealed = self.selected;
        let Some(sel) = self.selected else { return };
        self.expand_to_row(tree, sel);
        self.tree_scroll = self.selected;
    }

    fn expand_to_row(&mut self, tree: &Tree, sel: NodeId) {
        let path = tree.path_to(sel);
        // The contents pane lists descendants. The current folder itself
        // (the first band) has no row to reveal.
        let Some((_, parents)) = path.split_last() else {
            return;
        };
        if let Some(at) = parents.iter().position(|&x| x == self.focus) {
            self.expanded.extend(&parents[at + 1..]);
        }
    }

    /// Arrow keys walk the visible tree. Returns true when the key was consumed.
    pub(in crate::app) fn tree_keys(
        &mut self,
        up: bool,
        down: bool,
        left: bool,
        right: bool,
        shift: bool,
    ) -> bool {
        let Some(tree) = self.tree.clone() else {
            return false;
        };
        if self.tree_rows.is_empty() || !(up || down || left || right) {
            return false;
        }
        let pos = self
            .selected
            .and_then(|s| self.tree_rows.iter().position(|&r| r == s));
        let Some(i) = pos else {
            if up || down {
                if let Some(&first) = self.tree_rows.first() {
                    self.select_single(first);
                    self.tree_revealed = self.selected;
                    self.tree_scroll = self.selected;
                }
                return true;
            }
            return false;
        };
        let id = self.tree_rows[i];
        let Some(n) = tree.try_node(id) else {
            return false;
        };
        let can_open = n.is_dir && !n.synthetic && !tree.children(id).is_empty();
        let mut next = None;
        if up && i > 0 {
            next = Some(self.tree_rows[i - 1]);
        } else if down && i + 1 < self.tree_rows.len() {
            next = Some(self.tree_rows[i + 1]);
        } else if right && can_open {
            if !self.expanded.insert(id) {
                next = self.tree_rows.get(i + 1).copied();
            }
        } else if left {
            if !self.expanded.remove(&id) {
                next = n.parent.filter(|p| self.tree_rows.contains(p));
            }
        } else if up || down {
            // At an end of the list: consume so the map does not jump.
        } else {
            return left || right;
        }
        if let Some(x) = next {
            if shift && (up || down) {
                self.select_range_in_rows(x);
            } else {
                self.select_single(x);
            }
            self.tree_revealed = Some(x);
            self.tree_scroll = self.selected;
        }
        true
    }
}

#[cfg(test)]
mod metadata_tests {
    use super::*;
    #[test]
    fn extension_and_modified_columns_do_not_overlap_the_name_or_size() {
        for (modified, width) in [(true, 378.), (true, 640.), (false, 302.)] {
            let r = egui::Rect::from_min_size(egui::pos2(25., 20.), egui::vec2(width, 24.));
            let c = RowColumns {
                extension: true,
                modified,
            };
            assert!(c.name_limit(r) - r.left() >= 119.);
            assert_eq!(c.extension_right(r) - c.name_limit(r), 58.);
            assert_eq!(
                c.meta_right(r) - c.extension_right(r),
                if modified { 87. } else { 0. }
            );
        }
    }
    #[test]
    fn modified_column_leaves_space_for_a_name_at_sidebar_widths() {
        for width in [302., 320., 400., 640.] {
            let rect = egui::Rect::from_min_size(egui::pos2(10., 21.), egui::vec2(width, 30.));
            let columns = RowColumns {
                modified: true,
                extension: false,
            };
            assert!(columns.name_limit(rect) - rect.left() >= 108.);
            assert!(rect.right() - columns.meta_right(rect) > 100.);
            assert_eq!(columns.meta_right(rect) - columns.name_limit(rect), 87.);
        }
        assert_eq!(crate::i18n::date_ymd(0), "—");
    }
}
