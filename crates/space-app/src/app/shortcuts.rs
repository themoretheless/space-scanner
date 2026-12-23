//! Exact keyboard chords. Keep Command+Shift+R distinct from a folder scan.
use eframe::egui::{self, Key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shortcut {
    Rescan,
    RescanFolder,
    Reveal,
    RefreshVolumes,
}

impl Shortcut {
    pub(super) const ALL: [Self; 4] = [
        Self::Rescan,
        Self::RescanFolder,
        Self::Reveal,
        Self::RefreshVolumes,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Rescan => "Rescan everything",
            Self::RescanFolder => "Rescan this folder",
            Self::Reveal => "Show in file manager",
            Self::RefreshVolumes => "Refresh disks",
        }
    }
}

use crate::{
    i18n::t,
    widgets::{primary, secondary},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Chord {
    key: Key,
    alt: bool,
    shift: bool,
}

impl Chord {
    // Explicit subset. Text operations, navigation, deletion, system commands
    // and F11 (full screen) are reserved, including in edited settings.json.
    fn command(self) -> Option<bool> {
        use Key::*;
        match self.key {
            B | D | E | I | K | N | P | R | S | T | U => Some(true),
            F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F12 if !self.shift && !self.alt => {
                Some(false)
            }
            _ => None,
        }
    }
    fn parse(key: Key, physical: Option<Key>, m: egui::Modifiers) -> Option<Self> {
        if m.mac_cmd && m.ctrl {
            return None;
        }
        let command = m.command || m.ctrl;
        if !command && !m.is_none() {
            return None;
        }
        let logical = Self {
            key,
            alt: m.alt,
            shift: m.shift,
        };
        if logical.command() == Some(command) {
            return Some(logical);
        }
        // egui may expose an Option-modified symbol or a non-Latin key.
        if key.name().len() == 1 && key.name().as_bytes()[0].is_ascii_alphabetic() {
            return None;
        }
        let by_position = Self {
            key: physical?,
            ..logical
        };
        (by_position.command() == Some(command)).then_some(by_position)
    }
    fn label(self) -> String {
        let key = self.key.name();
        if self.command() != Some(true) {
            return key.to_owned();
        }
        if cfg!(target_os = "macos") {
            format!(
                "{}⌘{}{}",
                if self.alt { "⌥" } else { "" },
                if self.shift { "⇧" } else { "" },
                key
            )
        } else {
            format!(
                "Ctrl+{}{}{}",
                if self.alt { "Alt+" } else { "" },
                if self.shift { "Shift+" } else { "" },
                key
            )
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Bindings([Chord; 4]);
impl Default for Bindings {
    fn default() -> Self {
        let base = Chord {
            key: Key::R,
            alt: false,
            shift: false,
        };
        Self([
            base,
            Chord { alt: true, ..base },
            Chord {
                shift: true,
                ..base
            },
            Chord {
                key: Key::F5,
                ..base
            },
        ])
    }
}

impl Bindings {
    pub(crate) fn validate(&mut self) {
        if self
            .0
            .iter()
            .enumerate()
            .any(|(i, c)| c.command().is_none() || self.0[..i].contains(c))
        {
            *self = Self::default();
        }
    }
    /// Someone may have given ⌘K to another action before the palette existed.
    pub(super) fn palette_key_is_free(self) -> bool {
        !self.0.contains(&PALETTE)
    }
    pub(super) fn label(self, action: Shortcut) -> String {
        self.0[action as usize].label()
    }
    pub(super) fn pressed(self, ctx: &egui::Context) -> Option<Shortcut> {
        ctx.input(|i| {
            i.events.iter().find_map(|event| {
                let egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                } = event
                else {
                    return None;
                };
                let chord = Chord::parse(*key, *physical_key, *modifiers)?;
                Shortcut::ALL
                    .into_iter()
                    .find(|action| self.0[*action as usize] == chord)
            })
        })
    }
}

/// ⌘K without other modifiers, on any keyboard layout. Removes the events, since text
/// fields read Ctrl+K as "delete to the end of the line". Holding the key counts once.
pub(super) fn take_palette_key(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| {
        let mut pressed = false;
        i.events.retain(|event| match event {
            egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                repeat,
                modifiers,
            } if modifiers.command
                && Chord::parse(*key, *physical_key, *modifiers) == Some(PALETTE) =>
            {
                pressed |= !repeat;
                false
            }
            _ => true,
        });
        pressed
    })
}

const PALETTE: Chord = Chord {
    key: Key::K,
    alt: false,
    shift: false,
};

pub(super) struct Editor {
    draft: Bindings,
    capture: Option<Shortcut>,
    hint: Option<&'static str>,
}

impl Editor {
    fn new(draft: Bindings) -> Self {
        Self {
            draft,
            capture: None,
            hint: None,
        }
    }

    pub(super) fn handle(&mut self, ctx: &egui::Context) -> bool {
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.hint = None;
            return self.capture.take().is_none();
        }
        let Some(action) = self.capture else {
            return false;
        };
        let Some((key, physical, modifiers)) = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                } => Some((*key, *physical_key, *modifiers)),
                _ => None,
            })
        }) else {
            return false;
        };
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::Key { pressed: true, .. } | egui::Event::Text(_)
                )
            })
        });
        match Chord::parse(key, physical, modifiers) {
            None => self.hint = Some("That shortcut is reserved. Choose another."),
            Some(c)
                if Shortcut::ALL
                    .into_iter()
                    .any(|other| other != action && self.draft.0[other as usize] == c) =>
            {
                self.hint = Some("Another action uses this shortcut.")
            }
            Some(c) => {
                self.draft.0[action as usize] = c;
                self.capture = None;
                self.hint = None;
            }
        }
        false
    }
}

