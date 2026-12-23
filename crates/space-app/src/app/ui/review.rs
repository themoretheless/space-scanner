//! The last look before anything is removed: what goes, how much, and where to.
//!
//! Items are grouped by where they came from. A group opens to its files, and either can
//! be taken off the list. The list is frozen when the dialog opens.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Align, Layout, RichText};
use space_clean::DeleteMethod;

use super::dialogs::window;
use crate::app::{ReviewGroup, ReviewKey, SpaceApp};
use crate::i18n::t;
use crate::icons::{self, Icon};
use crate::theme::metrics::{S2, S3, S4, S6};
use crate::theme::{type_scale, ACCENT, BORDER, DANGER, MUTED, PANEL_2, SAFE, TEXT};
use crate::widgets::{caption, count_noun, danger, path_size_row, primary, secondary, text_width};

const ROW_H: f32 = 44.0;

enum RowAction {
    Sort { by_path: bool },
    Toggle(ReviewKey),
    RemoveGroup(ReviewKey),
    Remove(PathBuf),
    Inspect(PathBuf),
}

impl ReviewKey {
    fn title(&self) -> String {
        match self {
            Self::Folders => t("Folders").to_owned(),
            Self::Downloads => t("Downloads").to_owned(),
            Self::Category { name, .. } => t(&crate::junk_panel::cat_title(name)).to_owned(),
        }
    }

    /// The lane colors of Quick clean; what the person picked by hand stays neutral.
    fn color(&self) -> egui::Color32 {
        match self {
            Self::Category { caution: true, .. } => ACCENT(),
            Self::Category { caution: false, .. } => SAFE(),
            Self::Folders | Self::Downloads => MUTED(),
        }
    }
}

/// The group and, inside an open group, the item shown at `row`.
fn row_at(groups: &[(&ReviewGroup, bool)], mut row: usize) -> Option<(usize, Option<usize>)> {
    for (index, (group, open)) in groups.iter().enumerate() {
        if row == 0 {
            return Some((index, None));
        }
        row -= 1;
        let inside = if *open { group.indices.len() } else { 0 };
        if row < inside {
            return Some((index, Some(group.indices[row])));
        }
        row -= inside;
    }
    None
}

impl SpaceApp {
    pub(super) fn review_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_delete {
            return;
        }
        let screen = ctx.screen_rect().size();
        if ctx.wants_keyboard_input() && !super::Pane::navigation_focus(ctx) {
            self.delete_source.explicit = true;
        }
        // Everything around the list, as measured on the previous frame.
        let chrome_id = egui::Id::new("review_chrome_height");
        let chrome = ctx
            .data(|data| data.get_temp::<f32>(chrome_id))
            .unwrap_or(330.0);
        // The id must not follow the wording, or switching the method would open a new window.
        window("Review before removal", ctx).show(ctx, |ui| {
            ui.set_width((screen.x - 80.0).min(660.0));
            if self.delete_progress_view(ui) {
                return;
            }
            let only = self.delete_source.review_only;
            let mut permanent = self.delete_method == DeleteMethod::Permanent;
            let groups = self.delete_source.groups();
            let count = self.active_delete_items().len();
            let bytes = crate::i18n::bytes(crate::app::basket_total_bytes(
                self.active_delete_items(),
            ));
            let folders: usize = groups.iter().map(|group| group.folders).sum();
            let careful = groups
                .iter()
                .filter(|g| matches!(g.key, ReviewKey::Category { caution: true, .. }))
                .fold(0_u64, |sum, group| sum.saturating_add(group.bytes));

            let title = if only {
                crate::tr!("Queued for removal: {}", bytes)
            } else if permanent {
                crate::tr!("Delete {} permanently?", bytes)
            } else {
                crate::tr!("Move {} to Trash?", bytes)
            };
            ui.label(RichText::new(title).size(type_scale::title()).strong());
            let mut contents = count_noun(count, "item");
            if groups.len() > 1 {
                contents = format!("{}, {contents}", count_noun(groups.len(), "group"));
            }
            if folders > 0 {
                contents = crate::tr!("{} · folders with everything inside: {}", contents, folders);
            }
            ui.label(RichText::new(contents).color(TEXT()));
            if only {
                ui.label(caption("Reviewing this list never starts a removal."));
            } else if permanent {
                ui.label(caption("Files skip the Trash. This cannot be undone.").color(DANGER()));
            } else {
                ui.label(caption(
                    "You can restore everything from the Trash. Space is freed after you empty it.",
                ));
            }
            ui.add_space(S3);
            let list_top = ui.cursor().top();
            let room = screen.y - 2.0 * S6 - S4 - chrome;
            let action = self.review_list(ui, &groups, room);
            let list_height = ui.cursor().top() - list_top;
            if careful > 0 && !only {
                ui.add_space(S2);
                egui::Frame::new()
                    .fill(ACCENT().gamma_multiply(0.14))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(S3 as i8, S2 as i8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(crate::tr!(
                                "{} of this is worth a look first: open the highlighted groups.",
                                crate::i18n::bytes(careful)
                            ))
                            .size(type_scale::caption())
                            .color(ACCENT()),
                        );
                    });
            }
            ui.add_space(S2);
            let apfs = "APFS clones can share blocks. Deleting a copy may free less than shown.";
            let short = screen.y < 600.0;
            let skipped = egui::Label::new(caption(
                "Locked, protected and changed items are skipped.",
            ));
            let skipped = if short { skipped.truncate() } else { skipped };
            let skipped = ui.add(skipped).on_hover_text(t("We skip locked items, protected paths, links and changed types. Quick clean rechecks rule roots and age limits."));
            if cfg!(target_os = "macos") {
                if short {
                    skipped.on_hover_text(t(apfs));
                } else {
                    ui.label(caption(apfs));
                }
            }
            ui.add_space(S3);

