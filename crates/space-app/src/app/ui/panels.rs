//! Keyboard landmarks for the folder workspace. Leave ordinary widgets,
//! popups and modal dialogs in egui's own focus order.
use super::{Density, Mode, SpaceApp};
use eframe::egui::{self, Id, Key};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum Pane {
    Search,
    List,
    Map,
    Details,
}

impl Pane {
    pub(in crate::app) fn id(self) -> Id {
        Id::new(("workspace-pane", self as u8))
    }

    pub(in crate::app) fn navigation_focus(ctx: &egui::Context) -> bool {
        ctx.memory(|m| {
            [Self::List, Self::Map, Self::Details]
                .iter()
                .any(|p| m.has_focus(p.id()))
        })
    }

    pub(super) fn show(self, ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui)) {
        let rect = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        let ctx = ui.ctx().clone();
        ctx.accesskit_node_builder(self.id(), |n| n.set_role(egui::accesskit::Role::Group));
        ctx.with_accessibility_parent(self.id(), || draw(ui));
        if !rect.is_positive() {
            return;
        }
        let response = ui.interact(rect, self.id(), egui::Sense::focusable_noninteractive());
        let label = match self {
            Self::List => "Folder contents",
            Self::Map => "Map",
            Self::Details => "Details",
            Self::Search => "Search",
        };
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Other, true, crate::i18n::t(label))
        });
        ctx.accesskit_node_builder(self.id(), |n| n.set_role(egui::accesskit::Role::Group));
        if response.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    self.id(),
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
            crate::theme::paint_focus_ring(ui.painter(), rect.shrink(1.));
        }
    }
}

impl SpaceApp {
    pub(super) fn panel_target(&self, ctx: &egui::Context, density: Density) -> Option<Pane> {
        let reverse = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key: Key::Tab,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.is_none() || *modifiers == egui::Modifiers::SHIFT => {
                    Some(modifiers.shift)
                }
                _ => None,
            })
        })?;
        if self.mode != Mode::Explore
            || self.choosing_target
            || self.tree.is_none()
            || self.any_modal_open()
            || ctx.memory(|m| m.any_popup_open())
        {
            return None;
        }
        let mut order = vec![Pane::Search];
        if density != Density::Narrow || !self.compact_map {
            order.push(Pane::List);
        }
        if density != Density::Narrow || self.compact_map {
            order.push(Pane::Map);
        }
        if self.selected.is_some() {
            order.push(Pane::Details);
        }
        let current = ctx.memory(|m| m.focused());
        if reverse {
            order.reverse();
        }
        let target = match current {
            None => order[0],
            Some(id) => {
                let index = order.iter().position(|p| p.id() == id)?;
                order[(index + 1) % order.len()]
            }
        };
        Some(target)
    }
}
