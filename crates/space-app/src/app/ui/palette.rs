//! ⌘K: type to find any command, or a file or folder of the current scan.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers};
use space_core::{NodeId, SizeMode, SpaceTree};

use crate::app::commands::{normalized, Command};
use crate::app::{live_nodes, SpaceApp};
use crate::i18n::t;
use crate::icons::{self, Icon};
use crate::theme::metrics::{S2, S3, S4};
use crate::theme::{type_scale, ACCENT, BORDER, MUTED, PANEL, PANEL_2, TEXT};
use crate::widgets::{caption, clipped_line};

/// Results kept: enough to choose from, few enough to read.
const MAX_FILES: usize = 8;
/// Shorter queries match nearly every name.
const MIN_FILE_QUERY: usize = 2;
/// Time a frame may spend on names, so typing stays smooth on millions of files.
const SEARCH_SLICE: Duration = Duration::from_millis(4);
const SEARCH_BATCH: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Item {
    Command(Command),
    Node(NodeId),
}

struct Row {
    item: Item,
    name: String,
    /// The folder of a file. Empty for commands.
    place: String,
    right: String,
    enabled: bool,
}

/// Names are searched in slices across frames. Results show once all are read,
/// so rows never move under the selection.
#[derive(Default)]
struct FileSearch {
    /// Query and the tree it was run on: address, edit counter, size mode.
    key: Option<(String, usize, u64, SizeMode)>,
    next: usize,
    best: Vec<(u64, NodeId)>,
    rows: Vec<(NodeId, String, String, u64)>,
    done: bool,
}

#[derive(Default)]
pub(in crate::app) struct Palette {
    query: String,
    /// By identity, not position: the list changes while typing.
    selected: Option<Item>,
    files: FileSearch,
    /// Name and folder of the chosen file while a changed tree is searched again:
    /// its old id may now belong to something else.
    lost: Option<(String, String)>,
    /// Rows to move by, collected before drawing.
    step: i32,
    accept: bool,
    /// Focus to give back when the palette closes without running anything.
    previous: Option<egui::Id>,
}

impl FileSearch {
    fn advance(&mut self, tree: &SpaceTree, epoch: u64, query: &str, mode: SizeMode) {
        let address = std::ptr::from_ref(tree) as usize;
        let current = self.key.as_ref().is_some_and(|key| {
            (key.0.as_str(), key.1, key.2, key.3) == (query, address, epoch, mode)
        });
        if !current {
            *self = Self {
                key: Some((query.to_owned(), address, epoch, mode)),
                ..Default::default()
            };
        }
        if self.done {
            return;
        }
        let started = Instant::now();
        let mut live = live_nodes(tree, 1);
        while self.next < tree.nodes.len() {
            let end = (self.next + SEARCH_BATCH).min(tree.nodes.len());
            for index in self.next..end {
                let node = &tree.nodes[index];
                let id = NodeId(index as _);
                let size = node.size(mode);
                let full = self.best.len() == MAX_FILES;
                if node.synthetic
                    || id == tree.root
                    || (full && self.best[MAX_FILES - 1].0 >= size)
                    || !name_contains(&node.name, query)
                    // Removed entries stay in the array; this walk is the slow part.
                    || !live(id)
                {
                    continue;
                }
                let at = self.best.partition_point(|(other, _)| *other >= size);
                self.best.insert(at, (size, id));
                self.best.truncate(MAX_FILES);
            }
            self.next = end;
            if started.elapsed() >= SEARCH_SLICE {
                break;
            }
        }
        if self.next == tree.nodes.len() {
            self.done = true;
            self.rows = self
                .best
                .iter()
                .map(|&(size, id)| {
                    let node = tree.node(id);
                    let place = node
                        .parent
                        .map(|parent| crate::widgets::home_path(&tree.fs_path(parent)))
                        .unwrap_or_default();
                    (id, node.name.to_string(), place, size)
                })
                .collect();
        }
    }
}

/// `query` is already [`normalized`].
fn name_contains(name: &str, query: &str) -> bool {
    if !name.is_ascii() {
        return normalized(name).contains(query);
    }
    query.is_ascii()
        && name
            .as_bytes()
            .windows(query.len())
            .any(|part| part.eq_ignore_ascii_case(query.as_bytes()))
}

