//! One list of commands for the More menu and the command palette, so the two
//! cannot drift apart in wording, availability or effect.
//!
//! Nothing here removes files: the closest command opens the basket for review.

use eframe::egui;

use super::{FileAction, Mode, Shortcut, SpaceApp};
use crate::i18n::{self, t, Lang};
use crate::theme::Skin;
use crate::views::ViewMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    ChooseFolder,
    RescanAll,
    RescanFolder,
    RefreshDisks,
    GoToFolder,
    Overview,
    QuickClean,
    Folders,
    Back,
    Forward,
    SelectParent,
    Search,
    View(ViewMode),
    CopyPath,
    Reveal,
    #[cfg(target_os = "macos")]
    QuickLook,
    #[cfg(target_os = "macos")]
    Terminal,
    ToggleBasket,
    ReviewBasket,
    ExportHtml,
    EmailSummary,
    SelectionCsv,
    SelectionTsv,
    ChildrenCsv,
    LargestCsv,
    TreeTsv,
    Json {
        full: bool,
        gzip: bool,
    },
    SunburstSvg,
    MapPng,
    BasketList,
    #[cfg(target_os = "macos")]
    Share,
    CleanupRules,
    #[cfg(target_os = "macos")]
    Snapshots,
    #[cfg(target_os = "macos")]
    RestoreTrash,
    DeletionReport,
    OpenTrash,
    Appearance(Skin),
    Language(Option<Lang>),
    Fullscreen,
    Shortcuts,
    Settings,
    About,
}

