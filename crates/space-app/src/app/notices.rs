//! Surface failures across all window widths and tabs. Keep full text after
//! expiry so the persistent status and any error report remain usable.
use super::SpaceApp;
use crate::{i18n::t, theme};
use eframe::egui::{
    self,
    accesskit::{Live, Role},
};
use space_core::{NodeId, SpaceTree};
use std::time::Duration;
use std::{path::PathBuf, sync::Weak};

// Only repeat reads. An error in a deletion, restore or external action
// must never turn into a second attempt through a generic button.
pub(super) enum Retry {
    Scan(PathBuf),
    Subtree(Weak<SpaceTree>, NodeId),
    Junk,
    Downloads,
    Volumes,
}

impl Retry {
    fn ready(&self, app: &SpaceApp) -> bool {
        if app.busy
            || app.scan.is_some()
            || app.any_modal_open()
            || app.file_dialog.is_some()
            || app.tm_cleaning
        {
            return false;
        }
        match self {
            Self::Scan(_) => app.tree.is_none(),
            Self::Subtree(tree, id) => {
                !app.cache_offline
                    && app.tree.as_ref().is_some_and(|t| {
                        std::ptr::eq(tree.as_ptr(), t.as_ref()) && t.try_node(*id).is_some()
                    })
            }
            Self::Junk => !app.junk.loading,
            Self::Downloads => !app.downloads.loading,
            Self::Volumes => app.volume_deadline.is_none(),
        }
    }
    fn run(self, app: &mut SpaceApp) {
        if !self.ready(app) {
            return;
        }
        match self {
            Self::Scan(path) => app.start_scan(path, true),
            Self::Subtree(_, id) => app.incremental_rescan_dir(id),
            Self::Junk => app.start_junk_scan(),
            Self::Downloads => app.start_downloads_scan(),
            Self::Volumes => app.refresh_volumes_async(),
        }
    }
}

pub(super) struct ErrorNotice {
    retry: Option<Retry>,
    text: String,
    hide_at: Option<f64>,
}

impl SpaceApp {
    pub(super) fn show_error(&mut self, text: String) {
        self.status.clone_from(&text);
        self.error_notice = Some(ErrorNotice {
            retry: None,
            text,
            hide_at: None,
        });
    }

    pub(super) fn retryable_error(&mut self, text: String, retry: Retry) {
        self.show_error(text);
        if let Some(notice) = self.error_notice.as_mut() {
            notice.retry = Some(retry);
        }
    }

    pub(super) fn discard_retry(&mut self, predicate: impl FnOnce(&Retry) -> bool) {
        if self
            .error_notice
            .as_ref()
            .and_then(|notice| notice.retry.as_ref())
            .is_some_and(predicate)
        {
            self.error_notice = None;
        }
    }

    pub(super) fn status_color(&self, normal: egui::Color32) -> egui::Color32 {
        if self
            .error_notice
            .as_ref()
            .is_some_and(|n| n.text == self.status)
        {
            theme::DANGER()
        } else {
            normal
        }
    }

    pub(super) fn error_toast(&mut self, ctx: &egui::Context) {
        let can_retry = self
            .error_notice
            .as_ref()
            .and_then(|n| n.retry.as_ref())
            .is_some_and(|r| r.ready(self));
        let mut retry = false;
        let Some(notice) = self.error_notice.as_mut() else {
            return;
        };
        let now = ctx.input(|i| i.time);
        let deadline = notice.hide_at.get_or_insert(now + 8.);
        if now >= *deadline {
            return;
        }
        let width = (ctx.screen_rect().width() - 40.).clamp(140., 540.);
        let mut close = false;
        let response = egui::Area::new(egui::Id::new("operation_error"))
            .order(egui::Order::Foreground)
            .movable(false)
            .anchor(
                egui::Align2::CENTER_TOP,
                egui::vec2(0., theme::metrics::APP_BAR_H + 6.),
            )
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::PANEL())
                    .stroke(egui::Stroke::new(1.0_f32, theme::DANGER()))
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(t("Error"))
                                    .strong()
                                    .color(theme::DANGER()),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    close = ui.small_button(t("Close")).clicked();
                                    if can_retry {
                                        retry = ui.small_button(t("Retry")).clicked();
                                    }
                                },
                            );
                        });
                        ui.add(egui::Label::new(&notice.text).truncate())
                            .on_hover_text(&notice.text);
                    });
                ui.ctx().accesskit_node_builder(ui.id().with("alert"), |n| {
                    n.set_role(Role::Alert);
                    n.set_live(Live::Assertive);
                    n.set_live_atomic();
                    n.set_value(notice.text.clone());
                });
            });
        if retry {
            if let Some(request) = notice.retry.take() {
                self.error_notice = None;
                request.run(self);
                ctx.request_repaint();
            }
        } else if close {
            *deadline = now;
            notice.retry = None;
        } else {
            if response.response.contains_pointer() {
                *deadline = now + 8.;
            }
            ctx.request_repaint_after(Duration::from_secs_f64(*deadline - now));
        }
    }
}
