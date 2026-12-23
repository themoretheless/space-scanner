//! Export helpers (CSV, TSV, JSON, SVG, PNG screenshot, basket list) and macOS Share sheet.

use std::path::Path;

use eframe::egui;
use space_core::export;

use crate::app::SpaceApp;
use crate::largest_files::InsightTab;

fn report_language() -> export::ReportLanguage {
    match crate::i18n::get() {
        crate::i18n::Lang::En => export::ReportLanguage::En,
        crate::i18n::Lang::Ru => export::ReportLanguage::Ru,
    }
}

impl SpaceApp {
    fn save_text_export(&mut self, default_name: &str, contents: String) {
        self.request_file_dialog(crate::app::FileAction::Export {
            name: default_name.to_owned(),
            bytes: contents.into_bytes(),
        });
    }

    pub(in crate::app) fn export_children_csv(&mut self) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let csv = export::children_csv(&tree, self.focus, self.size_mode, 0);
        self.save_text_export("folder-contents.csv", csv);
    }

    pub(in crate::app) fn export_largest_csv(&mut self) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let csv = export::largest_csv(
            &tree,
            self.focus,
            self.size_mode,
            self.settings.largest_limit,
        );
        self.save_text_export("largest-files.csv", csv);
    }

    pub(super) fn export_insights_csv(&mut self, listing: &crate::app::caches::ContentsListing) {
        if let Some(h) = &listing.histogram {
            self.save_text_export("sizes.csv", h.csv());
            return;
        }
        let ids = &listing.ids;
        let Some(tree) = self.tree.clone() else {
            return;
        };
        if self.insight_tab == InsightTab::Types {
            let mut csv = String::from("extension,file_count,total_bytes\n");
            for (ext, bytes, count) in &self.largest.data().types {
                let label = if ext.is_empty() { "(none)" } else { ext };
                csv.push_str(&format!("{},{count},{bytes}\n", export::csv_escape(label)));
            }
            self.save_text_export("file-types.csv", csv);
        } else {
            let csv = export::rows_csv(&tree, ids, self.size_mode);
            self.save_text_export("insights.csv", csv);
        }
    }

    /// The highlighted rows are distinct from the cross-tab removal queue.
    /// Keep order and export exactly those rows, without expanding folders.
    pub(in crate::app) fn export_selection(&mut self, clipboard: Option<&egui::Context>) {
        let Some(tree) = &self.tree else {
            return;
        };
        let mut seen = std::collections::HashSet::new();
        let ids: Vec<_> = self
            .selected_set
            .iter()
            .copied()
            .chain(self.selected)
            .filter(|&id| {
                seen.insert(id)
                    && tree
                        .try_node(id)
                        .is_some_and(|n| id == tree.root || n.parent.is_some())
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        if let Some(ctx) = clipboard {
            ctx.copy_text(export::nodes_tsv(tree, &ids, self.size_mode));
            self.status = crate::tr!("Copied {} selected rows", ids.len());
        } else {
            self.save_text_export(
                "selection.csv",
                export::rows_csv(tree, &ids, self.size_mode),
            );
        }
    }

    pub(in crate::app) fn export_tsv(&mut self) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let mut nodes = vec![self.focus];
        nodes.extend_from_slice(tree.children(self.focus));
        let tsv = export::nodes_tsv(&tree, &nodes, self.size_mode);
        self.save_text_export("folder-contents.tsv", tsv);
    }

    pub(in crate::app) fn copy_email_body(&mut self, ctx: &egui::Context) {
        let Some(tree) = self.tree.as_ref() else {
            return;
        };
        let text = export::email_body(tree, self.focus, self.size_mode, report_language());
        if !text.is_empty() {
            ctx.copy_text(text);
            self.status = crate::i18n::t("Summary copied without file or folder names").into();
        }
    }

    pub(in crate::app) fn export_html(&mut self) {
        let Some(tree) = self.tree.as_ref() else {
            return;
        };
        let language = report_language();
        let html = export::report_html(tree, self.focus, self.size_mode, 200, language);
        self.save_text_export("storage-report.html", html);
    }

    pub(in crate::app) fn export_json(&mut self, full: bool, gzip: bool) {
        if self.json_writer.is_some() {
            return;
        }
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let scope = if full {
            export::JsonScope::Full
        } else {
            export::JsonScope::Summary {
                dir: self.focus,
                mode: self.size_mode,
                limit: 200,
            }
        };
        self.request_file_dialog(crate::app::FileAction::Json { tree, scope, gzip });
    }

    pub(in crate::app) fn export_sunburst_svg(&mut self) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let svg = export::sunburst_svg(
            &tree,
            self.focus,
            self.size_mode,
            self.settings.sunburst_rings,
            1024,
        );
        self.save_text_export("space-rings.svg", svg);
    }

    pub(in crate::app) fn export_basket_list(&mut self) {
        let items = self.basket_items();
        if items.is_empty() {
            return;
        }
        let mut out = String::from("bytes,path\n");
        for item in items {
            let s = item.path.to_string_lossy();
            out.push_str(&format!("{},{}\n", item.bytes, export::csv_escape(&s)));
        }
        self.save_text_export("trash-basket.csv", out);
    }

    /// `SPACE_UI_SHOT=/abs/out.png` renders one settled frame, saves it through
    /// the same writer the Finder export uses, and closes the window. A review on
    /// a host without screen-recording permission can still see the real UI.
    /// `SPACE_UI_SHOT_DELAY` (seconds, default 2) lets a scan finish first.
    pub(in crate::app) fn dev_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = &self.review_path else {
            return;
        };
        // A review shot of a chosen size must not depend on the geometry the window server or
        // the last interactive run restored, so the viewport is resized once here.
        let sized = egui::Id::new("space_dev_shot_sized");
        if !ctx
            .data(|data| data.get_temp::<bool>(sized))
            .unwrap_or(false)
        {
            if let Some([width, height]) = crate::review_size() {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(width, height)));
            }
            ctx.data_mut(|data| data.insert_temp(sized, true));
            ctx.request_repaint();
            return;
        }
        let requested = egui::Id::new("space_dev_shot_requested");
        if ctx
            .data(|data| data.get_temp::<bool>(requested))
            .unwrap_or(false)
        {
            // The writer clears the slot once the PNG is on disk.
            if self.pending_screenshot.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        let delay = std::env::var("SPACE_UI_SHOT_DELAY")
            .ok()
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .unwrap_or(2.0);
        if ctx.input(|input| input.time) < delay {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        self.pending_screenshot = Some(path.clone());
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        ctx.data_mut(|data| data.insert_temp(requested, true));
        ctx.request_repaint();
    }

    pub(in crate::app) fn handle_screenshot_events(&mut self, ctx: &egui::Context) {
        if self.pending_screenshot.is_none() {
            return;
        }
        let shot = ctx.input(|i| {
            i.raw.events.iter().find_map(|ev| match ev {
                egui::Event::Screenshot { image, .. } => Some(std::sync::Arc::clone(image)),
                _ => None,
            })
        });
        let Some(image) = shot else {
            return;
        };
        let Some(path) = self.pending_screenshot.take() else {
            return;
        };
        match write_png(&path, &image) {
            Ok(()) => {
                self.status = crate::tr!("Saved {}", path.display());
                self.last_exported_file = crate::app::shared_file::SharedFile::capture(path);
            }
            Err(e) => {
                self.show_error(crate::tr!("Export failed: {}", e));
            }
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(in crate::app) fn share_report_macos(&mut self) {
        let target = self
            .last_exported_file
            .as_ref()
            .and_then(|file| file.current())
            .map(Path::to_owned)
            .or_else(|| {
                let tree = self.tree.as_ref()?;
                let share_dir =
                    directories::ProjectDirs::from("com", "themoretheless", "SpaceScanner")
                        .map(|d| d.cache_dir().join("share"))
                        .unwrap_or_else(|| std::env::temp_dir().join("space-scanner-share"));
                let path =
                    share_dir.join(format!("space-scanner-report-{}.svg", std::process::id()));
                let svg = export::sunburst_svg(
                    tree,
                    self.focus,
                    self.size_mode,
                    self.settings.sunburst_rings,
                    1024,
                );
                space_clean::write_atomic(&path, svg.as_bytes()).ok()?;
                Some(path)
            });
        let Some(path) = target else {
            self.show_error(
                crate::i18n::t("Nothing to share yet — export or scan a folder first.").into(),
            );
            return;
        };
        if !self.present_share_sheet(&path) {
            self.show_error(crate::tr!(
                "Share sheet unavailable — saved at {}",
                path.display()
            ));
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn airdrop_last_export(&mut self) {
        let Some(file) = self.last_exported_file.as_ref().and_then(|f| f.current()) else {
            self.show_error(crate::i18n::t("File missing or changed. Export it again.").into());
            return;
        };
        if let Some(service) = crate::app::shared_file::present_airdrop(file) {
            self.active_share_picker = Some(service);
        } else {
            self.show_error(crate::tr!("AirDrop unavailable · {}", file.display()));
        }
    }

    #[cfg(target_os = "macos")]
    fn present_share_sheet(&mut self, path: &Path) -> bool {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2::{AnyThread, MainThreadMarker};
        use objc2_app_kit::{NSApplication, NSSharingServicePicker};
        use objc2_foundation::{NSPoint, NSRect, NSRectEdge, NSSize};

        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(window) = app.keyWindow().or_else(|| app.mainWindow()) else {
            return false;
        };
        let Some(view) = window.contentView() else {
            return false;
        };
        let Some(items) = crate::app::shared_file::items(path) else {
            return false;
        };
        let picker = unsafe {
            NSSharingServicePicker::initWithItems(NSSharingServicePicker::alloc(), &items)
        };
        let bounds = view.bounds();
        let y = if view.isFlipped() {
            bounds.origin.y + 40.0
        } else {
            bounds.origin.y + bounds.size.height - 40.0
        };
        let anchor = NSRect::new(
            NSPoint::new(bounds.origin.x + bounds.size.width * 0.5 - 12.0, y),
            NSSize::new(24.0, 24.0),
        );
        picker.showRelativeToRect_ofView_preferredEdge(anchor, &view, NSRectEdge::MinY);
        let retained_any: Retained<AnyObject> = Retained::into_super(Retained::into_super(picker));
        self.active_share_picker = Some(retained_any);
        true
    }

    #[cfg(not(target_os = "macos"))]
    #[allow(dead_code)]
    fn present_share_sheet(&mut self, _path: &Path) -> bool {
        false
    }
}

fn write_png(path: &Path, image: &egui::ColorImage) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let w = std::io::BufWriter::new(file);
    let mut enc = png::Encoder::new(w, image.size[0] as u32, image.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(image.as_raw())
        .map_err(|e| e.to_string())
}