impl SpaceApp {
    pub(in crate::app) fn open_palette(&mut self, ctx: &egui::Context) {
        if self.any_modal_open() || self.file_dialog.is_some() {
            return;
        }
        self.palette = Some(Palette {
            previous: ctx.memory(|m| m.focused()),
            ..Default::default()
        });
        ctx.request_repaint();
    }

    /// The focus goes back after this frame is drawn: until then the modal layer of
    /// the last frame still keeps widgets below it from holding the focus.
    fn close_palette(&mut self) {
        self.return_focus = self.palette.take().and_then(|palette| palette.previous);
    }

    /// Take the keys the palette uses before any widget or global shortcut sees them.
    /// Enter only marks the choice: letters typed in the same frame still count.
    pub(in crate::app) fn palette_keys(&mut self, ctx: &egui::Context) {
        let Some(palette) = &mut self.palette else {
            return;
        };
        let close = ctx.input_mut(|i| {
            let mut count = |modifiers, key| i.count_and_consume_key(modifiers, key) as i32;
            // Shift first: a pattern without modifiers also matches Shift+Tab.
            palette.step -= count(Modifiers::SHIFT, Key::Tab);
            palette.step += count(Modifiers::NONE, Key::Tab);
            palette.step += count(Modifiers::NONE, Key::ArrowDown);
            palette.step -= count(Modifiers::NONE, Key::ArrowUp);
            palette.accept |= count(Modifiers::NONE, Key::Enter) > 0;
            count(Modifiers::NONE, Key::Escape) > 0
        });
        if close || crate::app::shortcuts::take_palette_key(ctx) {
            self.close_palette();
        }
    }