impl Command {
    /// Every command by group, in the order the palette lists them.
    pub(crate) const GROUPS: &'static [(&'static str, &'static [Command])] = &[
        (
            "Scan",
            &[
                Self::ChooseFolder,
                Self::RescanAll,
                Self::RescanFolder,
                Self::RefreshDisks,
            ],
        ),
        (
            "Go to",
            &[
                Self::Overview,
                Self::QuickClean,
                Self::Folders,
                Self::GoToFolder,
                Self::Search,
                Self::Back,
                Self::Forward,
                Self::SelectParent,
            ],
        ),
        (
            "Selected item",
            &[
                Self::CopyPath,
                Self::Reveal,
                #[cfg(target_os = "macos")]
                Self::QuickLook,
                #[cfg(target_os = "macos")]
                Self::Terminal,
                Self::ToggleBasket,
            ],
        ),
        (
            "Map",
            &[
                Self::View(ViewMode::Sunburst),
                Self::View(ViewMode::Container),
                Self::View(ViewMode::Radial),
                Self::View(ViewMode::Cascade),
            ],
        ),
        (
            "Cleanup",
            &[
                Self::ReviewBasket,
                Self::CleanupRules,
                #[cfg(target_os = "macos")]
                Self::Snapshots,
                #[cfg(target_os = "macos")]
                Self::RestoreTrash,
                Self::DeletionReport,
                Self::OpenTrash,
            ],
        ),
        (
            "Export",
            &[
                Self::ExportHtml,
                Self::EmailSummary,
                Self::SelectionCsv,
                Self::SelectionTsv,
                Self::ChildrenCsv,
                Self::LargestCsv,
                Self::TreeTsv,
                Self::Json {
                    full: false,
                    gzip: false,
                },
                Self::Json {
                    full: true,
                    gzip: false,
                },
                Self::Json {
                    full: false,
                    gzip: true,
                },
                Self::Json {
                    full: true,
                    gzip: true,
                },
                Self::SunburstSvg,
                Self::MapPng,
                Self::BasketList,
                #[cfg(target_os = "macos")]
                Self::Share,
            ],
        ),
        (
            "Application",
            &[
                Self::Settings,
                Self::Shortcuts,
                Self::Fullscreen,
                Self::Appearance(Skin::Map),
                Self::Appearance(Skin::Columns),
                Self::Language(None),
                Self::Language(Some(Lang::En)),
                Self::Language(Some(Lang::Ru)),
                Self::About,
            ],
        ),
    ];

    /// English interface text. A key hint, if any, follows two spaces.
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::ChooseFolder => "Choose folder…  ⌘O",
            Self::RescanAll => Shortcut::Rescan.label(),
            Self::RescanFolder => Shortcut::RescanFolder.label(),
            Self::RefreshDisks => Shortcut::RefreshVolumes.label(),
            Self::GoToFolder => "Go to folder…  ⌘L",
            Self::Overview => "Overview",
            Self::QuickClean => "Quick clean",
            Self::Folders => "Folders",
            Self::Back => "Back  ⌘[",
            Self::Forward => "Forward  ⌘]",
            Self::SelectParent => "Select parent  ⌘↑",
            Self::Search => "Search this scan  ⌘F",
            Self::View(ViewMode::Sunburst) => "Rings  ⌘1",
            Self::View(ViewMode::Container) => "Rectangles  ⌘2",
            Self::View(ViewMode::Radial) => "Circles  ⌘3",
            Self::View(ViewMode::Cascade) => "Bands  ⌘4",
            Self::CopyPath => "Copy path  ⌘⇧C",
            Self::Reveal => Shortcut::Reveal.label(),
            #[cfg(target_os = "macos")]
            Self::QuickLook => "Quick Look  ⌘Y",
            #[cfg(target_os = "macos")]
            Self::Terminal => "Open in Terminal",
            Self::ToggleBasket => "Add to basket or remove",
            Self::ReviewBasket => "Review basket",
            Self::ExportHtml => "HTML report…",
            Self::EmailSummary => "Copy email summary",
            Self::SelectionCsv => "Selection CSV…",
            Self::SelectionTsv => "Copy selection as TSV",
            Self::ChildrenCsv => "Children CSV…",
            Self::LargestCsv => "Largest files CSV…",
            Self::TreeTsv => "Tree TSV…",
            Self::Json { full: false, .. } => "Summary JSON…",
            Self::Json { full: true, .. } => "Full tree JSON…",
            Self::SunburstSvg => "Sunburst SVG…",
            Self::MapPng => "Map PNG screenshot…",
            Self::BasketList => "Basket list…",
            #[cfg(target_os = "macos")]
            Self::Share => "Share…",
            Self::CleanupRules => "Cleanup rules…",
            #[cfg(target_os = "macos")]
            Self::Snapshots => "Local snapshots…",
            #[cfg(target_os = "macos")]
            Self::RestoreTrash => "Restore last Trash move in Finder…",
            Self::DeletionReport => "Deletion report…",
            Self::OpenTrash => "Open Trash",
            Self::Appearance(skin) => skin.appearance_label(),
            Self::Language(None) => "Automatic",
            Self::Language(Some(lang)) => lang.native_name(),
            Self::Fullscreen => "Toggle full screen  F11",
            Self::Shortcuts => "Keyboard shortcuts  ?",
            Self::Settings => "Settings…  ⌘,",
            Self::About => "About Space Scanner",
        }
    }

    /// The submenu this comes from, when the text alone does not say enough.
    fn family(self) -> Option<&'static str> {
        match self {
            Self::Appearance(_) => Some("Appearance"),
            Self::Language(_) => Some("Language"),
            Self::Json { gzip: true, .. } => Some("Compressed JSON"),
            _ => None,
        }
    }

    /// Words people type that are not in the text itself, in both languages.
    fn synonyms(self) -> &'static str {
        match self {
            Self::ChooseFolder => "open scan disk открыть сканировать диск",
            Self::RescanAll | Self::RescanFolder => "refresh update обновить",
            Self::Overview => "home start главная начало",
            Self::QuickClean => "cache junk free space кэш мусор освободить место",
            Self::Folders => "explore tree дерево",
            Self::Search => "find filter найти фильтр",
            Self::View(_) => "view chart вид диаграмма",
            Self::Reveal => "finder explorer проводник",
            #[cfg(target_os = "macos")]
            Self::Terminal => "console shell консоль",
            Self::ReviewBasket => "delete remove trash удалить корзина",
            Self::MapPng | Self::SunburstSvg => "picture image картинка изображение",
            Self::Appearance(_) => "theme тема",
            Self::Shortcuts => "keys hotkeys help клавиши помощь",
            Self::Settings => "preferences options параметры",
            Self::About => "version версия",
            _ => "",
        }
    }

    /// The name and the key hint in the current language.
    pub(crate) fn label(self, app: &SpaceApp) -> (String, String) {
        let text = t(self.text());
        let (name, keys) = text.split_once("  ").unwrap_or((text, ""));
        let name = match self.family() {
            Some(family) => format!("{}: {name}", t(family)),
            None => name.to_owned(),
        };
        let bound = match self {
            Self::RescanAll => Some(Shortcut::Rescan),
            Self::RescanFolder => Some(Shortcut::RescanFolder),
            Self::Reveal => Some(Shortcut::Reveal),
            Self::RefreshDisks => Some(Shortcut::RefreshVolumes),
            _ => None,
        };
        let keys = match bound {
            Some(shortcut) => app.settings.bindings.label(shortcut),
            None => keys.to_owned(),
        };
        (name, keys)
    }

    /// How well `query` (from [`normalized`]) fits: 0 is best, `None` is no match.
    /// Both languages match, whichever the interface uses.
    pub(crate) fn rank(self, app: &SpaceApp, group: &str, query: &str) -> Option<u8> {
        let name = normalized(&self.label(app).0);
        if name.starts_with(query) {
            return Some(0);
        }
        let words = |text: &str, part: &str| {
            text.split(|c: char| !c.is_alphanumeric())
                .any(|word| word.starts_with(part))
        };
        if query.split_whitespace().all(|part| words(&name, part)) {
            return Some(1);
        }
        if name.contains(query) {
            return Some(2);
        }
        let english = self.text().split("  ").next().unwrap_or_default();
        let family = self.family().unwrap_or_default();
        let rest = normalized(&format!(
            "{name} {english} {family} {group} {} {}",
            t(group),
            self.synonyms()
        ));
        query
            .split_whitespace()
            .all(|part| words(&rest, part))
            .then_some(3)
    }

    pub(crate) fn enabled(self, app: &SpaceApp) -> bool {
        let idle = app.scan.is_none() && !app.busy;
        let has_tree = app.tree.is_some();
        let in_folders = app.mode == Mode::Explore && !app.choosing_target && has_tree;
        let has_selection = in_folders && (app.selected.is_some() || !app.selected_set.is_empty());
        match self {
            Self::RescanAll => match app.mode {
                Mode::Home | Mode::Clean => idle && !app.junk.loading && !app.downloads.loading,
                Mode::Explore => has_tree && idle,
            },
            Self::RescanFolder => in_folders && idle,
            Self::RefreshDisks => !app.volumes_loading,
            Self::Back => in_folders && !app.history_back.is_empty(),
            Self::Forward => in_folders && !app.history_fwd.is_empty(),
            Self::SelectParent => in_folders && idle && app.parent_target().is_some(),
            Self::Search | Self::View(_) | Self::Reveal => in_folders,
            #[cfg(target_os = "macos")]
            Self::QuickLook | Self::Terminal => {
                let id = app.selected.or(app.hovered).unwrap_or(app.focus);
                let node = app.tree.as_ref().and_then(|tree| tree.try_node(id));
                in_folders && node.is_some_and(|node| !node.synthetic)
            }
            Self::SelectionCsv | Self::SelectionTsv => has_selection,
            Self::ToggleBasket => has_selection && app.deletable_selection().next().is_some(),
            Self::ReviewBasket => idle && app.basket_len() > 0,
            Self::BasketList => app.basket_len() > 0,
            Self::CopyPath
            | Self::ExportHtml
            | Self::EmailSummary
            | Self::ChildrenCsv
            | Self::LargestCsv
            | Self::TreeTsv
            | Self::SunburstSvg => has_tree,
            Self::Json { .. } => has_tree && app.json_writer.is_none(),
            #[cfg(target_os = "macos")]
            Self::RestoreTrash => !app.recovery.items.is_empty() && !app.recovery.pending && idle,
            Self::DeletionReport => !app.delete_report.errors.is_empty(),
            #[cfg(target_os = "macos")]
            Self::Share | Self::Snapshots => true,
            Self::ChooseFolder
            | Self::GoToFolder
            | Self::Overview
            | Self::QuickClean
            | Self::Folders
            | Self::MapPng
            | Self::CleanupRules
            | Self::OpenTrash
            | Self::Appearance(_)
            | Self::Language(_)
            | Self::Fullscreen
            | Self::Shortcuts
            | Self::Settings
            | Self::About => true,
        }
    }
}

