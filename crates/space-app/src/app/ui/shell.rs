//! App bar: two primary tabs (Quick clean | Folders), location bar, and persistent action bar.

use eframe::egui::{self, Align, Color32, Layout, RichText};

use super::Density;
use crate::app::{Mode, SpaceApp};
use crate::i18n::{t, Lang};
use crate::icons::{self, Icon};
use crate::theme::metrics::{APP_BAR_H, S2, S3, S4};
use crate::theme::type_scale;
use crate::theme::{ACCENT, BG, BORDER, MUTED, PANEL, PANEL_2, TEXT};
use crate::widgets::{
    caption, count_noun, danger_secondary, ghost, primary, secondary, segmented, text_width,
};

impl SpaceApp {
    pub(in crate::app) const ACCESS_TIP:&'static str="Allow access only to folders you want to scan. You can decline. Skipped folders make totals incomplete. After changing access, scan again.";

    pub(super) fn first_run_access_tip(&mut self, ctx: &egui::Context) {
        if !self.settings.access_tip_pending || self.any_modal_open() {
            return;
        }
        egui::TopBottomPanel::top("access_tip")
            .frame(
                egui::Frame::new()
                    .fill(PANEL_2())
                    .inner_margin(egui::Margin::symmetric(S4 as i8, S2 as i8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    icons::show(ui, Icon::Folder, 16., ACCENT());
                    ui.strong(t("Folder access"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(secondary("Got it")).clicked() {
                            self.settings.access_tip_pending = false;
                            if self.review_path.is_none() {
                                if let Err(err) = self.settings.try_save() {
                                    self.show_error(crate::tr!(
                                        "Could not save preferences · {}",
                                        err
                                    ));
                                }
                            }
                        }
                    });
                });
                ui.label(t(Self::ACCESS_TIP));
            });
    }

    pub(in crate::app) fn workspace_header(&mut self, ui: &mut egui::Ui, d: Density, rtl: bool) {
        let leading = Layout::left_to_right(Align::Center);
        let trailing = Layout::right_to_left(Align::Center);
        let (leading, trailing) = if rtl {
            (trailing, leading)
        } else {
            (leading, trailing)
        };
        ui.allocate_ui_with_layout(ui.available_size_before_wrap(), leading, |ui| {
            ui.spacing_mut().item_spacing.x = S2;
            brand(ui, d != Density::Narrow);
            self.mode_tabs(ui);
            ui.with_layout(trailing, |ui| {
                self.more_menu(ui);
                if d == Density::Wide && self.scan.is_none() {
                    self.status_note(ui);
                }
            });
        });
    }

    pub(super) fn app_bar(&mut self, ctx: &egui::Context, d: Density) {
        let explore = self.mode == Mode::Explore && self.tree.is_some() && !self.choosing_target;

        egui::TopBottomPanel::top("app_bar")
            .exact_height(APP_BAR_H)
            .frame(
                egui::Frame::new()
                    .fill(PANEL())
                    .inner_margin(egui::Margin::symmetric(S4 as i8, 0))
                    .stroke(egui::Stroke::new(1.0_f32, BORDER())),
            )
            .show(ctx, |ui| {
                self.workspace_header(ui, d, crate::i18n::is_rtl(crate::i18n::get()));
            });

        if explore {
            egui::TopBottomPanel::top("sub_bar")
                .exact_height(48.0)
                .frame(
                    egui::Frame::new()
                        .fill(BG())
                        .inner_margin(egui::Margin::symmetric(S3 as i8, 0)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = S2;
                        if d == Density::Narrow {
                            if let Some(i) =
                                segmented(ui, &["List", "Map"], self.compact_map as usize)
                            {
                                self.compact_map = i == 1;
                            }
                        }
                        let search_w = if d == Density::Narrow { 130.0 } else { 200.0 };
                        let controls = if self.filter.is_active() || !self.filter_draft.is_empty() {
                            140.
                        } else {
                            94.
                        };
                        let budget = (ui.available_width() - search_w - controls - S4).max(0.0);
                        self.location(ui, budget);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            self.filter_menu(ui);
                            self.search_box(ui, search_w);
                        });
                    });
                });
        }
        if self.scan.is_some()
            || self.jobs.folder.is_some()
            || self.tm_cleaning
            || (self.mode == Mode::Explore && (self.junk.loading || self.downloads.loading))
        {
            egui::TopBottomPanel::top("scan_progress_bar")
                .frame(
                    egui::Frame::new()
                        .fill(PANEL())
                        .inner_margin(egui::Margin::symmetric(16, 4)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| self.scan_progress(ui));
                });
        }
    }

    /// Persistent bottom bar whenever items are checked for Trash.
    pub(super) fn basket_bar(&mut self, ctx: &egui::Context, d: Density) {
        let n = self.basket_len();
        if n == 0 {
            return;
        }
        let total_bytes = self.basket_bytes();
        let idle = !self.busy && self.scan.is_none();

        egui::TopBottomPanel::bottom("basket_bar")
            .frame(
                egui::Frame::new()
                    .fill(PANEL())
                    .stroke(egui::Stroke::new(1.0_f32, BORDER()))
                    .inner_margin(egui::Margin::symmetric(S4 as i8, S3 as i8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = S2;
                    ui.label(
                        RichText::new(crate::i18n::bytes(total_bytes))
                            .size(type_scale::lead())
                            .monospace()
                            .strong()
                            .color(ACCENT()),
                    );
                    let review = ui
                        .add_enabled(
                            idle,
                            egui::Link::new(RichText::new(count_noun(n, "item")).color(TEXT())),
                        )
                        .on_hover_text(t("Review basket"));
                    if review.clicked() {
                        self.review_basket();
                    }
                    if d != Density::Narrow {
                        ui.label(caption(
                            "· Space is released after emptying Trash in Finder.",
                        ));
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_enabled(idle, primary("Move to Trash…")).clicked() {
                            self.request_trash();
                        }
                        if ui
                            .add_enabled(idle, danger_secondary("Delete permanently…"))
                            .clicked()
                        {
                            self.request_permanent_basket();
                        }
                        if ui
                            .add_enabled(!self.busy, secondary("Clear selection"))
                            .clicked()
                        {
                            self.review.clear();
                            self.junk.clear_selection();
                            self.downloads.clear_selection();
                        }
                        if d != Density::Narrow && ui.add(ghost("Export list…")).clicked() {
                            self.export_basket_list();
                        }
                    });
                });
            });
    }

    fn mode_tabs(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(BG())
            .corner_radius(crate::theme::metrics::RADIUS_CONTROL)
            .inner_margin(egui::Margin::same(3))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (mode, icon, label, hint) in [
                    (
                        Mode::Home,
                        Icon::Home,
                        "Overview",
                        "How full the disk is and what can be freed",
                    ),
                    (
                        Mode::Clean,
                        Icon::Cleanup,
                        "Quick clean",
                        "Find & clean caches, logs and downloads · ⌘J",
                    ),
                    (
                        Mode::Explore,
                        Icon::Folder,
                        "Folders",
                        "Explore disk usage by folder",
                    ),
                ] {
                    if tab(ui, icon, label, self.mode == mode, true, hint).clicked() {
                        self.set_mode(mode);
                    }
                }
            });
    }

    /// Disk picker button + ← → ↑ + breadcrumbs, shortened from the left.
    fn location(&mut self, ui: &mut egui::Ui, budget: f32) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        if icons::button(
            ui,
            Icon::Disk,
            30.0,
            "Choose a folder or disk",
            !self.busy && self.scan.is_none(),
        )
        .clicked()
        {
            self.choosing_target = true;
        }
        let nav = |ui: &mut egui::Ui, enabled: bool, icon: Icon, hint: &str| {
            icons::button(ui, icon, 30.0, hint, enabled).clicked()
        };
        if nav(ui, !self.history_back.is_empty(), Icon::Back, "Back") {
            self.go_back();
        }
        if nav(ui, !self.history_fwd.is_empty(), Icon::Forward, "Forward") {
            self.go_forward();
        }
        let can_up = tree
            .try_node(self.focus)
            .is_some_and(|n| n.parent.is_some());
        if nav(ui, can_up, Icon::Up, "Parent folder · Esc") {
            self.go_up();
        }

        let avail = (budget - 4.0 * 30.0 - 4.0 * S2).max(0.0);
        let crumbs = tree.breadcrumb_names(self.focus);
        let chain = tree.path_to(self.focus);
        let font = egui::FontId::proportional(type_scale::body());
        let mut used = 0.0;
        let mut start = crumbs.len();
        for i in (0..crumbs.len()).rev() {
            let w = text_width(ui, &crumbs[i], font.clone()) + 24.0;
            if start < crumbs.len() && used + w > avail - 28.0 {
                break;
            }
            used += w;
            start = i;
        }
        let mut go = None;
        if start > 0
            && ui
                .add(egui::Button::new(RichText::new("…").color(MUTED())).frame(false))
                .on_hover_text(t("Show the path above"))
                .clicked()
        {
            go = Some(chain[start - 1]);
        }
        let mut remaining = (avail - if start > 0 { 28.0 } else { 0.0 }).max(0.0);
        for i in start..crumbs.len() {
            if i > start {
                icons::show(ui, Icon::ChevronRight, 12.0, MUTED());
            }
            let here = i + 1 == crumbs.len();
            let text = RichText::new(&crumbs[i])
                .size(type_scale::body())
                .color(if here { TEXT() } else { MUTED() });
            let text = if here { text.strong() } else { text };
            let width = if here {
                remaining.max(24.0)
            } else {
                f32::INFINITY
            };
            ui.scope(|ui| {
                ui.set_max_width(width.min(remaining.max(24.0)));
                if ui
                    .add(egui::Button::new(text).frame(false).truncate())
                    .on_hover_text(tree.path_string(chain[i]))
                    .clicked()
                    && !here
                {
                    go = Some(chain[i]);
                }
            });
            remaining = (remaining - text_width(ui, &crumbs[i], font.clone()) - 24.0).max(0.0);
        }
        if let Some(id) = go {
            self.navigate(id, true);
        }
    }

    fn scan_progress(&mut self, ui: &mut egui::Ui) {
        if let Some(token) = &self.jobs.snapshots {
            crate::app::jobs::stop_button(ui, token);
        }
        if self.mode == Mode::Explore
            && (self.junk.loading || self.downloads.loading)
            && ui.add(secondary("Stop quick clean")).clicked()
        {
            self.cancel_quick();
        }
        if self.scan.is_none() && self.jobs.folder.is_none() {
            return;
        }
        if ui
            .add(secondary("Cancel").min_size(egui::vec2(0.0, 30.0)))
            .clicked()
        {
            self.cancel_folder();
            return;
        }
        if self.jobs.folder.is_some() {
            ui.add(egui::Label::new(caption(&self.status)).truncate());
            return;
        }
        if let Some(scan) = self.scan.as_ref() {
            let paused = scan.is_paused();
            if ui
                .add(secondary(if paused { "Resume" } else { "Pause" }))
                .clicked()
            {
                if paused {
                    scan.resume()
                } else {
                    scan.pause()
                }
                self.announcements.scan = Some(
                    t(if paused {
                        "Scan resumed."
                    } else {
                        "Scan paused."
                    })
                    .into(),
                );
            }
            if scan.is_paused() {
                ui.label(caption("Scan paused."));
                return;
            }
        }
        let text = match &self.progress {
            Some(p) => crate::tr!(
                "Scanning · {} · {} files",
                crate::i18n::bytes(p.bytes_seen),
                p.files_seen
            ),
            None => t("Starting scan…").to_string(),
        };
        ui.add(egui::Label::new(caption(text)).truncate());
        let fraction = self.progress.as_ref().and_then(|p| p.estimated_fraction());
        ui.add(
            egui::ProgressBar::new(fraction.unwrap_or(0.0))
                .desired_width(56.0)
                .desired_height(4.0)
                .animate(fraction.is_none()),
        );
    }

    fn status_note(&mut self, ui: &mut egui::Ui) {
        if ui.available_width() < 120. {
            return;
        }
        if self.mode == Mode::Explore && !self.choosing_target {
            if let Some(tree) = self.tree.as_ref() {
                if let Some(node) = tree.try_node(self.focus) {
                    let width = (ui.available_width() * 0.35).min(180.);
                    ui.add_sized(
                        [width, 20.],
                        egui::Label::new(caption(&node.name).strong()).truncate(),
                    )
                    .on_hover_ui(|ui| {
                        ui.label(tree.path_string(self.focus));
                    });
                }
            }
        }
        if self.status.is_empty() {
            return;
        }
        #[cfg(target_os = "macos")]
        if !self.recovery.items.is_empty()
            && ui.available_width() > 240.0
            && ui
                .add_enabled(
                    !self.recovery.pending && !self.busy,
                    egui::Button::new(t("Put Back in Finder…")).small(),
                )
                .on_hover_text(t(
                    "Select the moved items in Trash, then choose File → Put Back in Finder.",
                ))
                .clicked()
        {
            self.select_trashed_items();
        }
        if !self.delete_report.errors.is_empty() && ui.small_button(t("Errors…")).clicked() {
            self.delete_report.open = true;
        }
        ui.add(
            egui::Label::new(caption(&self.status).color(self.status_color(MUTED()))).truncate(),
        )
        .on_hover_text(&self.status);
    }

    fn more_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(RichText::new(t("More")).color(TEXT()), |ui| {
            ui.set_min_width(220.0);
            if ui.button(t("Choose folder…  ⌘O")).clicked() {
                ui.close_menu();
                self.request_file_dialog(crate::app::FileAction::Scan);
            }
            let idle = self.scan.is_none() && !self.busy;
            let can_rescan = match self.mode {
                Mode::Home | Mode::Clean => idle && !self.junk.loading && !self.downloads.loading,
                Mode::Explore => self.tree.is_some() && idle,
            };
            if ui
                .add_enabled(
                    can_rescan,
                    egui::Button::new(t("Rescan everything"))
                        .shortcut_text(self.settings.bindings.label(crate::app::Shortcut::Rescan)),
                )
                .clicked()
            {
                match self.mode {
                    Mode::Home | Mode::Clean => self.start_quick_clean_scan(),
                    Mode::Explore => self.rescan_current(),
                }
                ui.close_menu();
            }
            if ui
                .add_enabled(
                    self.mode == Mode::Explore
                        && !self.choosing_target
                        && self.tree.is_some()
                        && idle,
                    egui::Button::new(t("Rescan this folder")).shortcut_text(
                        self.settings
                            .bindings
                            .label(crate::app::Shortcut::RescanFolder),
                    ),
                )
                .clicked()
            {
                self.incremental_rescan_focus();
                ui.close_menu();
            }
            if ui
                .add_enabled(self.tree.is_some(), egui::Button::new(t("Copy path  ⌘⇧C")))
                .clicked()
            {
                self.copy_focus_path(ui.ctx());
                ui.close_menu();
            }
            if self.mode == Mode::Explore
                && !self.choosing_target
                && ui
                    .add_enabled(
                        idle && self.parent_target().is_some(),
                        egui::Button::new(t("Select parent  ⌘↑")),
                    )
                    .clicked()
            {
                self.select_parent();
                ui.close_menu();
            }
            if ui.button(t("Go to folder…  ⌘L")).clicked() {
                self.open_goto_dialog();
                ui.close_menu();
            }
            ui.menu_button(t("Export"), |ui| {
                let has_tree = self.tree.is_some();
                if ui
                    .add_enabled(has_tree, egui::Button::new(t("HTML report…")))
                    .clicked()
                {
                    self.export_html();
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_tree, egui::Button::new(t("Copy email summary")))
                    .on_hover_text(t("Only totals and scan time are copied"))
                    .clicked()
                {
                    self.copy_email_body(ui.ctx());
                    ui.close_menu();
                }
                let has_selection = has_tree
                    && self.mode == Mode::Explore
                    && !self.choosing_target
                    && (self.selected.is_some() || !self.selected_set.is_empty());
                if ui
                    .add_enabled(has_selection, egui::Button::new(t("Selection CSV…")))
                    .clicked()
                {
                    self.export_selection(None);
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_selection, egui::Button::new(t("Copy selection as TSV")))
                    .clicked()
                {
                    self.export_selection(Some(ui.ctx()));
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_tree, egui::Button::new(t("Children CSV…")))
                    .clicked()
                {
                    self.export_children_csv();
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_tree, egui::Button::new(t("Largest files CSV…")))
                    .clicked()
                {
                    self.export_largest_csv();
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_tree, egui::Button::new(t("Tree TSV…")))
                    .clicked()
                {
                    self.export_tsv();
                    ui.close_menu();
                }
                ui.add_enabled_ui(has_tree && self.json_writer.is_none(), |ui| {
                    for (full, label) in [(false, "Summary JSON…"), (true, "Full tree JSON…")] {
                        if ui.button(t(label)).clicked() {
                            self.export_json(full, false);
                            ui.close_menu();
                        }
                    }
                    ui.menu_button(t("Compressed JSON"), |ui| {
                        for (full, label) in [(false, "Summary JSON…"), (true, "Full tree JSON…")]
                        {
                            if ui.button(t(label)).clicked() {
                                self.export_json(full, true);
                                ui.close_menu();
                            }
                        }
                    });
                });
                if ui
                    .add_enabled(has_tree, egui::Button::new(t("Sunburst SVG…")))
                    .clicked()
                {
                    self.export_sunburst_svg();
                    ui.close_menu();
                }
                if ui.button(t("Map PNG screenshot…")).clicked() {
                    self.request_file_dialog(crate::app::FileAction::Screenshot);
                    ui.close_menu();
                }
                if ui
                    .add_enabled(self.basket_len() > 0, egui::Button::new(t("Basket list…")))
                    .clicked()
                {
                    self.export_basket_list();
                    ui.close_menu();
                }
                #[cfg(target_os = "macos")]
                if let Some(file) = &self.last_exported_file {
                    let name = file.path.file_name().unwrap_or_default().to_string_lossy();
                    if ui
                        .add_sized(
                            [232., 26.],
                            egui::Button::new(format!("AirDrop · {name}…")).truncate(),
                        )
                        .on_hover_text(file.path.display().to_string())
                        .clicked()
                    {
                        self.airdrop_last_export();
                        ui.close_menu();
                    }
                }
                #[cfg(target_os = "macos")]
                if ui.button(t("Share…")).clicked() {
                    self.share_report_macos();
                    ui.close_menu();
                }
            });
            ui.separator();
            if ui.button(t("Cleanup rules…")).clicked() {
                self.open_rules_panel();
                ui.close_menu();
            }
            if cfg!(target_os = "macos") && ui.button(t("Local snapshots…")).clicked() {
                self.open_tm_panel();
                ui.close_menu();
            }
            #[cfg(target_os = "macos")]
            if !self.recovery.items.is_empty()
                && ui
                    .add_enabled(
                        !self.recovery.pending && idle,
                        egui::Button::new(t("Restore last Trash move in Finder…")),
                    )
                    .on_hover_text(t(
                        "Select the moved items in Trash, then choose File → Put Back in Finder.",
                    ))
                    .clicked()
            {
                self.select_trashed_items();
                ui.close_menu();
            }
            if !self.delete_report.errors.is_empty() && ui.button(t("Deletion report…")).clicked()
            {
                self.delete_report.open = true;
                ui.close_menu();
            }
            if ui.button(t("Open Trash")).clicked() {
                crate::widgets::open_user_trash();
                ui.close_menu();
            }
            ui.menu_button(t("Appearance"), |ui| {
                let cur = self.settings.skin.normalized_appearance();
                for skin in crate::theme::Skin::APPEARANCE {
                    if ui
                        .selectable_label(cur == skin, t(skin.appearance_label()))
                        .clicked()
                    {
                        self.settings.skin = skin;
                        crate::theme::set_skin(ui.ctx(), skin);
                        self.geom = None;
                        self.settings.save();
                        ui.close_menu();
                    }
                }
            });
            ui.menu_button(t("Language"), |ui| {
                for (choice, label) in [
                    (None, t("Automatic")),
                    (Some(Lang::En), Lang::En.native_name()),
                    (Some(Lang::Ru), Lang::Ru.native_name()),
                ] {
                    if ui
                        .selectable_label(self.settings.language == choice, label)
                        .clicked()
                    {
                        self.settings.language = choice;
                        crate::i18n::set(choice.unwrap_or_else(crate::i18n::detect));
                        self.settings.save();
                        ui.close_menu();
                    }
                }
            });
            let fullscreen = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
            if ui
                .button(t(if fullscreen {
                    "Exit full screen  F11"
                } else {
                    "Enter full screen  F11"
                }))
                .clicked()
            {
                Self::toggle_fullscreen(ui.ctx());
                ui.close_menu();
            }
            if ui.button(t("Keyboard shortcuts  ?")).clicked() {
                self.show_shortcuts = true;
                ui.close_menu();
            }
            ui.separator();
            if ui.button(t("Settings…  ⌘,")).clicked() {
                self.show_settings = true;
                ui.close_menu();
            }
            if ui.button(t("About Space Scanner")).clicked() {
                self.show_about = true;
                ui.close_menu();
            }
        });
    }
}