    /// Commands that fit, best group first, then files.
    fn palette_rows(&self, query: &str) -> Vec<(&'static str, Vec<Row>)> {
        let mut groups: Vec<(u8, &'static str, Vec<Row>)> = Vec::new();
        for (group, commands) in Command::GROUPS {
            let mut rows: Vec<(u8, Row)> = commands
                .iter()
                .filter_map(|&command| {
                    let enabled = command.enabled(self);
                    // The full list shows what works now; a search also explains
                    // why a known command is missing.
                    let rank = if query.is_empty() {
                        enabled.then_some(0)
                    } else {
                        command.rank(self, group, query)
                    }?;
                    let (name, keys) = command.label(self);
                    let row = Row {
                        item: Item::Command(command),
                        name,
                        place: String::new(),
                        right: if enabled {
                            keys
                        } else {
                            t("Not available now").to_owned()
                        },
                        enabled,
                    };
                    Some((rank + if enabled { 0 } else { 4 }, row))
                })
                .collect();
            rows.sort_by_key(|(rank, _)| *rank);
            if let Some((best, _)) = rows.first() {
                groups.push((
                    *best,
                    *group,
                    rows.into_iter().map(|(_, row)| row).collect(),
                ));
            }
        }
        groups.sort_by_key(|(best, ..)| *best);
        let mut rows: Vec<_> = groups
            .into_iter()
            .map(|(_, group, rows)| (group, rows))
            .collect();
        if let Some(palette) = &self.palette {
            if !palette.files.rows.is_empty() {
                let files = palette.files.rows.iter();
                rows.push((
                    "Files and folders",
                    files
                        .map(|(id, name, place, size)| Row {
                            item: Item::Node(*id),
                            name: name.clone(),
                            place: place.clone(),
                            right: crate::i18n::bytes(*size),
                            enabled: true,
                        })
                        .collect(),
                ));
            }
        }
        rows
    }

    /// Reads the next slice of names. Returns whether more remain.
    fn palette_search(&mut self, query: &str) -> bool {
        let epoch = self.caches.tree_epoch();
        let Some(palette) = &mut self.palette else {
            return false;
        };
        match &self.tree {
            Some(tree) if query.chars().count() >= MIN_FILE_QUERY => {
                let address = Arc::as_ptr(tree) as usize;
                let files = &palette.files;
                let replaced = files
                    .key
                    .as_ref()
                    .is_some_and(|key| (key.1, key.2) != (address, epoch));
                if let (true, Some(Item::Node(id))) = (replaced, palette.selected) {
                    palette.selected = None;
                    palette.lost = files
                        .rows
                        .iter()
                        .find(|row| row.0 == id)
                        .map(|(_, name, place, _)| (name.clone(), place.clone()));
                }
                palette.files.advance(tree, epoch, query, self.size_mode);
                if palette.files.done {
                    if let Some((name, place)) = palette.lost.take() {
                        let rows = palette.files.rows.iter();
                        palette.selected = rows
                            .filter(|row| row.1 == name && row.2 == place)
                            .map(|row| Item::Node(row.0))
                            .next();
                        // Enter meant that file, not whatever is first now.
                        palette.accept &= palette.selected.is_some();
                    }
                }
                !palette.files.done
            }
            _ => {
                palette.files = FileSearch::default();
                false
            }
        }
    }

    pub(super) fn palette_dialog(&mut self, ctx: &egui::Context) {
        let Some(palette) = &mut self.palette else {
            return;
        };
        let mut text = std::mem::take(&mut palette.query);
        let screen = ctx.screen_rect().size();
        let top = (screen.y * 0.12).min(110.0);
        let id = egui::Id::new("command_palette");
        let mut run = None;
        let modal = egui::Modal::new(id)
            .area(
                egui::Modal::default_area(id)
                    .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, top)),
            )
            .frame(
                egui::Frame::new()
                    .fill(PANEL())
                    .stroke(egui::Stroke::new(1.0_f32, BORDER()))
                    .corner_radius(12),
            )
            .show(ctx, |ui| {
                ui.set_width((screen.x - 48.0).min(640.0));
                ui.spacing_mut().item_spacing.y = 0.0;
                let changed = query_field(ui, &mut text);
                let query = normalized(&text);
                let searching = self.palette_search(&query);
                if searching {
                    ui.ctx().request_repaint();
                }
                let groups = self.palette_rows(&query);
                let Some(palette) = &mut self.palette else {
                    return;
                };
                if changed {
                    // The best match, not whatever was chosen for the old text.
                    palette.selected = None;
                    palette.lost = None;
                }
                let choices: Vec<Item> = groups
                    .iter()
                    .flat_map(|(_, rows)| rows)
                    .filter(|row| row.enabled)
                    .map(|row| row.item)
                    .collect();
                let step = std::mem::take(&mut palette.step);
                let at = palette
                    .selected
                    .and_then(|item| choices.iter().position(|other| *other == item))
                    .unwrap_or(0);
                let at = match choices.len() {
                    0 => 0,
                    len => (at as i32 + step).rem_euclid(len as i32) as usize,
                };
                let current = choices.get(at).copied().filter(|_| palette.lost.is_none());
                if step != 0 {
                    palette.selected = current;
                }
                if palette.accept && (current.is_some() || !searching) {
                    palette.accept = false;
                    run = current;
                }

                let line = ui.max_rect().x_range();
                let footer = type_scale::caption() + 2.0 * S3;
                let used = ui.min_rect().height();
                let room = screen.y - top - used - footer - S4;
                ui.painter().hline(
                    line,
                    ui.cursor().top(),
                    egui::Stroke::new(1.0_f32, BORDER()),
                );
                egui::ScrollArea::vertical()
                    .id_salt("palette_list")
                    .max_height(room.clamp(60.0, 460.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add_space(S2);
                        for (group, rows) in &groups {
                            ui.horizontal(|ui| {
                                ui.add_space(S4);
                                ui.label(caption(*group));
                            });
                            for row in rows {
                                let on = current == Some(row.item);
                                let response = palette_row(ui, row, on);
                                if on && (step != 0 || changed) {
                                    response.scroll_to_me(None);
                                }
                                if !row.enabled {
                                    continue;
                                }
                                // A resting pointer must not fight the arrow keys.
                                let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
                                if response.hovered() && moved {
                                    palette.selected = Some(row.item);
                                }
                                if response.clicked() {
                                    run = Some(row.item);
                                }
                            }
                            ui.add_space(S2);
                        }
                        let note = if searching {
                            Some("Searching files…")
                        } else {
                            groups.is_empty().then_some("Nothing found")
                        };
                        if let Some(note) = note {
                            ui.horizontal(|ui| {
                                ui.add_space(S4);
                                ui.label(caption(note));
                            });
                            ui.add_space(S2);
                        }
                    });
                ui.painter().hline(
                    line,
                    ui.cursor().top(),
                    egui::Stroke::new(1.0_f32, BORDER()),
                );
                ui.add_space(S2);
                ui.horizontal(|ui| {
                    ui.add_space(S4);
                    ui.label(caption("↑ ↓ to choose · Enter to run · Esc to close"));
                });
                ui.add_space(S2);
            });
        if let Some(palette) = &mut self.palette {
            palette.query = text;
        }
        if let Some(item) = run {
            // Close first: commands may open dialogs of their own.
            self.palette = None;
            match item {
                Item::Command(command) => self.run_command(ctx, command),
                Item::Node(id) => self.show_node_in_folders(id),
            }
            ctx.request_repaint();
        } else if modal.backdrop_response.clicked() {
            self.close_palette();
        }
    }
}