impl super::SpaceApp {
    pub(super) fn edit_shortcuts(&mut self, ui: &mut egui::Ui) {
        if ui.add(secondary("Edit shortcuts…")).clicked() {
            self.shortcut_editor = Some(Editor::new(self.settings.bindings));
        }
    }

    pub(super) fn shortcut_controls(&mut self, ui: &mut egui::Ui) {
        let Some(editor) = self.shortcut_editor.as_mut() else {
            return;
        };
        ui.strong(t("Keyboard shortcuts"));
        ui.label(t("Select a shortcut and press F1–F10, F12 or Cmd/Ctrl + B D E I K N P R S T U. Letters can include Shift or Alt. Esc cancels."));
        egui::Grid::new("edit_shortcuts")
            .max_col_width(ui.available_width() * 0.58)
            .show(ui, |ui| {
                for action in Shortcut::ALL {
                    ui.label(t(action.label()));
                    let label = if editor.capture == Some(action) {
                        t("Press keys…").to_owned()
                    } else {
                        editor.draft.label(action)
                    };
                    if ui.add(egui::Button::new(&label)).clicked() {
                        editor.capture = Some(action);
                        editor.hint = None;
                    }
                    ui.end_row();
                }
            });
        if let Some(hint) = editor.hint {
            ui.colored_label(crate::theme::DANGER(), t(hint));
        }
        ui.add_space(6.);
        let (mut cancel, mut apply) = (false, false);
        ui.horizontal_wrapped(|ui| {
            if ui.add(secondary("Restore shortcuts")).clicked() {
                *editor = Editor::new(Bindings::default());
            }
            cancel = ui.add(secondary("Cancel")).clicked();
            apply = ui
                .add_enabled(editor.capture.is_none(), primary("Save shortcuts"))
                .clicked();
        });
        if cancel {
            self.shortcut_editor = None;
        } else if apply {
            if let Err(err) = self.commit_shortcuts(super::AppSettings::try_save) {
                self.show_error(crate::tr!("Could not save preferences · {}", err));
            }
        }
    }

    pub(super) fn commit_shortcuts(
        &mut self,
        save: impl FnOnce(&super::AppSettings) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let Some(editor) = &self.shortcut_editor else {
            return Ok(());
        };
        if editor.capture.is_none() {
            let mut next = self.settings.clone();
            next.bindings = editor.draft;
            save(&next)?;
            self.settings.bindings = next.bindings;
            self.shortcut_editor = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers as M;
    #[test]
    fn shortcut_reserved_keys_and_duplicate_bindings_are_rejected() {
        let mut b = Bindings::default();
        b.0[0] = b.0[3];
        b.validate();
        assert_eq!(b, Bindings::default());
        for key in [
            Key::Delete,
            Key::Backspace,
            Key::F11,
            Key::Z,
            Key::C,
            Key::O,
            Key::A,
            Key::Comma,
            Key::F,
        ] {
            b.0[2].key = key;
            b.validate();
            assert_eq!(b, Bindings::default(), "{key:?}");
            assert_eq!(Chord::parse(key, Some(key), M::COMMAND | M::ALT), None);
        }
        assert_eq!(Chord::parse(Key::C, Some(Key::B), M::COMMAND), None);
        assert_eq!(
            Chord::parse(Key::R, Some(Key::R), M::MAC_CMD | M::CTRL),
            None
        );
        assert_eq!(Chord::parse(Key::K, Some(Key::K), M::NONE), None);
        assert_eq!(Chord::parse(Key::F5, Some(Key::F5), M::ALT), None);
    }

    #[test]
    fn reveal_and_rescan_are_mutually_exclusive() {
        for (extra, expected) in [
            (M::NONE, Some(Shortcut::Rescan)),
            (M::SHIFT, Some(Shortcut::Reveal)),
            (M::ALT, Some(Shortcut::RescanFolder)),
            (M::ALT | M::SHIFT, None),
        ] {
            // egui derives repeat from the set of keys held across frames.
            let ctx = egui::Context::default();
            for repeat in [false, true] {
                let modifiers = M::COMMAND | extra;
                let key = egui::Event::Key {
                    key: Key::R,
                    physical_key: Some(Key::R),
                    pressed: true,
                    repeat,
                    modifiers,
                };
                let _ = ctx.run(
                    egui::RawInput {
                        events: vec![key],
                        modifiers,
                        ..Default::default()
                    },
                    |ctx| {
                        assert_eq!(
                            Bindings::default().pressed(ctx),
                            if repeat { None } else { expected }
                        );
                    },
                );
            }
        }
    }
}
