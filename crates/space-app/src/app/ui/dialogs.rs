//! Modal windows: shortcuts, local snapshots, rules.

use crate::i18n::t;
use std::time::Duration;

use eframe::egui::{self, Align, Layout, RichText};

use crate::app::SpaceApp;
use crate::rules_panel::{self, RulesAction};
use crate::theme::metrics::{S2, S3, S4, S6};
use crate::theme::type_scale;
use crate::theme::{self, ACCENT, DANGER, MUTED, PANEL_2};
use crate::widgets::{caption, divider, ghost, primary, secondary};

pub(super) fn window(title: &'static str, ctx: &egui::Context) -> egui::Window<'static> {
    egui::Window::new(title)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .frame(
            egui::Frame::window(&ctx.style())
                .corner_radius(8)
                .inner_margin(egui::Margin::same(S6 as i8)),
        )
}

impl SpaceApp {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        self.palette_dialog(ctx);
        self.shortcuts_dialog(ctx);
        self.goto_dialog(ctx);
        self.review_dialog(ctx);
        self.delete_report_dialog(ctx);
        self.snapshots_dialog(ctx);
        self.rules_dialog(ctx);
        self.settings_dialog(ctx);
        self.about_dialog(ctx);
    }

    fn delete_report_dialog(&mut self, ctx: &egui::Context) {
        let report = &mut self.delete_report;
        if !report.open {
            return;
        }
        let shown = egui::Modal::new("delete_report".into()).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 72.0).clamp(160., 600.));
            ui.heading(t("Deletion report"));
            ui.label(&report.summary);
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 210.).clamp(56., 420.))
                .show_rows(ui, 26., report.errors.len(), |ui, range| {
                    for error in &report.errors[range] {
                        ui.add_sized(
                            [ui.available_width(), 26.],
                            egui::Label::new(error).truncate(),
                        )
                        .on_hover_text(error);
                    }
                });
            ui.horizontal_wrapped(|ui| {
                if ui.add(secondary("Copy full report")).clicked() {
                    ctx.copy_text(report.text());
                }
                if ui.add(primary("Close")).clicked() {
                    report.open = false;
                }
            });
        });
        if shown.should_close() {
            report.open = false;
        }
    }

    fn goto_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_goto {
            return;
        }
        let mut close = false;
        let mut go = false;
        window("Go to folder", ctx).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 80.0).min(480.0));
            ui.label(
                RichText::new(t("Go to folder"))
                    .size(type_scale::title())
                    .strong(),
            );
            ui.add_space(S2);
            ui.label(caption(
                "Enter an indexed path or folder on disk (supports ~)",
            ));
            ui.add_space(S2);
            let edit = ui.add_sized(
                [ui.available_width(), theme::metrics::CONTROL_H],
                egui::TextEdit::singleline(&mut self.goto_draft)
                    .hint_text(t("/Users/you/Library/Caches")),
            );
            if self.focus_goto && ui.memory(|m| m.top_modal_layer().is_none()) {
                edit.request_focus();
                self.focus_goto = false;
            }
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            ui.add_space(S3);
            ui.horizontal(|ui| {
                if ui.add(secondary("Cancel")).clicked() {
                    close = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(primary("Go")).clicked() {
                        go = true;
                    }
                });
            });
        });
        if go {
            let Some(path) = crate::links::parse_input(self.goto_draft.trim()) else {
                self.show_error(t("Invalid folder link").into());
                return;
            };
            if let Some(id) = self
                .tree
                .as_ref()
                .and_then(|t| crate::app::find_path(t, &path))
            {
                let is_dir = self
                    .tree
                    .as_ref()
                    .and_then(|t| t.try_node(id))
                    .is_some_and(|n| n.is_dir);
                if is_dir {
                    self.navigate(id, true);
                } else {
                    if let Some(parent) = self
                        .tree
                        .as_ref()
                        .and_then(|t| t.try_node(id))
                        .and_then(|n| n.parent)
                    {
                        self.navigate(parent, true);
                    }
                    self.select_single(id);
                }
                self.choosing_target = false;
                self.mode = crate::app::Mode::Explore;
                close = true;
            } else if path.is_dir() {
                self.choosing_target = false;
                self.start_scan(path, false);
                close = true;
            } else {
                self.show_error(crate::tr!("Folder not found: {}", path.display()));
            }
        }
        if close {
            self.show_goto = false;
        }
    }

    fn shortcuts_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let mut close = false;
        window("Keyboard shortcuts", ctx).show(ctx, |ui| {
            ui.label(
                RichText::new(t("Keyboard shortcuts"))
                    .size(type_scale::title())
                    .strong(),
            );
            ui.set_width((ctx.screen_rect().width() - 80.0).min(620.0));
            ui.add_space(S3);
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 220.0).max(120.0))
                .show(ui, |ui| {
            egui::Grid::new("shortcut_grid")
                .num_columns(2)
                .spacing([S6, S2])
                .show(ui, |ui| {
                    for action in crate::app::Shortcut::ALL {
                        ui.label(RichText::new(self.settings.bindings.label(action)).monospace().color(ACCENT()));
                        ui.label(t(action.label()));
                        ui.end_row();
                    }
                    for (keys, action) in [
                        ("⌘K", "Find a command, file or folder"),
                        ("⌘O", "Choose a folder to scan"),
                        ("F11   ⌃⌘F", "Toggle full screen"),
                        ("⌘L", "Go to folder"),
                        ("⌘F  or  /", "Search this scan"),
                        ("⌘A", "Select all listed items"),
                        ("⌘G", "Next match"),
                        ("⌘⇧G", "Previous match"),
                        ("⌥ ← → ↑ ↓", "Rings · around, inward or outward"),
                        ("Tab", "Focus the next panel"),
                        ("⇧Tab", "Focus the previous panel"),
                        ("↑ ↓", "Move through the tree"),
                        ("⇧↑↓  or  ⇧-click", "Select a range of items"),
                        ("→ ←", "Expand or collapse a folder; ← on a closed one goes to its parent"),
                        ("Space  or  ⌘Y", "Quick Look preview"),
                        ("Delete / ⌫", "Add or remove from Trash basket"),
                        ("⌘⌫", "Move basket to Trash"),
                        // Ctrl+Alt+Backspace and Ctrl+Alt+Delete can be system actions.
                        #[cfg(target_os = "macos")]
                        ("⌥⌘⌫", "Delete permanently (bypass Trash)"),
                        ("Enter", "Open a folder, show a file in Finder, or confirm"),
                        ("Esc", "Go to the parent folder"),
                        ("⌘↑","Select parent"),
                        ("⌘[", "Back"),
                        ("⌘]", "Forward"),
                        ("⌘← ⌘→", "Back / forward"),
                        ("⌘Z","Undo folder navigation"),
                        ("Home", "Jump to the scan root"),
                        ("⌥-click ▸", "Expand a whole branch"),
                        ("Double-click", "Open a folder"),
                        ("⌘-click", "Select or clear item"),
                        ("⌘1–4", "Switch the map style"),
                        ("⌘J", "Quick clean"),
                        ("⌘⇧C", "Copy the folder path"),
                        ("⌘,", "Settings"),
                        ("?", "This list"),
                    ] {
                        ui.label(RichText::new(t(keys)).monospace().color(ACCENT()));
                        ui.label(t(action));
                        ui.end_row();
                    }
                });
                });
            ui.add_space(S3);
            ui.label(caption(
                "Esc cancels a scan, closes a panel, clears search, then goes up. It never switches tabs.",
            ));
            ui.add_space(S3);
            if ui.add(secondary("Close")).clicked() {
                close = true;
            }
        });
        if close {
            self.show_shortcuts = false;
        }
    }

    fn snapshots_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_tm_panel {
            return;
        }
        let mut open = true;
        window("Local snapshots", ctx)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 80.0).min(460.0));
                ui.label(
                    RichText::new(t("Local snapshots"))
                        .size(type_scale::title())
                        .strong(),
                );
                ui.add_space(S2);
                let tm_n = self.tm_snapshots.iter().filter(|s| s.is_tm()).count();
                let other_n = self.tm_snapshots.len().saturating_sub(tm_n);
                ui.label(caption(
                    "Snapshots hold disk space that never appears as ordinary files. Deleting old Time Machine copies can release it.",
                ));
                ui.add_space(S3);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tm_n.to_string())
                            .size(type_scale::title())
                            .strong()
                            .color(ACCENT()),
                    );
                    ui.label("Time Machine");
                    if other_n > 0 {
                        ui.label(caption(crate::tr!("· {} macOS / other", other_n)));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !self.tm_loading && !self.tm_cleaning && !self.confirm_tm_clean,
                                ghost("Refresh"),
                            )
                            .clicked()
                        {
                            self.refresh_snapshots();
                        }
                    });
                });
                ui.add_space(S2);
                if self.tm_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(caption("Loading…"));
                    });
                } else if self.tm_snapshots.is_empty() {
                    ui.label(caption("No local snapshots."));
                } else {
                    egui::ScrollArea::vertical()
                        .max_height((ctx.screen_rect().height()-if self.confirm_tm_clean{434.}else{298.}).clamp(40.,240.))
                        .show(ui, |ui| {
                            for snap in &self.tm_snapshots {
                                egui::Frame::new()
                                    .fill(PANEL_2())
                                    .corner_radius(8)
                                    .inner_margin(egui::Margin::symmetric(S3 as i8, S2 as i8))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new(snap.label()).strong());
                                                ui.label(caption(snap.kind_label()));
                                            });
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let (text, color) = if !snap.is_tm() {
                                                        ("left alone", MUTED())
                                                    } else if snap.purgeable {
                                                        ("macOS can drop this", MUTED())
                                                    } else {
                                                        ("keeps disk used", ACCENT())
                                                    };
                                                    ui.label(caption(text).color(color));
                                                },
                                            );
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        });
                }
                ui.add_space(S3);
                divider(ui);
                ui.add_space(S3);
                let keep = usize::from(tm_n > 1);
                let remove = tm_n.saturating_sub(keep);
                ui.horizontal(|ui| {
                    if ui.add(secondary("Close")).clicked() {
                        self.show_tm_panel = false;
                        self.confirm_tm_clean = false;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let can = remove > 0 && !self.tm_cleaning && !self.tm_loading;
                        let label = if tm_n <= 1 {
                            t("Delete snapshot…").to_string()
                        } else {
                            crate::tr!("Delete {} old…", remove)
                        };
                        if ui.add_enabled(can, secondary(&label)).clicked() {
                            self.confirm_tm_clean = true;
                        }
                    });
                });
                if let Some(token)=&self.jobs.snapshots{crate::app::jobs::stop_button(ui,token);}else if self.confirm_tm_clean {
                    ui.add_space(S3);
                    egui::Frame::new()
                        .fill(PANEL_2())
                        .stroke(egui::Stroke::new(1.0_f32, DANGER().gamma_multiply(0.6)))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::same(S3 as i8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(if keep == 0 {
                                    t("Permanently delete this snapshot?").to_string()
                                } else {
                                    crate::tr!("Permanently delete {} oldest, keep the newest?", remove)
                                })
                                .strong(),
                            );
                            ui.label(caption(
                                "Snapshots do not go to Trash — this cannot be undone. macOS update snapshots are left alone.",
                            ));
                            ui.add_space(S2);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(!self.tm_cleaning, secondary("Cancel"))
                                    .clicked()
                                {
                                    self.confirm_tm_clean = false;
                                }
                                if ui
                                    .add_enabled(
                                        !self.tm_cleaning,
                                        egui::Button::new(
                                            RichText::new(t("Delete permanently"))
                                                .color(egui::Color32::WHITE)
                                                .strong(),
                                        )
                                        .fill(DANGER())
                                        .corner_radius(theme::metrics::RADIUS_CONTROL)
                                        .min_size(egui::vec2(0.0, theme::metrics::CONTROL_H)),
                                    )
                                    .clicked()
                                {
                                    self.apply_tm_clean();
                                }
                            });
                        });
                }
            });
        if !open {
            self.confirm_tm_clean = false;
            self.show_tm_panel = false;
        }
    }

    fn rules_dialog(&mut self, ctx: &egui::Context) {
        if !self.rules.open {
            return;
        }
        let mut open = true;
        let mut reveal: Option<String> = None;
        egui::Window::new(t("Cleanup rules"))
            .collapsible(false)
            .resizable(true)
            .open(&mut open)
            .default_size([
                (ctx.screen_rect().width() - 48.0).min(1040.0),
                (ctx.screen_rect().height() - 80.0).min(640.0),
            ])
            .min_width((ctx.screen_rect().width() - 48.).clamp(240., 640.))
            .max_size((ctx.screen_rect().size() - egui::vec2(40., 72.)).max(egui::vec2(240., 160.)))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 12.0])
            .show(ctx, |ui| {
                if self.rule_mgr.is_none() && self.rules.error.is_none() {
                    self.start_rule_mgr_load();
                }
                if let Some(mgr) = self.rule_mgr.as_mut() {
                    let report = self
                        .junk
                        .report()
                        .map(|report| (self.junk.report_version(), report));
                    match rules_panel::draw(
                        ui,
                        &mut self.rules,
                        mgr,
                        &mut self.settings.flags,
                        report,
                    ) {
                        RulesAction::Close => self.rules.open = false,
                        RulesAction::PrefsChanged => {
                            self.settings.save();
                            self.start_junk_scan();
                        }
                        RulesAction::Reveal(path) => reveal = Some(path),
                        RulesAction::None => {}
                    }
                } else if self.rule_mgr_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(t("Loading rules…"));
                    });
                    ctx.request_repaint_after(Duration::from_millis(50));
                } else if let Some(err) = &self.rules.error {
                    ui.colored_label(theme::DANGER(), err);
                    if ui.add(secondary("Close")).clicked() {
                        self.rules.open = false;
                    }
                }
            });
        if !open {
            self.rules.open = false;
        }
        if let Some(path) = reveal {
            self.reveal_rule_path(&path);
        }
    }

    fn settings_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let mut close = false;
        let mut clear_cache = false;
        let mut apply_excludes = false;
        let old_density = self.settings.density;
        let old_size = self.settings.font_size;
        let mut changed = false;

        window("Settings", ctx).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 80.0).min(580.0));
            if self.shortcut_editor.is_some() {
                egui::ScrollArea::vertical()
                    .id_salt("shortcut_editor")
                    .max_height((ctx.screen_rect().height()-100.).max(160.))
                    .show(ui, |ui| self.shortcut_controls(ui));
                return;
            }
            if self.pending_preferences.is_some(){
                self.preference_confirmation(ui);
                return;
            }
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Settings"))
                        .size(type_scale::title())
                        .strong(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(secondary("Close")).clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(S3);

            egui::ScrollArea::vertical()
                .id_salt("settings_scroll")
                .max_height((ctx.screen_rect().height() - 200.0).max(160.0))
                .show(ui, |ui| {
                    self.preference_controls(ui);
                    ui.add_space(S3);
                    ui.label(RichText::new(t("Privacy")).strong());
                    ui.label(caption(Self::ACCESS_TIP));
                    ui.label(caption("Telemetry is off. Space Scanner does not send usage statistics or scan reports automatically."));
                    ui.add_space(S3);
                    #[cfg(target_os = "macos")]
                    {
                        self.access_controls(ui);
                        changed |= ui.checkbox(&mut self.settings.menu_extra,t("Show Space Scanner in the menu bar")).changed();
                        changed |= ui.checkbox(&mut self.settings.touch_bar,t("Show folder and disk shortcuts on Touch Bar")).changed();
                        ui.add_space(S3);
                        if let Err(err)=crate::app::login::settings(ui) {
                            self.show_error(crate::tr!("Could not change login item · {}",err));
                        }
                        ui.add_space(S3);
                    }
                    self.update_controls(ui);
                    ui.add_space(S3);
                    ui.label(RichText::new(t("Appearance & Accessibility")).strong());
                    ui.add_space(4.0);
                    egui::Grid::new("settings_a11y_grid")
                        .num_columns(2)
                        .max_col_width((ui.available_width()-S4-2.)/2.)
                        .spacing([S4, S2])
                        .show(ui, |ui| {
                            ui.label(t("Default map view"));
                            egui::ComboBox::from_id_salt("set_def_view")
                                .selected_text(t(self.settings.default_view.label()))
                                .show_ui(ui, |ui| {
                                    for mode in crate::views::ViewMode::ALL {
                                        if ui
                                            .selectable_label(
                                                self.settings.default_view == mode,
                                                t(mode.label()),
                                            )
                                            .clicked()
                                        {
                                            self.settings.default_view = mode;
                                            changed = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label(t("Default size accounting"));
                            ui.horizontal_wrapped(|ui| {
                                for (mode, label) in [
                                    (space_core::SizeMode::OnDisk, "On disk"),
                                    (space_core::SizeMode::Apparent, "File size"),
                                ] {
                                    if ui
                                        .selectable_label(
                                            self.settings.default_size_mode == mode,
                                            t(label),
                                        )
                                        .clicked()
                                    {
                                        self.settings.default_size_mode = mode;
                                        changed = true;
                                    }
                                }
                            });
                            ui.end_row();

                            ui.label(t("Byte units"));
                            ui.horizontal_wrapped(|ui| {
                                for (unit, label) in [
                                    (crate::settings::ByteUnit::Binary, "IEC (KiB, MiB, GiB)"),
                                    (crate::settings::ByteUnit::Si, "Decimal (KB, MB, GB)"),
                                ] {
                                    if ui
                                        .selectable_label(self.settings.byte_unit == unit, t(label))
                                        .clicked()
                                    {
                                        self.settings.byte_unit = unit;
                                        crate::i18n::set_byte_unit(unit);
                                        self.geom = None;
                                        changed = true;
                                    }
                                }
                            });
                            ui.end_row();

                            ui.label(t("Language"));
                            ui.horizontal_wrapped(|ui| {
                                for (choice, label) in [
                                    (None, t("Automatic")),
                                    (
                                        Some(crate::i18n::Lang::En),
                                        crate::i18n::Lang::En.native_name(),
                                    ),
                                    (
                                        Some(crate::i18n::Lang::Ru),
                                        crate::i18n::Lang::Ru.native_name(),
                                    ),
                                ] {
                                    if ui
                                        .selectable_label(self.settings.language == choice, label)
                                        .clicked()
                                    {
                                        self.settings.language = choice;
                                        crate::i18n::set(
                                            choice.unwrap_or_else(crate::i18n::detect),
                                        );
                                        changed = true;
                                    }
                                }
                            });
                            ui.end_row();

                            ui.label(t("Chart palette"));
                            ui.vertical(|ui|{
                                use theme::ChartPalette;
                                ui.horizontal_wrapped(|ui|{
                                    for (value,label) in [(ChartPalette::Default,"Default"),(ChartPalette::Bright,"Tol Bright"),(ChartPalette::MediumContrast,"Tol Medium") ] {
                                        if ui.selectable_value(&mut self.settings.chart_palette,value,t(label)).changed(){
                                            self.settings.chart_palette.apply();
                                            self.geom=None;
                                            changed=true;
                                        }
                                    }
                                });
                                if let Some(colors)=self.settings.chart_palette.colors(){
                                    ui.horizontal_wrapped(|ui|{
                                        for &color in colors{
                                            let (rect,_)=ui.allocate_exact_size(egui::vec2(16.,12.),egui::Sense::hover());
                                            ui.painter().rect_filled(rect,2.,color);
                                        }
                                    });
                                }
                                ui.label(caption("Tol palettes support color vision differences."));
                            });
                            ui.end_row();

                            ui.label(t("High contrast"));
                            if ui
                                .checkbox(
                                    &mut self.settings.high_contrast,
                                    t("Higher text and border contrast"),
                                )
                                .changed()
                            {
                                theme::set_high_contrast(self.settings.high_contrast);
                                theme::set_skin(ctx, self.settings.skin);
                                self.geom = None;
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(t("Rings"));
                            changed |= ui
                                .checkbox(
                                    &mut self.settings.ring_click_zoom,
                                    t("Open folders with one click"),
                                )
                                .changed();
                            ui.end_row();

                            use crate::settings::ContentDensity;
                            ui.label(t("Navigation"));
                            if ui.checkbox(&mut self.settings.remember_folder,t("Remember the open folder on each volume")).changed(){
                                crate::locations::sanitize(&mut self.settings);
                                changed=true;
                            }
                            ui.end_row();
                            ui.label(t("List columns"));
                            ui.horizontal_wrapped(|ui|{
                                changed|=ui.checkbox(&mut self.settings.modified_column,t("Modified")).changed();
                                changed|=ui.checkbox(&mut self.settings.extension_column,t("File extension")).changed();
                            });
                            ui.end_row();
                            ui.label(t("Density"));
                            ui.horizontal_wrapped(|ui| {
                                for (value, label) in [
                                    (ContentDensity::Compact, "Compact"),
                                    (ContentDensity::Standard, "Standard"),
                                    (ContentDensity::Spacious, "Spacious"),
                                    (ContentDensity::LargeText,"Large text"),
                                ] {
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.settings.density,
                                            value,
                                            t(label),
                                        )
                                        .changed();
                                }
                            });
                            ui.end_row();
                            ui.label(t("Font size"));
                            ui.horizontal_wrapped(|ui|{
                                let mut size=self.settings.text_size();
                                if ui.add(egui::Slider::new(&mut size, crate::settings::AppSettings::FONT_SIZES).suffix(" pt")).changed(){
                                    self.settings.font_size=Some(size);
                                    changed=true;
                                }
                                if ui.selectable_label(self.settings.font_size.is_none(),t("Use density preset")).clicked(){
                                    self.settings.font_size=None;
                                    changed=true;
                                }
                            });
                            ui.end_row();
                            ui.label(t("Reduce motion"));
                            if ui
                                .checkbox(
                                    &mut self.settings.reduce_motion,
                                    t("Disable zoom and hover transitions"),
                                )
                                .changed()
                            {
                                theme::apply_motion(ctx, self.settings.reduce_motion);
                                if self.settings.reduce_motion {
                                    self.transition = None;
                                }
                                changed = true;
                            }
                            ui.end_row();
                        });

                    ui.add_space(S3);
                    divider(ui);
                    ui.add_space(S3);

                    ui.label(RichText::new(t("Scanning & Cache")).strong());
                    ui.add_space(4.0);
                    egui::Grid::new("settings_scan_grid")
                        .num_columns(2)
                        .max_col_width((ui.available_width()-S4-2.)/2.)
                        .spacing([S4, S2])
                        .show(ui, |ui| {
                            #[cfg(target_os="macos")]
                            {
                                ui.label(t("Live updates"));
                                changed|=ui.checkbox(&mut self.settings.watch_folder,t("Rescan the open folder after changes")).changed();
                                ui.end_row();
                            }
                            ui.label(t("Resume"));
                            changed |=ui.add_enabled(self.cache.is_some(),egui::Checkbox::new(&mut self.settings.checkpoint,t("Save folder listings during scans")))
                                .on_hover_text(t("Reuse interrupted listings on the next scan. File details are checked again.")).changed();
                            ui.end_row();
                            ui.label(t("Scan depth"));
                            ui.horizontal_wrapped(|ui|{
                                let mut limited=self.settings.scan_depth.is_some();
                                if ui.checkbox(&mut limited,t("Limit scan depth")).changed(){
                                    self.settings.scan_depth=limited.then_some(2);
                                    changed=true;
                                }
                                if let Some(depth)=&mut self.settings.scan_depth{
                                    changed|=ui.add(egui::DragValue::new(depth).range(0..=u16::MAX)).changed();
                                    ui.label(caption(t("Root = 0")));
                                }
                            });
                            ui.end_row();
                            ui.label(t("Scan profile"));
                            ui.horizontal_wrapped(|ui|{
                                use space_core::ScanProfile::*;
                                for (profile,label,hint) in [
                                    (Quick,"Quick","Skip hidden entries and group files below 4 MiB."),
                                    (Full,"Full","Include hidden entries and group files below 512 KiB."),
                                    (Deep,"Deep","Include hidden entries and list every file individually."),
                                ]{
                                    if ui.selectable_label(self.settings.profile()==Some(profile),t(label)).on_hover_text(t(hint)).clicked(){
                                        self.settings.select_profile(profile);
                                        changed=true;
                                    }
                                }
                                if self.settings.profile().is_none(){ui.label(caption("Custom"));}
                            });
                            ui.end_row();
                            ui.label(t("Small-file rollup threshold (KB)"));
                            let mut kb = self.settings.small_file_threshold_kb as i32;
                            let drag_resp =
                                ui.add(egui::DragValue::new(&mut kb).range(0..=16_384).speed(16));
                            if drag_resp.changed() {
                                self.settings.small_file_threshold_kb = kb.max(0) as u64;
                            }
                            if drag_resp.drag_stopped() || drag_resp.lost_focus() {
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(t("Scan threads"));
                            ui.horizontal_wrapped(|ui| {
                                let auto = self.settings.scan_threads == 0;
                                if ui.selectable_label(auto, t("Automatic")).clicked() {
                                    self.settings.scan_threads = 0;
                                    changed = true;
                                }
                                let mut threads = if auto {
                                    4u8
                                } else {
                                    self.settings.scan_threads
                                };
                                let slider_resp = ui.add(egui::Slider::new(&mut threads, 1..=16));
                                if slider_resp.changed() {
                                    self.settings.scan_threads = threads;
                                }
                                if slider_resp.drag_stopped() || slider_resp.lost_focus() {
                                    changed = true;
                                }
                            });
                            ui.end_row();

                            ui.label(t("Hidden files"));
                            if ui
                                .checkbox(
                                    &mut self.settings.skip_hidden,
                                    t("Skip dotfiles during scan"),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(t("Cross-mount volumes"));
                            if ui
                                .checkbox(
                                    &mut self.settings.cross_mount,
                                    t("Traverse mounted sub-filesystems"),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(t("Excluded names and paths"));
                            ui.horizontal_wrapped(|ui| {
                                let edit = ui.add(
                                    egui::TextEdit::singleline(&mut self.exclude_draft).char_limit(16384)
                                        .desired_width(220.0)
                                        .hint_text("node_modules, target"),
                                );
                                if edit.lost_focus() || ui.add(secondary("Apply")).clicked() {
                                    apply_excludes = true;
                                }
                            });
                            ui.end_row();

                            ui.label(t("Exclude globs (one per line)"));
                            changed |= ui
                                .add(
                                    egui::TextEdit::multiline(&mut self.settings.exclude_globs).char_limit(16384)
                                        .desired_width(220.0)
                                        .desired_rows(2)
                                        .hint_text("*.tmp\\nsrc/**/build"),
                                )
                                .changed();
                            ui.end_row();

                            ui.label(t("Insights row limit"));
                            let mut limit = self.settings.largest_limit as i32;
                            let limit_resp = ui.add(egui::Slider::new(&mut limit, 10..=500));
                            if limit_resp.changed() {
                                self.settings.largest_limit = limit.max(10) as usize;
                            }
                            if limit_resp.drag_stopped() || limit_resp.lost_focus() {
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(t("Index compression"));
                            changed |= ui
                                .add(egui::Slider::new(&mut self.settings.cache_level, 1..=9))
                                .on_hover_text(t("1 is fastest. 9 favors smaller indexes."))
                                .changed();
                            ui.end_row();

                            ui.label(t("Cache lifetime (days)"));
                            ui.horizontal_wrapped(|ui| {
                                let mut ttl = self.settings.cache_ttl_days as i32;
                                let ttl_resp = ui.add(egui::Slider::new(&mut ttl, 1..=365));
                                if ttl_resp.changed() {
                                    self.settings.cache_ttl_days = ttl.max(1) as u32;
                                }
                                if ttl_resp.drag_stopped() || ttl_resp.lost_focus() {
                                    changed = true;
                                }
                                if ui.add(secondary("Clear all")).clicked() {
                                    clear_cache = true;
                                }
                            });
                            ui.end_row();

                            if let Some(cache) = &self.cache {
                                ui.label(t("Saved scans"));
                                let dir = cache.dir().to_path_buf();
                                if ui
                                    .add(secondary("Open index folder"))
                                    .on_hover_text(dir.display().to_string())
                                    .clicked()
                                {
                                    self.open_path(ctx, dir, true);
                                }
                                ui.end_row();
                            }

                            ui.label(t("Trash confirmation"));
                            if ui
                                .checkbox(
                                    &mut self.settings.confirm_trash,
                                    t("Ask before moving items to Trash"),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            ui.end_row();
                            ui.label(t("Permanent delete"));
                            if ui
                                .checkbox(
                                    &mut self.settings.confirm_permanent_delete,
                                    t("Ask before permanently deleting items"),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            ui.end_row();
                        });
                });

            ui.add_space(S3);
            ui.label(caption("Scan options apply on your next scan or rescan."));
        });

        if old_density != self.settings.density || old_size != self.settings.font_size {
            self.settings.apply_text(ctx);
            self.geom = None;
        }
        if apply_excludes {
            self.settings.exclude_names = self
                .exclude_draft
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            changed = true;
        }
        if clear_cache {
            self.clear_all_cache();
        }
        if changed {
            self.settings.clamp();
            self.settings.save();
        }
        if close {
            self.close_settings();
        }
    }

    fn about_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let mut close = false;
        window("About Space Scanner", ctx).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 80.0).min(420.0));
            ui.label(
                RichText::new("Space Scanner")
                    .size(type_scale::display())
                    .strong(),
            );
            ui.label(caption(crate::tr!("Version {}", env!("CARGO_PKG_VERSION"))));
            ui.add_space(S3);
            ui.label(t(
                "Fast disk space analyzer and safe cleanup tool for macOS.",
            ));
            ui.add_space(S2);
            ui.label(caption(t("License: MIT")));
            self.update_controls(ui);
            ui.label(caption(t(
                "Moves items to Trash by default, with optional fast permanent deletion.",
            )));
            ui.add_space(S4);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(secondary("Close")).clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.show_about = false;
        }
    }
}