            let (mut cancel, mut apply) = (false, false);
            if only {
                cancel = ui.add(secondary("Close")).clicked();
            } else {
                let skip_label = t("Delete permanently, skipping the Trash");
                let skip_trash = |ui: &mut egui::Ui, value: &mut bool| {
                    ui.checkbox(value, skip_label);
                };
                let (text, label) = if self.delete_method == DeleteMethod::Permanent {
                    let text = crate::tr!("Delete permanently · {}", bytes);
                    let label = danger(&text);
                    (text, label)
                } else {
                    let text = crate::tr!("Move to Trash · {}", bytes);
                    let label = primary(&text);
                    (text, label)
                };
                // The checkbox shares the row with the buttons only when everything fits.
                let font = egui::TextStyle::Button.resolve(ui.style());
                let texts: f32 = [skip_label, t("Cancel"), &text]
                    .into_iter()
                    .map(|text| text_width(ui, text, font.clone()))
                    .sum();
                let spacing = ui.spacing();
                let around = 4.0 * spacing.button_padding.x
                    + spacing.icon_width
                    + spacing.icon_spacing
                    + 2.0 * spacing.item_spacing.x;
                let wide = texts + around + S6 <= ui.available_width();
                if !wide {
                    skip_trash(ui, &mut permanent);
                    ui.add_space(S2);
                }
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        apply = ui.add_enabled(count > 0, label).clicked();
                        cancel = ui.add(secondary("Cancel")).clicked();
                        if wide {
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                skip_trash(ui, &mut permanent);
                            });
                        }
                    });
                });
                let method = if permanent {
                    DeleteMethod::Permanent
                } else {
                    DeleteMethod::Trash
                };
                if method != self.delete_method {
                    self.delete_method = method;
                    self.delete_source.explicit = true;
                }
            }
            let measured = ui.min_rect().height() - list_height;
            if (measured - chrome).abs() > 0.5 {
                ctx.data_mut(|data| data.insert_temp(chrome_id, measured));
                ctx.request_repaint();
            }

            if cancel {
                self.close_review();
            } else if apply {
                self.apply_basket();
            } else if let Some(action) = action {
                self.apply_row_action(ctx, action);
            }
        });
    }

    fn close_review(&mut self) {
        self.confirm_delete = false;
        self.delete_source = Default::default();
    }

    fn apply_row_action(&mut self, ctx: &egui::Context, action: RowAction) {
        self.delete_source.explicit = true;
        match action {
            RowAction::Sort { by_path } => self.set_review_order(by_path),
            RowAction::Toggle(key) => self.delete_source.toggle(key),
            RowAction::Inspect(path) => {
                self.show_queued_item(&path);
                ctx.request_repaint();
            }
            RowAction::Remove(path) => self.remove_from_active_delete(&[path]),
            RowAction::RemoveGroup(key) => {
                let groups = self.delete_source.groups();
                let items = self.active_delete_items();
                let paths: Vec<PathBuf> = groups
                    .iter()
                    .filter(|group| group.key == key)
                    .flat_map(|group| &group.indices)
                    .map(|&index| items[index].path.clone())
                    .collect();
                self.remove_from_active_delete(&paths);
            }
        }
        if self.active_delete_items().is_empty() {
            self.close_review();
        }
    }

    fn review_list(
        &mut self,
        ui: &mut egui::Ui,
        groups: &Arc<[ReviewGroup]>,
        room: f32,
    ) -> Option<RowAction> {
        let shown: Vec<(&ReviewGroup, bool)> = groups
            .iter()
            .map(|group| (group, self.delete_source.is_open(&group.key)))
            .collect();
        let top = ui.cursor().top();
        let mut action = None;
        // Sorting only shows inside an open group.
        if shown
            .iter()
            .any(|(group, open)| *open && group.indices.len() > 1)
        {
            let mut by_path = self.delete_source.by_path;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut by_path, false, t("By size"));
                ui.selectable_value(&mut by_path, true, t("By path"));
            });
            if by_path != self.delete_source.by_path {
                action = Some(RowAction::Sort { by_path });
            }
        }
        let rows = shown
            .iter()
            .map(|(group, open)| 1 + if *open { group.indices.len() } else { 0 })
            .sum();
        let items = self.active_delete_items();
        let room = room - (ui.cursor().top() - top) - 2.0 * S2;
        egui::Frame::new()
            .stroke(egui::Stroke::new(1.0_f32, BORDER()))
            .fill(PANEL_2())
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(S3 as i8, S2 as i8))
            .show(ui, |ui| {
                // Before `show_rows`, which adds the spacing to every row height.
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical()
                    .id_salt("review_list")
                    .max_height(room.clamp(ROW_H, 7.0 * ROW_H))
                    .show_rows(ui, ROW_H, rows, |ui, range| {
                        ui.set_width(ui.available_width());
                        for row in range {
                            let Some((index, item)) = row_at(&shown, row) else {
                                break;
                            };
                            let (group, open) = shown[index];
                            let clicked = match item {
                                None => group_row(ui, group, open),
                                Some(item) => item_row(ui, &items[item], &group.base),
                            };
                            action = clicked.or(action.take());
                        }
                    });
            });
        action
    }

    /// Progress replaces the list while the worker runs.
    fn delete_progress_view(&self, ui: &mut egui::Ui) -> bool {
        let Some(progress) = &self.delete_progress else {
            return false;
        };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
        let fraction = progress.fraction();
        let elapsed = self
            .delete_started
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(0);
        let permanent = self.delete_method == DeleteMethod::Permanent;
        let headline = if permanent {
            crate::tr!(
                "Deleting permanently · {}/{} items",
                progress.items_done,
                progress.items_total
            )
        } else {
            crate::tr!(
                "Moving to Trash · {}/{} items",
                progress.items_done,
                progress.items_total
            )
        };
        ui.label(RichText::new(headline).size(type_scale::lead()).strong());
        ui.label(caption(crate::tr!(
            "{} files · {} folders · {} · {} errors · {}s",
            progress.files_done,
            progress.folders_done,
            crate::i18n::bytes(progress.displayed_bytes()),
            progress.error_count,
            elapsed
        )));
        ui.add_space(S3);
        ui.add(egui::ProgressBar::new(fraction.clamp(0.0, 1.0)).show_percentage());
        if !progress.current_path.as_os_str().is_empty() {
            let current = progress.current_path.display().to_string();
            ui.add(
                egui::Label::new(
                    RichText::new(&current)
                        .size(type_scale::caption())
                        .monospace()
                        .color(MUTED()),
                )
                .truncate(),
            )
            .on_hover_text(current);
        }
        if let Some(token) = &self.jobs.delete {
            crate::app::jobs::stop_button(ui, token);
        }
        true
    }
}

