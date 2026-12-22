//! Translate native actions into the same requests as the visible controls.
use super::{FileAction, SpaceApp};
use crate::{
    i18n::{self, t},
    status::{Action, Status},
};
use egui::ViewportCommand;

impl SpaceApp {
    pub(super) fn offer_folder(&mut self, ctx: &egui::Context, path: std::path::PathBuf) {
        self.native_action(ctx, Action::Show);
        self.goto_draft = path.display().to_string();
        self.open_goto_dialog();
    }

    pub(super) fn poll_menu_extra(&mut self, ctx: &egui::Context) {
        if !self.settings.menu_extra {
            self.menu_extra = None;
            return;
        }
        let lang = i18n::get();
        if self
            .menu_extra
            .as_ref()
            .is_none_or(|(current, _)| *current != lang)
        {
            let labels = [
                t("Show Space Scanner"),
                t("Choose a folder to scan"),
                t("Refresh disks"),
            ];
            let Some(menu) = Status::install(ctx, labels) else {
                self.settings.menu_extra = false;
                self.show_error(t("Menu bar item unavailable").into());
                return;
            };
            self.menu_extra = Some((lang, menu));
        }
        if let Some(action) = self.menu_extra.as_ref().and_then(|(_, menu)| menu.take()) {
            self.native_action(ctx, action);
        }
    }

    pub(super) fn poll_touch_bar(&mut self, ctx: &egui::Context) {
        if !self.settings.touch_bar {
            self.touch_bar = None;
            return;
        }
        let lang = i18n::get();
        if self
            .touch_bar
            .as_ref()
            .is_none_or(|(current, _)| *current != lang)
        {
            // Restore the original responder before installing translated controls.
            self.touch_bar = None;
            let Some(bar) = space_app::macos::touch_bar::Controls::install(
                ctx,
                [t("Choose a folder to scan"), t("Refresh disks")],
            ) else {
                self.settings.touch_bar = false;
                self.show_error(t("Touch Bar unavailable").into());
                return;
            };
            self.touch_bar = Some((lang, bar));
        }
        if let Some(action) = self.touch_bar.as_ref().and_then(|(_, bar)| bar.take()) {
            self.native_action(ctx, action);
        }
    }

    pub(super) fn native_action(&mut self, ctx: &egui::Context, action: Action) {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        if self.any_modal_open() || self.file_dialog.is_some() {
            return;
        }
        match action {
            Action::Choose if !self.busy && self.scan.is_none() => {
                self.request_file_dialog(FileAction::Scan)
            }
            Action::Refresh if !self.volumes_loading => self.refresh_volumes_async(),
            _ => {}
        }
    }
}
