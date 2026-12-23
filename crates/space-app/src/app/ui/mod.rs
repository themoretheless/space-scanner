//! Interface layer. `app.rs` owns state, workers and keys; this module only draws.
//!
//! Layout contract (see docs/PLAN.md):
//!
//! - wide (>= 1180 pt): contents list + map + inspector side by side;
//! - medium (900–1180): contents list + map, details as a drawer over the map;
//! - narrow (< 900): one pane at a time (List | Map), location and search on a sub-bar in every width class.
//!
//! Global navigation is one row; location, search and progress have their own rows.

mod cleanup;
mod dialogs;
mod export_ui;
mod filters;
mod home;
mod insights;
mod palette;
mod panels;
mod review;
pub(super) use palette::Palette;
pub(super) use panels::Pane;
mod scan;
mod shell;
mod start_skins;
mod usage;

use eframe::egui;

use super::{Mode, SpaceApp};

/// Window-width class that decides which panes are shown together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Density {
    Narrow,
    Medium,
    Wide,
}

impl Density {
    pub(super) fn of(width: f32) -> Self {
        if width >= 1180.0 {
            Self::Wide
        } else if width >= 900.0 {
            Self::Medium
        } else {
            Self::Narrow
        }
    }
}

impl SpaceApp {
    /// Draw one frame of the whole interface.
    pub(super) fn ui(&mut self, ctx: &egui::Context) {
        let density = Density::of(ctx.screen_rect().width());
        let target = self.panel_target(ctx, density);
        if target.is_some() {
            // Clear the previous widget before traversal so a Tab from the last
            // panel cannot enqueue an additional jump on the following frame.
            ctx.memory_mut(|m| m.stop_text_input());
        }
        self.dialogs(ctx);
        self.app_bar(ctx, density);
        self.first_run_access_tip(ctx);
        self.basket_bar(ctx, density);
        match self.mode {
            Mode::Home => self.home_page(ctx, density),
            Mode::Clean => self.cleanup_page(ctx, density),
            Mode::Explore => self.usage_page(ctx, density),
        }
        self.announce_changes(ctx);
        self.error_toast(ctx);
        if self.palette.is_none() && ctx.memory(|m| m.top_modal_layer().is_none()) {
            if let Some(id) = self.return_focus.take() {
                ctx.memory_mut(|m| m.request_focus(id));
                ctx.request_repaint();
            }
        }
        if let Some(pane) = target {
            // Apply after egui has advanced its automatic widget focus.
            ctx.memory_mut(|m| m.request_focus(pane.id()));
            ctx.request_repaint();
        }
    }
}

fn source_breakdown(
    ui: &mut egui::Ui,
    quick: (usize, u64),
    downloads: (usize, u64),
    folders: (usize, u64),
) {
    for (label, (n, bytes)) in [
        ("From Quick clean", quick),
        ("From Downloads", downloads),
        ("From Folders", folders),
    ] {
        if n > 0 {
            ui.label(crate::widgets::caption(crate::tr!(
                "{}: {} · {}",
                crate::i18n::t(label),
                n,
                crate::i18n::bytes(bytes)
            )));
        }
    }
}