/// Returns whether the text changed.
fn query_field(ui: &mut egui::Ui, text: &mut String) -> bool {
    ui.add_space(S3);
    let changed = ui
        .horizontal(|ui| {
            ui.add_space(S4);
            icons::show(ui, Icon::Search, 18.0, MUTED());
            let hint = t("Command, file or folder");
            let edit = ui.add(
                egui::TextEdit::singleline(text)
                    .id_salt("palette_query")
                    .hint_text(egui::RichText::new(hint).color(MUTED()))
                    .frame(false)
                    // Tab moves the choice; egui must not pass the focus on.
                    .lock_focus(true)
                    .font(egui::FontId::proportional(type_scale::lead()))
                    .desired_width(ui.available_width() - S4),
            );
            edit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, hint));
            // The only control here; rows are driven from it.
            if !edit.has_focus() {
                edit.request_focus();
            }
            edit.changed()
        })
        .inner;
    ui.add_space(S3);
    changed
}

fn palette_row(ui: &mut egui::Ui, row: &Row, selected: bool) -> egui::Response {
    let height = (type_scale::body() * 2.4).max(34.0);
    // Clickable but not a Tab stop: the keyboard stays in the text field.
    let (outer, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::CLICK);
    response.widget_info(|| {
        let text = [&row.name, &row.place, &row.right]
            .into_iter()
            .filter(|part| !part.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            row.enabled,
            selected,
            text,
        )
    });
    if !ui.is_rect_visible(outer) {
        return response;
    }
    let rect = outer.shrink2(egui::vec2(S2, 0.0));
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 8, PANEL_2());
        let mark = egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height()));
        painter.rect_filled(mark.shrink2(egui::vec2(0.0, 8.0)), 2, ACCENT());
    }
    let body = egui::FontId::proportional(type_scale::body());
    let small = egui::FontId::proportional(type_scale::caption());
    let put = |x: f32, galley: Arc<egui::Galley>| {
        let y = rect.center().y - galley.size().y * 0.5;
        painter.galley(egui::pos2(x, y), galley, TEXT());
    };
    let right = clipped_line(
        painter,
        &row.right,
        small.clone(),
        MUTED(),
        rect.width() * 0.4,
    );
    let right_x = rect.right() - S3 - right.size().x;
    let left = rect.left() + S3;
    let room = (right_x - left - S3).max(40.0);
    let color = if row.enabled { TEXT() } else { MUTED() };
    let share = if row.place.is_empty() { 1.0 } else { 0.6 };
    let name = clipped_line(painter, &row.name, body, color, room * share);
    let place_x = left + name.size().x + S3;
    put(left, name);
    if !row.place.is_empty() {
        let place = clipped_line(painter, &row.place, small, MUTED(), right_x - S3 - place_x);
        put(place_x, place);
    }
    put(right_x, right);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_in_any_case_and_with_either_yo() {
        for (name, query, expected) in [
            ("Report-2026.HTML", "report", true),
            ("Report-2026.HTML", ".html", true),
            ("Отчёт.PDF", "отчет", true),
            ("ОТЧЕТ.pdf", "Отчёт", true),
            ("a", "longer than the name", false),
            ("report", "отчет", false),
        ] {
            assert_eq!(name_contains(name, &normalized(query)), expected, "{name}");
        }
    }
}