/// Lowercase, with ё as е, so people can type either.
pub(crate) fn normalized(text: &str) -> String {
    text.trim().to_lowercase().replace('ё', "е")
}

impl SpaceApp {
    /// Does nothing if the command stopped being available since it was drawn.
    pub(crate) fn run_command(&mut self, ctx: &egui::Context, command: Command) {
        if !command.enabled(self) {
            return;
        }
        match command {
            Command::ChooseFolder => self.request_file_dialog(FileAction::Scan),
            Command::RescanAll => match self.mode {
                Mode::Home | Mode::Clean => self.start_quick_clean_scan(),
                Mode::Explore => self.rescan_current(),
            },
            Command::RescanFolder => self.incremental_rescan_focus(),
            Command::RefreshDisks => self.refresh_volumes_async(),
            Command::GoToFolder => self.open_goto_dialog(),
            Command::Overview => self.set_mode(Mode::Home),
            Command::QuickClean => self.set_mode(Mode::Clean),
            Command::Folders => self.set_mode(Mode::Explore),
            Command::Back => self.go_back(),
            Command::Forward => self.go_forward(),
            Command::SelectParent => self.select_parent(),
            Command::Search => self.focus_filter = true,
            Command::View(view) => self.set_view(view),
            Command::CopyPath => self.copy_focus_path(ctx),
            Command::Reveal => self.reveal_selected(),
            #[cfg(target_os = "macos")]
            Command::QuickLook => self.quick_look_selected(),
            #[cfg(target_os = "macos")]
            Command::Terminal => self.open_terminal_selected(),
            Command::ToggleBasket => self.toggle_selected_in_basket(),
            Command::ReviewBasket => self.review_basket(),
            Command::ExportHtml => self.export_html(),
            Command::EmailSummary => self.copy_email_body(ctx),
            Command::SelectionCsv => self.export_selection(None),
            Command::SelectionTsv => self.export_selection(Some(ctx)),
            Command::ChildrenCsv => self.export_children_csv(),
            Command::LargestCsv => self.export_largest_csv(),
            Command::TreeTsv => self.export_tsv(),
            Command::Json { full, gzip } => self.export_json(full, gzip),
            Command::SunburstSvg => self.export_sunburst_svg(),
            Command::MapPng => self.request_file_dialog(FileAction::Screenshot),
            Command::BasketList => self.export_basket_list(),
            #[cfg(target_os = "macos")]
            Command::Share => self.share_report_macos(),
            Command::CleanupRules => self.open_rules_panel(),
            #[cfg(target_os = "macos")]
            Command::Snapshots => self.open_tm_panel(),
            #[cfg(target_os = "macos")]
            Command::RestoreTrash => self.select_trashed_items(),
            Command::DeletionReport => self.delete_report.open = true,
            Command::OpenTrash => crate::widgets::open_user_trash(),
            Command::Appearance(skin) => {
                self.settings.skin = skin;
                crate::theme::set_skin(ctx, skin);
                self.geom = None;
                self.settings.save();
            }
            Command::Language(choice) => {
                self.settings.language = choice;
                i18n::set(choice.unwrap_or_else(i18n::detect));
                self.settings.save();
            }
            Command::Fullscreen => Self::toggle_fullscreen(ctx),
            Command::Shortcuts => self.show_shortcuts = true,
            Command::Settings => self.show_settings = true,
            Command::About => self.show_about = true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_and_group_is_translated_and_listed_once() {
        let mut seen = Vec::new();
        for (group, commands) in Command::GROUPS {
            assert!(i18n::has_ru(group), "{group}");
            for command in *commands {
                assert!(!seen.contains(command), "{command:?} is listed twice");
                seen.push(*command);
                if !matches!(command, Command::Language(Some(_))) {
                    assert!(i18n::has_ru(command.text()), "{:?}", command.text());
                }
                assert!(command.family().is_none_or(i18n::has_ru));
                if matches!(command, Command::Appearance(_)) {
                    continue;
                }
                assert!(
                    seen.iter()
                        .filter(|other| other.text() == command.text()
                            && other.family() == command.family())
                        .count()
                        == 1,
                    "{command:?} reads like another command"
                );
            }
        }
        for skin in Skin::APPEARANCE {
            assert!(seen.contains(&Command::Appearance(skin)));
        }
    }
}