fn row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), ROW_H),
        Layout::right_to_left(Align::Center),
        add,
    );
}

fn group_row(ui: &mut egui::Ui, group: &ReviewGroup, open: bool) -> Option<RowAction> {
    let title = group.key.title();
    let mut action = None;
    let top = ui.next_widget_position();
    row(ui, |ui| {
        let hint = crate::tr!("Take off the list: {}", title);
        if icons::button(ui, Icon::Close, 28.0, &hint, true).clicked() {
            action = Some(RowAction::RemoveGroup(group.key.clone()));
        }
        ui.label(
            RichText::new(crate::i18n::bytes(group.bytes))
                .color(TEXT())
                .strong(),
        );
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
        // A fixed id keeps the focus here while rows appear and disappear around it.
        let id = egui::Id::new(("review_group", &group.key));
        let response = ui.interact(rect, id, egui::Sense::click());
        response.widget_info(|| {
            let mut label = format!("{title} · {}", group.location);
            if matches!(group.key, ReviewKey::Category { caution: true, .. }) {
                label = format!("{label} · {}", t("WORTH A LOOK"));
            }
            egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, open, label)
        });
        if ui.is_rect_visible(rect) {
            paint_group(ui, rect, group, &title, open, &response);
        }
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&group.location);
        if response.clicked() {
            action = Some(RowAction::Toggle(group.key.clone()));
        }
    });
    if top.y > ui.min_rect().top() + 1.0 {
        let x = ui.min_rect().x_range();
        ui.painter()
            .hline(x, top.y, egui::Stroke::new(1.0_f32, BORDER()));
    }
    action
}

