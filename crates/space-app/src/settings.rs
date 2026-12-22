//! Persisted app settings + feature flags (keeps 200-feature surface configurable).

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use space_core::SizeMode;

use crate::views::ViewMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ByteUnit {
    #[default]
    Binary,
    Si,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TreemapMode {
    #[default]
    Squarify,
    Strip,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureFlags {
    pub show_percent_parent: bool,
    pub debounce_filter_ms: u64,
    #[serde(default = "default_true")]
    pub show_shortcuts_hint: bool,
    #[serde(default = "default_two_u8", skip_serializing)]
    pub sunburst_depth: u8,
    /// File list strip under the central diagram.
    #[serde(default = "default_true")]
    pub show_files_under_map: bool,
    /// Include browser cookie rules in junk scans (off by default; signs you out of sites).
    #[serde(default)]
    pub scan_browser_cookies: bool,
    /// Include browser history rules in junk scans (off by default).
    #[serde(default)]
    pub scan_browser_history: bool,
}

fn default_true() -> bool {
    true
}

fn default_two_u8() -> u8 {
    2
}

fn default_two() -> usize {
    2
}

fn default_cache_level() -> u8 {
    space_core::CacheStore::DEFAULT_LEVEL
}

fn default_cache_ttl_days() -> u32 {
    14
}

fn default_small_file_kb() -> u64 {
    512
}

fn default_largest_limit() -> usize {
    100
}

fn default_cascade_depth() -> usize {
    5
}

fn default_cascade_row_height() -> f32 {
    48.0
}

impl Default for FeatureFlags {
    fn default() -> Self {
        Self {
            show_percent_parent: true,
            debounce_filter_ms: 150,
            show_shortcuts_hint: true,
            sunburst_depth: 2,
            show_files_under_map: true,
            scan_browser_cookies: false,
            scan_browser_history: false,
        }
    }
}

impl FeatureFlags {
    /// Master switches for cookies/history: off keeps those tags disabled via
    /// `tags_off` without mutating individual per-rule overrides in `prefs.rules`.
    pub fn apply_to_rule_prefs(
        &self,
        prefs: &mut space_clean::RulePrefs,
        _pack: &space_clean::RulePack,
    ) {
        for (on, tag) in [
            (self.scan_browser_cookies, "cookies"),
            (self.scan_browser_history, "history"),
        ] {
            prefs.tags_on.remove(tag);
            prefs.tags_off.remove(tag);
            if on {
                prefs.tags_on.insert(tag.into());
            } else {
                prefs.tags_off.insert(tag.into());
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RingColor {
    #[default]
    Automatic,
    Folder,
    ModifiedAge,
}
impl RingColor {
    pub const AGE_COLORS: [(egui::Color32, &'static str); 5] = [
        (egui::Color32::from_rgb(73, 142, 228), "Under 7 days"),
        (egui::Color32::from_rgb(64, 193, 190), "7–29 days"),
        (egui::Color32::from_rgb(244, 192, 77), "30–364 days"),
        (egui::Color32::from_rgb(211, 102, 62), "365 days or more"),
        (egui::Color32::from_rgb(127, 132, 144), "Unknown date"),
    ];
    pub fn age_legend() -> [(egui::Color32, &'static str); 5] {
        let mut legend = Self::AGE_COLORS;
        if let Some(colors) = crate::theme::ChartPalette::active().colors() {
            for ((color, _), &value) in legend.iter_mut().zip(colors) {
                *color = value;
            }
        }
        legend
    }
    fn age_bucket(modified: u64, scan: u64) -> usize {
        if modified == 0 || modified > scan {
            return 4;
        }
        match (scan - modified) / 86_400 {
            0..=6 => 0,
            7..=29 => 1,
            30..=364 => 2,
            _ => 3,
        }
    }

    pub fn override_color(self, node: &space_core::Node, scanned_at: u64) -> Option<egui::Color32> {
        match self {
            Self::Automatic => None,
            Self::Folder => Some(crate::theme::color_for(&node.name, node.is_dir)),
            Self::ModifiedAge => {
                Some(Self::age_legend()[Self::age_bucket(node.mtime_unix, scanned_at)].0)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContentDensity {
    Compact,
    #[default]
    Standard,
    Spacious,
    LargeText,
}

impl ContentDensity {
    fn apply(self, ctx: &egui::Context) {
        let (item, pad) = match self {
            Self::Compact => (egui::vec2(6., 3.), egui::vec2(8., 3.)),
            Self::Standard => (egui::vec2(8., 6.), egui::vec2(10., 5.)),
            Self::Spacious => (egui::vec2(8., 9.), egui::vec2(10., 7.)),
            Self::LargeText => (egui::vec2(8., 8.), egui::vec2(9., 5.)),
        };
        ctx.style_mut(|style| {
            style.spacing.item_spacing = item;
            style.spacing.button_padding = pad;
        });
    }

    pub fn row_height(self) -> f32 {
        match self {
            Self::Compact => 24.,
            Self::Standard => crate::theme::metrics::TREE_ROW_H,
            Self::Spacious => 38.,
            Self::LargeText => 42.,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[cfg(target_os = "macos")]
    #[serde(default)]
    pub menu_extra: bool,
    #[cfg(target_os = "macos")]
    #[serde(default)]
    pub touch_bar: bool,
    /// Set only for a new profile. Upgrading an existing profile is silent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub access_tip_pending: bool,
    #[serde(default)]
    pub bindings: crate::app::shortcuts::Bindings,
    #[serde(default)]
    pub chart_palette: crate::theme::ChartPalette,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filter_presets: Vec<(String, crate::views::ViewFilter)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent_queries: Option<Vec<(String, bool)>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_filter: Option<crate::views::ViewFilter>,
    #[serde(default)]
    pub remember_folder: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folder_history: Vec<crate::locations::Position>,
    #[serde(default)]
    pub extension_column: bool,
    #[serde(default)]
    pub modified_column: bool,
    #[serde(default)]
    pub muted_folders: bool,
    #[serde(default)]
    pub scan_depth: Option<u16>,
    #[serde(default)]
    pub checkpoint: bool,
    #[serde(default)]
    pub watch_folder: bool,
    #[serde(default)]
    pub density: ContentDensity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u8>,
    #[serde(default)]
    pub ring_color: RingColor,
    #[serde(default)]
    pub ring_click_zoom: bool,
    pub default_view: ViewMode,
    pub default_size_mode: SizeMode,
    pub flags: FeatureFlags,
    pub window_width: f32,
    pub window_height: f32,
    /// Interface language; `None` follows the system locale.
    #[serde(default)]
    pub language: Option<crate::i18n::Lang>,
    /// Visual skin; switched live from the More menu.
    #[serde(default)]
    pub skin: crate::theme::Skin,
    #[serde(default)]
    pub high_contrast: bool,
    #[serde(default)]
    pub reduce_motion: bool,
    #[serde(default = "default_true")]
    pub confirm_trash: bool,
    #[serde(default = "default_true")]
    pub confirm_permanent_delete: bool,
    #[serde(default = "default_cache_ttl_days")]
    pub cache_ttl_days: u32,
    #[serde(default = "default_cache_level")]
    pub cache_level: u8,
    #[serde(default = "default_small_file_kb")]
    pub small_file_threshold_kb: u64,
    #[serde(default)]
    pub skip_hidden: bool,
    #[serde(default)]
    pub cross_mount: bool,
    #[serde(default)]
    pub exclude_names: Vec<String>,
    #[serde(default)]
    pub exclude_globs: String,
    #[serde(default = "default_two")]
    pub sunburst_rings: usize,
    #[serde(default = "default_two")]
    pub treemap_depth: usize,
    #[serde(default)]
    pub treemap_mode: TreemapMode,
    #[serde(default)]
    pub byte_unit: ByteUnit,
    #[serde(default)]
    pub pinned_roots: Vec<PathBuf>,
    /// Worker count (`0` = automatic).
    #[serde(default)]
    pub scan_threads: u8,
    #[serde(default = "default_largest_limit")]
    pub largest_limit: usize,
    #[serde(default = "default_cascade_depth")]
    pub cascade_depth: usize,
    #[serde(default = "default_cascade_row_height")]
    pub cascade_row_height: f32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_view: ViewMode::Sunburst,
            #[cfg(target_os = "macos")]
            menu_extra: false,
            #[cfg(target_os = "macos")]
            touch_bar: false,
            access_tip_pending: false,
            bindings: Default::default(),
            filter_presets: Vec::new(),
            recent_queries: None,
            saved_filter: None,
            remember_folder: false,
            folder_history: Vec::new(),
            extension_column: false,
            modified_column: false,
            muted_folders: false,
            scan_depth: None,
            checkpoint: false,
            watch_folder: false,
            density: ContentDensity::default(),
            font_size: None,
            ring_color: RingColor::default(),
            ring_click_zoom: false,
            default_size_mode: SizeMode::OnDisk,
            flags: FeatureFlags::default(),
            window_width: 1280.0,
            window_height: 800.0,
            language: None,
            skin: crate::theme::Skin::default(),
            high_contrast: false,
            chart_palette: crate::theme::ChartPalette::default(),
            reduce_motion: false,
            confirm_trash: true,
            confirm_permanent_delete: true,
            cache_ttl_days: default_cache_ttl_days(),
            cache_level: default_cache_level(),
            small_file_threshold_kb: default_small_file_kb(),
            skip_hidden: false,
            cross_mount: false,
            exclude_names: Vec::new(),
            exclude_globs: String::new(),
            sunburst_rings: default_two(),
            treemap_depth: default_two(),
            treemap_mode: TreemapMode::default(),
            byte_unit: ByteUnit::default(),
            pinned_roots: Vec::new(),
            scan_threads: 0,
            largest_limit: default_largest_limit(),
            cascade_depth: default_cascade_depth(),
            cascade_row_height: default_cascade_row_height(),
        }
    }
}

pub(crate) fn settings_path() -> Option<PathBuf> {
    let base = directories::ProjectDirs::from("com", "themoretheless", "SpaceScanner")?;
    Some(base.config_dir().join("settings.json"))
}

impl AppSettings {
    pub const FONT_SIZES: std::ops::RangeInclusive<u8> = 13..=18;
    pub fn text_size(&self) -> u8 {
        self.font_size
            .filter(|n| Self::FONT_SIZES.contains(n))
            .unwrap_or(if self.density == ContentDensity::LargeText {
                17
            } else {
                14
            })
    }
    pub fn apply_text(&self, ctx: &egui::Context) {
        self.density.apply(ctx);
        crate::theme::type_scale::apply(ctx, self.text_size());
    }
    pub fn row_height(&self) -> f32 {
        self.density
            .row_height()
            .max(f32::from(self.text_size()) + 10.)
    }

    pub fn select_profile(&mut self, profile: space_core::ScanProfile) {
        let opts = profile.options();
        self.skip_hidden = opts.skip_hidden;
        self.small_file_threshold_kb = opts.small_file_threshold / 1024;
    }
    pub fn profile(&self) -> Option<space_core::ScanProfile> {
        space_core::ScanProfile::ALL.into_iter().find(|p| {
            let opts = p.options();
            self.skip_hidden == opts.skip_hidden
                && self.small_file_threshold_kb == opts.small_file_threshold / 1024
        })
    }

    pub fn load() -> Self {
        let Some(path) = settings_path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    pub(crate) fn load_from(path: &std::path::Path) -> Self {
        let Ok(bytes) = fs::read(path) else {
            return Self {
                access_tip_pending: true,
                ..Default::default()
            };
        };
        let mut settings: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        settings.clamp();
        settings
    }

    pub fn save(&self) {
        let _ = self.try_save();
    }

    pub fn try_save(&self) -> std::io::Result<()> {
        let path = settings_path()
            .ok_or_else(|| std::io::Error::other("Settings directory unavailable"))?;
        self.write_to(&path)
    }

    pub(crate) fn write_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        space_clean::write_atomic(path, &serde_json::to_vec_pretty(self)?)
            .map_err(std::io::Error::other)
    }

    pub fn apply_preferences(&mut self, ctx: &egui::Context) {
        use crate::{i18n, theme};
        self.skin = self.skin.normalized_appearance();
        self.clamp();
        theme::set_high_contrast(self.high_contrast);
        self.chart_palette.apply();
        theme::apply(ctx, self.skin);
        self.apply_text(ctx);
        theme::apply_motion(ctx, self.reduce_motion);
        i18n::set(self.language.unwrap_or_else(i18n::detect));
        i18n::set_byte_unit(self.byte_unit);
    }

    /// Clamps persisted numeric settings to safe UI & engine bounds.
    pub fn clamp(&mut self) {
        self.bindings.validate();
        self.font_size = self.font_size.filter(|n| Self::FONT_SIZES.contains(n));
        crate::locations::sanitize(self);
        self.filter_presets.truncate(16);
        if let Some(queries) = &mut self.recent_queries {
            queries.retain(|(s, _)| !s.trim().is_empty() && s.len() <= 4096);
            queries.truncate(12);
        }

        self.sunburst_rings = self.sunburst_rings.clamp(1, 4);
        self.flags.sunburst_depth = self.sunburst_rings.min(u8::MAX as usize) as u8;
        self.treemap_depth = self.treemap_depth.clamp(1, 4);
        self.cascade_depth = self.cascade_depth.clamp(2, 8);
        self.cascade_row_height = self.cascade_row_height.clamp(28.0, 72.0);
        self.cache_ttl_days = self.cache_ttl_days.clamp(1, 365);
        self.cache_level = self.cache_level.clamp(1, 9);
        self.small_file_threshold_kb = self.small_file_threshold_kb.clamp(0, 1_048_576);
        self.scan_threads = self.scan_threads.min(16);
        self.largest_limit = self.largest_limit.clamp(10, 500);
        self.flags.debounce_filter_ms = self.flags.debounce_filter_ms.clamp(0, 2_000);
        self.window_width = self.window_width.clamp(640.0, 7680.0);
        self.window_height = self.window_height.clamp(480.0, 4320.0);
    }

    /// Converts user scan settings into [`space_core::ScanOptions`].
    pub fn scan_options(&self) -> space_core::ScanOptions {
        space_core::ScanOptions {
            expected_items: None,
            small_file_threshold: self.small_file_threshold_kb.saturating_mul(1024),
            skip_hidden: self.skip_hidden,
            cross_mount: self.cross_mount,
            exclude_names: self.exclude_names.clone(),
            exclude_globs: self
                .exclude_globs
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            threads: (self.scan_threads > 0).then_some(self.scan_threads as usize),
            force_read_dir: false,
            checkpoint_dir: None,
            max_depth: self.scan_depth,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_age_uses_modification_at_snapshot_not_calendar_time() {
        let scan = 1_700_000_000;
        for (days, index) in [(0, 0), (6, 0), (7, 1), (29, 1), (30, 2), (364, 2), (365, 3)] {
            assert_eq!(RingColor::age_bucket(scan - days * 86400, scan), index);
        }
        assert_eq!(RingColor::age_bucket(0, scan), 4);
        assert_eq!(RingColor::age_bucket(scan + 1, scan), 4);
        assert_eq!(
            RingColor::AGE_COLORS
                .iter()
                .map(|(c, _)| c.to_array())
                .collect::<std::collections::HashSet<_>>()
                .len(),
            5
        );
        let settings = AppSettings {
            ring_color: RingColor::ModifiedAge,
            ..Default::default()
        };
        let parsed: AppSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(parsed.ring_color, RingColor::ModifiedAge);
    }

    #[test]
    fn profile_preserves_exclusions_and_recognizes_hand_edits() {
        let mut s = AppSettings {
            exclude_names: vec!["private".into()],
            scan_threads: 2,
            ..Default::default()
        };
        for profile in space_core::ScanProfile::ALL {
            s.select_profile(profile);
            assert_eq!(s.profile(), Some(profile));
            let opts = s.scan_options();
            assert_eq!(opts.exclude_names, ["private"]);
            assert_eq!(opts.threads, Some(2));
            assert!(!opts.uses_default_index());
            let restored: AppSettings =
                serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
            assert_eq!(restored.profile(), Some(profile));
        }
        s.small_file_threshold_kb = 501;
        assert_eq!(s.profile(), None);
    }

    #[test]
    fn imported_settings_cannot_enable_telemetry() {
        let defaults = serde_json::to_value(AppSettings::default()).unwrap();
        let mut incoming = defaults.clone();
        incoming["telemetry"] = true.into();
        incoming["flags"]["telemetry"] = true.into();
        let settings: AppSettings = serde_json::from_value(incoming).unwrap();
        assert_eq!(serde_json::to_value(settings).unwrap(), defaults);
        assert!(defaults.get("telemetry").is_none());
    }

    #[test]
    fn explicit_font_size_round_trips_and_presets_restore_without_drift() {
        let ctx = egui::Context::default();
        let mut settings = AppSettings {
            density: ContentDensity::Compact,
            ..Default::default()
        };
        for base in AppSettings::FONT_SIZES.chain([18, 14, 13]) {
            settings.font_size = Some(base);
            settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
            settings.clamp();
            settings.apply_text(&ctx);
            assert_eq!(
                ctx.style().text_styles[&egui::TextStyle::Body].size,
                f32::from(base)
            );
            assert!(settings.row_height() >= f32::from(base) + 10.);
            assert_eq!(ctx.style().spacing.item_spacing.y, 3.);
            assert!(crate::theme::type_scale::caption() >= 12.);
        }
        settings.font_size = Some(255);
        settings.clamp();
        assert_eq!(settings.font_size, None);
        settings.density = ContentDensity::LargeText;
        settings.apply_text(&ctx);
        assert_eq!(crate::theme::type_scale::body(), 17.);
    }

    #[test]
    fn density_is_persistent_and_spacing_is_reversible() {
        let ctx = egui::Context::default();
        for (density, y) in [
            (ContentDensity::Standard, 6.),
            (ContentDensity::Compact, 3.),
            (ContentDensity::Spacious, 9.),
            (ContentDensity::LargeText, 8.),
            (ContentDensity::Standard, 6.),
        ] {
            let cfg = AppSettings {
                density,
                ..Default::default()
            };
            let loaded: AppSettings =
                serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
            loaded.apply_text(&ctx);
            assert_eq!(ctx.style().spacing.item_spacing.y, y);
            let body = if density == ContentDensity::LargeText {
                17.
            } else {
                14.
            };
            assert_eq!(ctx.style().text_styles[&egui::TextStyle::Body].size, body);
            assert_eq!(crate::theme::type_scale::caption(), body - 2.);
        }
    }

    #[test]
    fn legacy_settings_json_deserializes_with_defaults() {
        let legacy = r#"{
            "default_view": "Sunburst",
            "default_size_mode": "OnDisk",
            "flags": {
                "show_percent_parent": true,
                "debounce_filter_ms": 150,
                "show_shortcuts_hint": true,
                "sunburst_depth": 2
            },
            "window_width": 1280.0,
            "window_height": 800.0
        }"#;
        let mut parsed: AppSettings = serde_json::from_str(legacy).expect("parse legacy json");
        assert!(!parsed.access_tip_pending);
        parsed.clamp();
        assert!(!parsed.high_contrast);
        assert!(!parsed.reduce_motion);
        assert!(parsed.confirm_trash);
        assert!(parsed.confirm_permanent_delete);
        assert_eq!(parsed.cache_ttl_days, 14);
        assert_eq!(parsed.cache_level, 3);
        assert_eq!(parsed.small_file_threshold_kb, 512);
        assert_eq!(parsed.sunburst_rings, 2);
        assert_eq!(parsed.treemap_depth, 2);
        assert_eq!(parsed.treemap_mode, TreemapMode::Squarify);
        assert_eq!(parsed.byte_unit, ByteUnit::Binary);
        assert!(parsed.pinned_roots.is_empty());
        assert_eq!(parsed.scan_options().small_file_threshold, 512 * 1024);
    }

    #[test]
    fn dismissed_map_hint_survives_save_and_load() {
        let mut settings = AppSettings::default();
        settings.flags.show_shortcuts_hint = false;
        let json = serde_json::to_string(&settings).expect("serialize");
        let parsed: AppSettings = serde_json::from_str(&json).expect("parse");
        assert!(!parsed.flags.show_shortcuts_hint);
    }
}
