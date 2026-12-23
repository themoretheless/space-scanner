//! Controls for the current search and reusable filters.
use crate::app::SpaceApp;
use crate::i18n::t;
use crate::icons::{self, Icon};
use crate::theme::{metrics::CONTROL_H, type_scale, ACCENT, MUTED, TEXT};
use crate::widgets::caption;
use eframe::egui::{self, RichText};

impl SpaceApp {
    fn add_extension(&mut self, value: String) {
        if value.is_empty()
            || self
                .filter
                .exts
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&value))
        {
            return;
        }
        if self.filter.exts.len() >= 64 {
            self.show_error(t("Remove a file extension before adding another.").into());
            return;
        }
        self.filter.exts.push(value);
        self.geom = None;
    }

    pub(super) fn search_box(&mut self, ui: &mut egui::Ui, width: f32) {
        if !self.filter_draft.is_empty()
            && icons::button(ui, Icon::Close, 28.0, "Clear search", true).clicked()
        {
            self.record_search();
            self.filter_draft.clear();
            self.filter.query.clear();
            self.filter.rebuild_regex();
            self.filter_edited_at = None;
            self.geom = None;
        }
        let edit = ui.add_sized(
            [width, CONTROL_H - 2.0],
            egui::TextEdit::singleline(&mut self.filter_draft)
                .id(super::Pane::Search.id())
                .margin(egui::vec2(8.0, 5.0))
                .hint_text(
                    RichText::new(t(if width < 190.0 {
                        "Search"
                    } else {
                        "Search this scan  ⌘F"
                    }))
                    .color(MUTED()),
                ),
        );
        ui.ctx().accesskit_node_builder(edit.id, |n| {
            n.set_role(egui::accesskit::Role::SearchInput);
            n.set_label(t("Search this scan"));
        });
        // egui takes the focus back while a modal of the last frame covers this field.
        if self.focus_filter && ui.memory(|m| m.top_modal_layer().is_none()) {
            edit.request_focus();
            self.focus_filter = false;
        }
        if edit.changed() {
            self.filter_edited_at = Some(std::time::Instant::now());
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(
                    self.settings.flags.debounce_filter_ms + 10,
                ));
        }
        if edit.lost_focus() && !self.filter_draft.is_empty() {
            self.record_search();
        }
    }

    fn extensions_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_width(280.);
        let custom: Vec<_> = self
            .filter
            .exts
            .iter()
            .filter(|e| {
                !["zip", "dmg", "mp4", "mov", "pkg", "iso", "log", "cache"].contains(&e.as_str())
            })
            .cloned()
            .collect();
        ui.horizontal_wrapped(|ui| {
            for ext in ["zip", "dmg", "mp4", "mov", "pkg", "iso", "log", "cache"]
                .into_iter()
                .chain(custom.iter().map(String::as_str))
            {
                let active = self.filter.exts.iter().any(|x| x.eq_ignore_ascii_case(ext));
                if ui.selectable_label(active, format!(".{ext}")).clicked() {
                    if let Some(pos) = self
                        .filter
                        .exts
                        .iter()
                        .position(|x| x.eq_ignore_ascii_case(ext))
                    {
                        self.filter.exts.remove(pos);
                    } else {
                        self.add_extension(ext.to_string());
                    }
                    self.geom = None;
                }
            }
        });
        ui.horizontal(|ui| {
            let r = ui.add_sized(
                [120.0, 26.0],
                egui::TextEdit::singleline(&mut self.ext_draft)
                    .char_limit(64)
                    .hint_text(t("Add ext (e.g. dmg)")),
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (enter || ui.button(t("Add")).clicked()) && !self.ext_draft.trim().is_empty() {
                let clean = self
                    .ext_draft
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                self.add_extension(clean);
                self.ext_draft.clear();
            }
        });
    }

    fn size_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_width(282.);
        for (name, min, max) in [
            ("Any size", 0, None),
            ("Up to 10 MiB", 0, Some(10)),
            ("100 MiB or more", 100, None),
            ("1 GiB or more", 1024, None),
            ("10 GiB or more", 10240, None),
        ] {
            if ui
                .selectable_label(
                    self.filter.min_size == min << 20
                        && self.filter.max_size == max.map(|m: u64| m << 20),
                    t(name),
                )
                .clicked()
            {
                self.apply_size_range(min, max);
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(caption(t("Min MiB")));
            let min = ui.add_sized(
                [58., 26.],
                egui::TextEdit::singleline(&mut self.min_mb_draft).char_limit(15),
            );
            ui.label(caption(t("Max MiB")));
            let max = ui.add_sized(
                [58., 26.],
                egui::TextEdit::singleline(&mut self.max_mb_draft).char_limit(15),
            );
            if min.changed() || max.changed() {
                self.commit_size_fields();
            }
        });
        if self
            .filter
            .max_size
            .is_some_and(|max| max < self.filter.min_size)
        {
            ui.label(caption(t("Enter a valid range in MiB.")).color(crate::theme::DANGER()));
        }
    }

    fn preset_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_width(280.);
        ui.add(
            egui::TextEdit::singleline(&mut self.preset_name)
                .hint_text(t("Filter name"))
                .char_limit(48),
        );
        if ui.button(t("Save current filter")).clicked() {
            match self.save_preset() {
                Ok(()) => self.settings.save(),
                Err(err) => self.show_error(t(err).to_owned()),
            }
        }
        let mut apply = None;
        let mut remove = None;
        egui::ScrollArea::vertical()
            .max_height(196.)
            .show(ui, |ui| {
                for (index, (name, _)) in self.settings.filter_presets.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized([226., 26.], egui::Button::new(name).truncate())
                            .on_hover_text(name)
                            .clicked()
                        {
                            apply = Some(index);
                        }
                        if icons::button(ui, Icon::Close, 24., "Remove saved filter", true)
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    });
                }
            });
        if let Some(index) = remove {
            self.settings.filter_presets.remove(index);
            self.settings.save();
        } else if let Some(index) = apply {
            self.use_preset(index);
            ui.close_menu();
        }
    }

    pub(super) fn filter_menu(&mut self, ui: &mut egui::Ui) {
        let count = self.filter.active_count();
        let label = if count > 0 {
            crate::tr!("Filter ({})", count)
        } else {
            t("Filter").to_string()
        };
        let color = if count > 0 { ACCENT() } else { TEXT() };
        ui.menu_button(RichText::new(label).color(color), |ui| {
            ui.set_width(300.);
            ui.menu_button(t("Size range"), |ui| self.size_menu(ui));
            ui.menu_button(t("Saved filters"), |ui| self.preset_menu(ui));
            ui.menu_button(t("Recent searches"), |ui| {
                ui.set_max_width(310.);
                let mut keep = self.settings.recent_queries.is_some();
                if ui
                    .checkbox(&mut keep, t("Keep history after restart"))
                    .changed()
                {
                    self.settings.recent_queries = keep.then(|| self.searches.clone());
                    self.settings.save();
                }
                let mut selected = None;
                for (query, regex) in &self.searches {
                    let caption = if *regex {
                        format!(".*  {query}")
                    } else {
                        query.clone()
                    };
                    if ui
                        .add(egui::Button::new(caption).truncate())
                        .on_hover_text(query)
                        .clicked()
                    {
                        selected = Some((query.clone(), *regex));
                    }
                }
                if let Some((query, regex)) = selected {
                    self.replay_search(query, regex);
                    ui.close_menu();
                }
                if ui
                    .add_enabled(
                        !self.searches.is_empty(),
                        egui::Button::new(t("Clear search history")),
                    )
                    .clicked()
                {
                    self.clear_searches();
                    self.settings.save();
                    ui.close_menu();
                }
            });

            ui.horizontal_wrapped(|ui| {
                for (previous, label) in [(true, "Previous match"), (false, "Next match")] {
                    if ui
                        .add_enabled(
                            self.filter.is_active() || !self.filter_draft.is_empty(),
                            egui::Button::new(t(label)),
                        )
                        .clicked()
                    {
                        self.jump_match(previous);
                        ui.close_menu();
                    }
                }
            });
            if ui
                .checkbox(&mut self.filter.use_regex, t("Regex"))
                .changed()
            {
                self.filter.query = self.filter_draft.clone();
                self.filter.rebuild_regex();
                self.filter_edited_at = None;
                self.geom = None;
            }
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.filter.exclude)
                        .hint_text(t("Exclude matching names"))
                        .char_limit(4096),
                )
                .changed()
            {
                self.filter.rebuild_regex();
                self.geom = None;
            }
            if ui
                .checkbox(&mut self.filter.inverted, t("Invert results"))
                .on_hover_text(t(
                    "Reverse all valid filter conditions, including name exclusions.",
                ))
                .changed()
            {
                self.geom = None;
            }
            if self.filter.regex_invalid {
                ui.label(
                    RichText::new(t("Invalid regex syntax"))
                        .size(type_scale::caption())
                        .color(crate::theme::DANGER()),
                );
            }
            if ui
                .checkbox(&mut self.filter.only_dirs, t("Folders only"))
                .changed()
            {
                self.filter.only_files = false;
                self.geom = None;
            }
            if ui
                .checkbox(&mut self.filter.only_files, t("Files only"))
                .changed()
            {
                self.filter.only_dirs = false;
                self.geom = None;
            }
            ui.separator();
            ui.menu_button(t("File extensions"), |ui| {
                egui::ScrollArea::vertical()
                    .max_height(252.)
                    .id_salt("filter_extensions")
                    .show(ui, |ui| self.extensions_menu(ui));
            });
            ui.separator();
            let mut remember = self.settings.saved_filter.is_some();
            if ui
                .checkbox(&mut remember, t("Remember filter after restart"))
                .changed()
            {
                self.settings.saved_filter = remember.then(Default::default);
                self.snapshot_filter();
                self.settings.save();
            }
            if ui.add_enabled(self.can_queue_filtered(),egui::Button::new(t("Add filtered rows to basket")))
                .on_hover_text(t("Current list only. Folders include their contents. Extension filters add files only."))
                .clicked(){
                self.queue_filtered();
                ui.close_menu();
            }
            if ui
                .add_enabled(
                    self.filter.is_active(),
                    egui::Button::new(t("Reset filter")),
                )
                .clicked()
            {
                self.reset_filters();
                ui.close_menu();
            }
        });
    }
}