fn paint_group(
    ui: &egui::Ui,
    rect: egui::Rect,
    group: &ReviewGroup,
    title: &str,
    open: bool,
    response: &egui::Response,
) {
    let painter = ui.painter();
    if response.has_focus() {
        painter.rect_stroke(
            rect.shrink(1.0),
            6,
            egui::Stroke::new(1.5_f32, ACCENT()),
            egui::StrokeKind::Inside,
        );
    }
    let chevron = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let at = |x: f32, size: f32| {
        let center = egui::pos2(rect.left() + x, rect.center().y);
        egui::Rect::from_center_size(center, egui::Vec2::splat(size))
    };
    let tint = if response.hovered() { TEXT() } else { MUTED() };
    icons::paint(painter, chevron, at(8.0, 16.0), tint);
    painter.rect_filled(at(26.0, 9.0), 2, group.key.color());
    let left = rect.left() + 40.0;
    let line = |text: &str, font: egui::FontId, color| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
        let width = (rect.right() - left - S3).max(40.0);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        painter.layout_job(job)
    };
    let name = line(
        title,
        egui::FontId::proportional(type_scale::body()),
        TEXT(),
    );
    let place = line(
        &group.location,
        egui::FontId::monospace(type_scale::mono()),
        MUTED(),
    );
    let y = rect.center().y - (name.size().y + place.size().y) * 0.5;
    let place_y = y + name.size().y;
    painter.galley(egui::pos2(left, y), name, TEXT());
    painter.galley(egui::pos2(left, place_y), place, MUTED());
}

/// The group already names the shared folder, so only the rest of the path is shown.
fn item_row(ui: &mut egui::Ui, item: &crate::app::BasketItem, base: &Path) -> Option<RowAction> {
    let mut action = None;
    let path = item.path.display().to_string();
    let short = item.path.strip_prefix(base).unwrap_or(&item.path);
    let short = short.display().to_string();
    row(ui, |ui| {
        if icons::button(ui, Icon::Close, 28.0, "Remove from review", true).clicked() {
            action = Some(RowAction::Remove(item.path.clone()));
        }
        if ui
            .small_button(t("Show in list"))
            .on_hover_text(&path)
            .clicked()
        {
            action = Some(RowAction::Inspect(item.path.clone()));
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(S4 + S3);
            let size = crate::i18n::bytes(item.bytes);
            path_size_row(ui, &short, &path, &size, ROW_H, 0.0);
        });
    });
    action
}