/// One destination: icon and label, filled when current.
fn tab(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    on: bool,
    enabled: bool,
    hint: &str,
) -> egui::Response {
    let id = egui::Id::new(("workspace-tab", label));
    let label = t(label);
    let font = egui::FontId::proportional(type_scale::body());
    let text_w = text_width(ui, label, font.clone());
    let size = egui::vec2(12.0 + 16.0 + 8.0 + text_w + 14.0, 32.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (_, rect) = ui.allocate_space(size);
    let resp = ui.interact(rect, id, sense);
    let hovered = resp.hovered() && enabled;
    let color = if !enabled {
        MUTED().gamma_multiply(0.5)
    } else if on || hovered {
        TEXT()
    } else {
        MUTED()
    };
    let painter = ui.painter();
    if on {
        painter.rect(
            rect,
            crate::theme::metrics::RADIUS_CONTROL as f32,
            PANEL_2(),
            egui::Stroke::new(1.0_f32, BORDER()),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        painter.rect_filled(
            rect,
            crate::theme::metrics::RADIUS_CONTROL as f32,
            PANEL_2().gamma_multiply(0.5),
        );
    }
    let rtl = ui.layout().prefer_right_to_left();
    let from_start = |offset: f32| {
        if rtl {
            rect.right() - offset
        } else {
            rect.left() + offset
        }
    };
    icons::paint(
        painter,
        icon,
        egui::Rect::from_center_size(
            egui::pos2(from_start(20.0), rect.center().y),
            egui::vec2(16.0, 16.0),
        ),
        if on { ACCENT() } else { color },
    );
    painter.text(
        egui::pos2(from_start(36.0), rect.center().y),
        if rtl {
            egui::Align2::RIGHT_CENTER
        } else {
            egui::Align2::LEFT_CENTER
        },
        label,
        font,
        color,
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, enabled, on, label)
    });
    ui.ctx().accesskit_node_builder(id, |n| {
        n.set_role(egui::accesskit::Role::Tab);
        n.clear_toggled();
        n.set_selected(on);
        n.set_description(t(hint));
    });
    if resp.has_focus() {
        crate::theme::paint_focus_ring(painter, rect);
    }
    resp.on_hover_text(t(hint))
}

/// Two-tone ring + name.
fn brand(ui: &mut egui::Ui, with_name: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
    let c = rect.center();
    let p = ui.painter();
    p.circle_stroke(c, 8.0, egui::Stroke::new(5.0_f32, ACCENT()));
    let blue = Color32::from_rgb(106, 169, 255);
    let arc: Vec<egui::Pos2> = (-40..=40)
        .step_by(8)
        .map(|deg| {
            let a = (deg as f32).to_radians();
            c + egui::vec2(a.cos(), a.sin()) * 8.0
        })
        .collect();
    p.add(egui::Shape::line(arc, egui::Stroke::new(5.0_f32, blue)));
    if with_name {
        ui.label(RichText::new("Space").size(type_scale::lead()).strong());
    }
}
