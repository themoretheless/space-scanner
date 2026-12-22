//! Stable polite regions. The macOS adapter reads the *value* and only
//! announces it when it changes, so hover and redraws must not affect it.
use super::{Mode, SpaceApp};
use eframe::egui::{
    self,
    accesskit::{Live, Role},
};

#[derive(Default)]
pub(super) struct Announcements {
    had_selection: bool,
    had_queue: bool,
    pub(super) scan: Option<String>,
    pub(super) quick_clean: Option<String>,
}

fn region(ctx: &egui::Context, name: &str, message: impl FnOnce() -> Option<String>) {
    ctx.accesskit_node_builder(egui::Id::new(("announcement", name)), |node| {
        node.set_role(Role::Status);
        if let Some(text) = message() {
            node.set_live(Live::Polite);
            node.set_live_atomic();
            node.set_value(text);
        }
    });
}

impl SpaceApp {
    pub(super) fn announce_changes(&mut self, ctx: &egui::Context) {
        let mut selection_seen = self.announcements.had_selection;
        region(ctx, "selection", || {
            if self.mode != Mode::Explore || self.choosing_target {
                return None;
            }
            if let Some((tree, id)) = self.tree.as_ref().zip(self.selected) {
                let n = tree.try_node(id)?;
                selection_seen = true;
                let path = crate::views::display_target(tree, id);
                let count = self.selected_set.len().max(1);
                let summary = if count > 1 {
                    crate::tr!("{} items selected", count)
                } else {
                    crate::tr!("Selected: {}", crate::i18n::node_label(n))
                };
                return Some(format!("{summary} · {path}"));
            }
            selection_seen.then(|| crate::i18n::t("Nothing selected").to_owned())
        });
        self.announcements.had_selection = selection_seen;
        let mut queue_seen = self.announcements.had_queue;
        region(ctx, "queue", || {
            let count = self.basket_len();
            queue_seen |= count > 0;
            queue_seen.then(|| {
                crate::tr!(
                    "Queued for review: {} · {}",
                    count,
                    crate::i18n::bytes(self.basket_bytes())
                )
            })
        });
        self.announcements.had_queue = queue_seen;
        region(ctx, "scan", || self.announcements.scan.clone());
        region(ctx, "quick_clean", || {
            self.announcements.quick_clean.clone()
        });
    }
}
