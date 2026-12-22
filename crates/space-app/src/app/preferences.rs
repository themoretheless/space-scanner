//! Explicit confirmation for preference changes that replace multiple values.
use super::{AppSettings, SizeMode, SpaceApp};
use crate::settings::{ByteUnit, ContentDensity, RingColor, TreemapMode};
use crate::{
    i18n::t,
    widgets::{primary, secondary},
};
use eframe::egui;
use std::sync::Arc;
use std::{fs, io::Read, path::Path};

const MAX_BYTES: u64 = 64 * 1024;
const VERSION: u16 = 1;

// A single allowlist defines both directions. Do not include paths, history,
// permissions, deletion policy, login items or browser scanning flags.
macro_rules! portable_preferences {
    ($($field:ident : $ty:ty),+ $(,)?) => {
        #[derive(serde::Serialize,serde::Deserialize,PartialEq)]
        #[serde(deny_unknown_fields)]
        pub(super) struct Portable {
            schema_version:u16,
            $($field:$ty,)+
        }

        impl From<&AppSettings> for Portable {
            fn from(current:&AppSettings)->Self {
                Self{schema_version:VERSION,$($field:current.$field,)+}
            }
        }
        impl Portable {
            fn merge(&self,mut settings: AppSettings)->AppSettings {
                $(settings.$field=self.$field;)+
                settings
            }
        }
    };
}
portable_preferences! {
    language:Option<crate::i18n::Lang>,
    skin: crate::theme::Skin,
    chart_palette: crate::theme::ChartPalette,
    high_contrast:bool,
    reduce_motion:bool,
    density: ContentDensity,
    font_size:Option<u8>,
    byte_unit:ByteUnit,
    default_view:crate::views::ViewMode,
    default_size_mode:SizeMode,
    extension_column:bool,
    modified_column:bool,
    muted_folders:bool,
    ring_color:RingColor,
    ring_click_zoom:bool,
    sunburst_rings:usize,
    treemap_depth:usize,
    treemap_mode:TreemapMode,
    cascade_depth:usize,
    cascade_row_height:f32,
}

impl Portable {
    fn read(path: &Path) -> std::io::Result<Self> {
        let invalid = |msg| std::io::Error::new(std::io::ErrorKind::InvalidData, t(msg).to_owned());
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return Err(invalid("Choose a regular JSON file up to 64 KiB"));
        }
        let mut buf = Vec::new();
        fs::File::open(path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut buf)?;
        if buf.len() as u64 > MAX_BYTES {
            return Err(invalid("Choose a regular JSON file up to 64 KiB"));
        }
        let payload: Self =
            serde_json::from_slice(&buf).map_err(|_| invalid("Invalid preferences file"))?;
        if payload.schema_version != VERSION {
            return Err(invalid("Unsupported preferences version"));
        }
        let mut checked = payload.merge(AppSettings::default());
        checked.clamp();
        checked.skin = checked.skin.normalized_appearance();
        if payload != Self::from(&checked) {
            return Err(invalid("Invalid preferences file"));
        }
        Ok(payload)
    }
}

pub(super) enum PreferenceChange {
    Reset,
    Import(Portable),
}
impl SpaceApp {
    pub(super) fn close_settings(&mut self) {
        self.shortcut_editor = None;
        self.pending_preferences = None;
        self.show_settings = false;
    }

    pub(super) fn set_size_mode(&mut self, mode: SizeMode) {
        if self.size_mode == mode {
            return;
        }
        self.size_mode = mode;
        if let Some(tree) = &mut self.tree {
            Arc::make_mut(tree).sort_children_by(mode);
            self.caches.bump_tree_epoch();
        }
        self.geom = None;
        self.invalidate_largest();
        self.schedule_largest();
    }

    pub(super) fn preference_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.add(secondary("Import settings…")).clicked() {
                self.request_file_dialog(super::FileAction::ImportSettings);
            }
            if ui.add(secondary("Export settings…")).clicked() {
                match serde_json::to_vec_pretty(&Portable::from(&self.settings)) {
                    Ok(bytes) => self.request_file_dialog(super::FileAction::ExportSettings(bytes)),
                    Err(err) => self.show_error(crate::tr!("Export failed: {}", err)),
                }
            }
            if ui.add(secondary("Reset defaults…")).clicked() {
                self.pending_preferences = Some(PreferenceChange::Reset);
            }
            self.edit_shortcuts(ui);
        });
        ui.label(crate::widgets::caption(
            "Only language, appearance, units and map settings travel with the file.",
        ));
    }

    pub(super) fn preview_preferences(&mut self, path: &Path) {
        if !self.show_settings {
            return;
        }
        self.pending_preferences = None;
        match Portable::read(path) {
            Ok(values) => self.pending_preferences = Some(PreferenceChange::Import(values)),
            Err(err) => self.show_error(crate::tr!("Could not import preferences · {}", err)),
        }
    }

    pub(super) fn preference_confirmation(&mut self, ui: &mut egui::Ui) {
        let Some(change) = &self.pending_preferences else {
            return;
        };
        let (message, action) = match change {
            PreferenceChange::Import(_)=>("Apply the language, appearance, units and map settings from this file? Your folders, history, scan options and safety settings will stay.", "Apply settings"),
            PreferenceChange::Reset=>("Reset preferences and clear recent folders and searches? Your scan, pins, exclusions and filter presets will stay.", "Reset defaults"),
        };
        ui.label(t(message));
        ui.add_space(10.);
        ui.horizontal_wrapped(|ui| {
            if ui.add(secondary("Cancel")).clicked() {
                self.pending_preferences = None;
            } else if ui.add(primary(action)).clicked() {
                if let Err(err) = self.commit_preferences(ui.ctx(), AppSettings::try_save) {
                    self.show_error(crate::tr!("Could not save preferences · {}", err));
                }
            }
        });
    }

    pub(super) fn commit_preferences(
        &mut self,
        ctx: &egui::Context,
        save: impl FnOnce(&AppSettings) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let Some(change) = &self.pending_preferences else {
            return Ok(());
        };
        let (mut next, clear_history, status) = match change {
            PreferenceChange::Import(values) => (
                values.merge(self.settings.clone()),
                false,
                "Preferences imported",
            ),
            PreferenceChange::Reset => (
                AppSettings {
                    pinned_roots: self.settings.pinned_roots.clone(),
                    exclude_names: self.settings.exclude_names.clone(),
                    exclude_globs: self.settings.exclude_globs.clone(),
                    filter_presets: self.settings.filter_presets.clone(),
                    ..Default::default()
                },
                true,
                "Preferences reset",
            ),
        };
        next.clamp();
        // Keep the dialog and current preferences intact on write failure.
        save(&next)?;
        next.apply_preferences(ctx);
        self.settings = next;
        if clear_history {
            self.reset_filters();
            self.searches.clear();
        }
        self.exclude_draft = self.settings.exclude_names.join(", ");
        self.view = self.settings.default_view;
        self.transition = None;
        self.geom = None;
        self.set_size_mode(self.settings.default_size_mode);
        self.status = t(status).into();
        self.close_settings();
        ctx.request_repaint();
        Ok(())
    }
}
