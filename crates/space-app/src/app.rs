use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::{unbounded, Receiver};
use eframe::egui::{self, Key};
use space_core::{CacheMeta, CacheStore, NodeId, ScanHandle, ScanProgress, SizeMode, SpaceTree};

use crate::anim::Transition;
use crate::downloads::{DownloadItem, DownloadsState};
use crate::junk_panel::JunkPanelState;
use crate::largest_files::{InsightData, InsightTab, LargestFiles, LargestRequest};
use crate::review;
use crate::rules_panel::RulesPanelState;
use crate::settings::AppSettings;
use crate::tm_clean::{CleanReport, LocalSnapshot};
use crate::views::{GeomCache, ViewFilter, ViewMode};
use crate::volumes::{self, VolumeInfo};

mod accessibility;
mod actions;
mod preferences;
use preferences::PreferenceChange;
mod caches;
mod commands;
mod filtering;
mod index_worker;
mod jobs;
#[cfg(target_os = "macos")]
mod login;
#[cfg(target_os = "macos")]
mod mac_actions;
mod notices;
#[cfg(target_os = "macos")]
mod scoped_folder;
pub(crate) mod shortcuts;
use shortcuts::Shortcut;
mod updates;
mod volume_watch;
#[cfg(target_os = "macos")]
mod watch;
use jobs::Stop;
mod shared_file;
use index_worker::{IndexTask, IndexWorker};
mod file_dialog;
use file_dialog::{FileAction, FileDialog};
#[cfg(target_os = "macos")]
mod recovery;
mod review_groups;
pub(crate) use review_groups::{ReviewGroup, ReviewKey};
mod ui;
mod workers;

/// Language, skin and contrast are process-global, so every test that renders a
/// frame holds this lock from before it reads them until after it restores them.
#[cfg(test)]
pub(crate) static UI_GLOBALS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Clone, Debug)]
pub(crate) struct BasketItem {
    pub(crate) path: PathBuf,
    pub(crate) bytes: u64,
    pub(crate) is_dir: bool,
    pub(crate) origin: BasketOrigin,
}

/// Origin travels with the frozen path, including rule checks for both removal methods.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum BasketOrigin {
    Folder,
    Download,
    QuickClean {
        root: Option<PathBuf>,
        min_age_days: u64,
        category: String,
        /// Found by a rule of the "Worth a look" lane rather than the "Without risk" one.
        caution: bool,
    },
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DeleteSource {
    volume: Option<volume_watch::ScanVolume>,
    // Freeze the coalesced set once. A refreshed panel must never silently add
    // items between displaying the dialog and accepting it.
    items: Vec<BasketItem>,
    direct: bool,
    review_only: bool,
    by_path: bool,
    /// Set once the person works inside the dialog. A bare Enter then no longer accepts
    /// it: the control that had the focus may have just gone away.
    explicit: bool,
    review: review_groups::GroupState,
}

pub(crate) fn basket_total_bytes(items: &[BasketItem]) -> u64 {
    items
        .iter()
        .fold(0_u64, |sum, item| sum.saturating_add(item.bytes))
}

#[derive(Debug)]
struct TrashOutcome {
    already_gone: usize,
    #[cfg(target_os = "macos")]
    receipts: Vec<Option<recovery::Receipt>>,
    deleted_paths: Vec<PathBuf>,
    processed_bytes: u64,
    freed_bytes: u64,
    method: space_clean::DeleteMethod,
    errors: Vec<String>,
}

#[derive(Default)]
struct DeleteReport {
    summary: String,
    errors: Vec<String>,
    open: bool,
}

impl DeleteReport {
    fn record(&mut self, summary: &str, errors: Vec<String>) {
        self.open = !errors.is_empty();
        self.summary = summary.into();
        self.errors = errors;
    }

    fn text(&self) -> String {
        let mut result = self.summary.clone();
        for error in &self.errors {
            result.push_str("\n• ");
            result.push_str(error);
        }
        result
    }
}

struct RescanSavedPaths {
    selected_set: Vec<PathBuf>,
    focus: PathBuf,
    selected: Option<PathBuf>,
    expanded: Vec<PathBuf>,
    review: Vec<PathBuf>,
    history_back: Vec<PathBuf>,
    history_fwd: Vec<PathBuf>,
}

enum BgMsg {
    #[cfg(target_os = "macos")]
    TrashSelection(recovery::Selection),
    OpenError(String),
    UpdateChecked(updates::Check),
    RuleManagerLoaded(
        Result<(space_clean::RuleManager, std::collections::HashSet<String>), String>,
    ),
    Volumes(std::io::Result<Vec<VolumeInfo>>),
    Snapshots(Vec<LocalSnapshot>),
    DownloadsDone(Stop, Vec<DownloadItem>),
    Recent(Vec<CacheMeta>),
    /// Cache hit (or forced miss path will scan).
    CacheResult {
        stop: Stop,
        path: PathBuf,
        loaded: Option<(Arc<SpaceTree>, bool /*stale*/, bool /*offline*/)>,
    },
    CacheCleared(usize),
    CacheError(String),
    RescanDone(
        Stop,
        NodeId,
        Result<(Arc<SpaceTree>, RescanSavedPaths), String>,
    ),
    DeleteProgress(space_clean::CleanProgress),
    DeleteDone(Result<TrashOutcome, Vec<String>>),
    TmCleanDone(CleanReport),
    JunkScanProgress {
        gen: u64,
        progress: space_clean::JunkScanProgress,
    },
    JunkScanDone {
        gen: u64,
        result: Result<space_clean::ScanReport, String>,
    },
    Compared(Stop, space_core::ContentMatches),
    Largest {
        request: LargestRequest,
        data: InsightData,
    },
}

pub(crate) use space_app::Mode;

pub struct SpaceApp {
    #[cfg(target_os = "macos")]
    scoped_folder: scoped_folder::Store,
    #[cfg(target_os = "macos")]
    folder_service: Option<crate::service::Provider>,
    #[cfg(target_os = "macos")]
    menu_extra: Option<(crate::i18n::Lang, crate::status::Status)>,
    #[cfg(target_os = "macos")]
    touch_bar: Option<(crate::i18n::Lang, space_app::macos::touch_bar::Controls)>,
    graphics: Arc<crate::graphics::Recovery>,
    mode: Mode,
    tree: Option<Arc<SpaceTree>>,
    focus: NodeId,
    selected: Option<NodeId>,
    selected_set: indexmap::IndexSet<NodeId>,
    selection_anchor: Option<NodeId>,
    /// Live hover from the central view (tooltip + sidebar highlight).
    hovered: Option<NodeId>,
    view: ViewMode,
    size_mode: SizeMode,
    scan: Option<ScanHandle>,
    cacheable_scan: bool,
    progress: Option<ScanProgress>,
    status: String,
    error_notice: Option<notices::ErrorNotice>,
    jobs: jobs::Jobs,
    #[cfg(target_os = "macos")]
    watch: Option<watch::FolderWatch>,
    cache: Option<CacheStore>,
    index_worker: Option<IndexWorker>,
    recent: Vec<CacheMeta>,
    from_cache: bool,
    cache_stale: bool,
    cache_offline: bool,
    volume_watch: volume_watch::VolumeWatch,
    show_settings: bool,
    pending_preferences: Option<PreferenceChange>,
    shortcut_editor: Option<shortcuts::Editor>,
    show_about: bool,
    show_goto: bool,
    palette: Option<ui::Palette>,
    return_focus: Option<egui::Id>,
    goto_draft: String,
    focus_goto: bool,
    file_dialog: Option<FileDialog>,
    update_check: updates::Check,
    json_writer: Option<std::thread::JoinHandle<std::io::Result<PathBuf>>>,
    pending_screenshot: Option<PathBuf>,
    review_path: Option<PathBuf>,
    last_exported_file: Option<shared_file::SharedFile>,
    skipped_expanded: bool,
    exclude_draft: String,
    filter: ViewFilter,
    history_back: Vec<NodeId>,
    history_fwd: Vec<NodeId>,
    volumes: Vec<VolumeInfo>,
    volume_sort: volumes::VolumeSort,
    volumes_loading: bool,
    // The worker can outlive the UI timeout if the OS blocks a filesystem call.
    volume_deadline: Option<Instant>,
    review: Vec<NodeId>,
    confirm_delete: bool,
    delete_method: space_clean::DeleteMethod,
    delete_source: DeleteSource,
    delete_progress: Option<space_clean::CleanProgress>,
    delete_started: Option<Instant>,
    delete_report: DeleteReport,
    announcements: accessibility::Announcements,
    #[cfg(target_os = "macos")]
    recovery: recovery::Recovery,
    show_tm_panel: bool,
    confirm_tm_clean: bool,
    tm_snapshots: Vec<LocalSnapshot>,
    tm_loading: bool,
    tm_cleaning: bool,
    junk: JunkPanelState,
    junk_scan_gen: u64,
    pub(crate) downloads: DownloadsState,
    pub(crate) choosing_target: bool,
    rules: RulesPanelState,
    rule_mgr: Option<space_clean::RuleManager>,
    rule_mgr_loading: bool,
    bg_rx: Receiver<BgMsg>,
    bg_tx: crossbeam_channel::Sender<BgMsg>,
    /// True while cache load / rescan / delete runs off-thread.
    busy: bool,
    largest: LargestFiles,
    insight_tab: InsightTab,
    /// Cached view geometry (sunburst mesh / treemap tiles).
    geom: Option<GeomCache>,
    settings: AppSettings,
    filter_draft: String,
    preset_name: String,
    searches: Vec<(String, bool)>,
    ext_draft: String,
    min_mb_draft: String,
    max_mb_draft: String,
    filter_edited_at: Option<Instant>,
    show_shortcuts: bool,
    focus_filter: bool,
    transition: Option<Transition>,
    pending_open: Option<PathBuf>,
    show_largest: bool,
    /// Folders opened inline in the contents tree.
    expanded: HashSet<NodeId>,
    /// Visible tree rows in display order, as drawn last frame (keyboard nav).
    tree_rows: std::rc::Rc<Vec<NodeId>>,
    /// Selection the tree last revealed; a change expands its ancestors.
    tree_revealed: Option<NodeId>,
    /// Scroll the selected row into view on the next frame.
    tree_scroll: Option<NodeId>,
    compact_map: bool,
    caches: caches::AppCaches,
    #[cfg(target_os = "macos")]
    active_share_picker: Option<objc2::rc::Retained<objc2::runtime::AnyObject>>,
}

impl SpaceApp {
    /// Begin the read-only Quick clean jobs while the renderer starts. Folder
    /// requests (including links awaiting confirmation) never start these jobs.
    pub fn prepare(
        settings: AppSettings,
        graphics: Arc<crate::graphics::Recovery>,
        pending_open: Option<PathBuf>,
    ) -> Self {
        let (bg_tx, bg_rx) = unbounded();
        let view = settings.default_view;
        let size_mode = settings.default_size_mode;
        let mode = if pending_open.is_some() {
            Mode::Explore
        } else {
            Mode::Home
        };

        let mut app = Self {
            tree: None,
            #[cfg(target_os = "macos")]
            scoped_folder: scoped_folder::Store::local(),
            #[cfg(target_os = "macos")]
            folder_service: None,
            #[cfg(target_os = "macos")]
            menu_extra: None,
            #[cfg(target_os = "macos")]
            touch_bar: None,
            graphics,
            focus: NodeId(0),
            selected: None,
            selected_set: Default::default(),
            selection_anchor: None,
            hovered: None,
            view,
            size_mode,
            scan: None,
            cacheable_scan: true,
            progress: None,
            status: String::new(),
            error_notice: None,
            jobs: jobs::Jobs::default(),
            #[cfg(target_os = "macos")]
            watch: None,
            cache: None,
            index_worker: None,
            recent: Vec::new(),
            from_cache: false,
            cache_stale: false,
            cache_offline: false,
            volume_watch: Default::default(),
            show_settings: false,
            pending_preferences: None,
            shortcut_editor: None,
            show_about: false,
            show_goto: false,
            palette: None,
            return_focus: None,
            goto_draft: String::new(),
            focus_goto: false,
            file_dialog: None,
            update_check: Default::default(),
            json_writer: None,
            pending_screenshot: None,
            review_path: std::env::var_os("SPACE_UI_SHOT").map(PathBuf::from),
            last_exported_file: None,
            skipped_expanded: false,
            exclude_draft: settings.exclude_names.join(", "),
            filter: ViewFilter::default(),
            history_back: Vec::new(),
            history_fwd: Vec::new(),
            volumes: volumes::list_volumes_fast(),
            volume_sort: volumes::VolumeSort::default(),
            volumes_loading: false,
            volume_deadline: None,
            review: Vec::new(),
            mode,
            confirm_delete: false,
            delete_method: space_clean::DeleteMethod::Trash,
            delete_source: DeleteSource::default(),
            delete_progress: None,
            delete_started: None,
            delete_report: DeleteReport::default(),
            announcements: Default::default(),
            #[cfg(target_os = "macos")]
            recovery: Default::default(),
            show_tm_panel: false,
            confirm_tm_clean: false,
            tm_snapshots: Vec::new(),
            tm_loading: false,
            tm_cleaning: false,
            junk: JunkPanelState::default(),
            junk_scan_gen: 0,
            downloads: DownloadsState::default(),
            choosing_target: false,
            rules: RulesPanelState::default(),
            rule_mgr: None,
            rule_mgr_loading: false,
            bg_rx,
            bg_tx,
            busy: false,
            largest: LargestFiles::default(),
            insight_tab: InsightTab::default(),
            geom: None,
            settings,
            filter_draft: String::new(),
            preset_name: String::new(),
            searches: Vec::new(),
            ext_draft: String::new(),
            min_mb_draft: String::new(),
            max_mb_draft: String::new(),
            filter_edited_at: None,
            show_shortcuts: false,
            focus_filter: false,
            transition: None,
            pending_open,
            show_largest: false,
            expanded: HashSet::new(),
            tree_rows: Default::default(),
            tree_revealed: None,
            tree_scroll: None,
            compact_map: false,
            caches: caches::AppCaches::default(),
            #[cfg(target_os = "macos")]
            active_share_picker: None,
        };
        if matches!(app.mode, Mode::Home | Mode::Clean) {
            app.start_quick_clean_scan();
        }
        app
    }

    pub fn attach(mut self, cc: &eframe::CreationContext<'_>) -> Self {
        self.graphics.attach(cc);
        let ctx = &cc.egui_ctx;
        self.settings.apply_preferences(ctx);
        #[cfg(target_os = "macos")]
        {
            crate::links::mac::attach(ctx.clone());
            self.folder_service = crate::service::Provider::install(
                ctx,
                crate::i18n::t("Choose one local folder and finish any pending request."),
            );
        }
        self.cache = CacheStore::open().ok();
        self.index_worker = self.cache.as_ref().and_then(|store| {
            let worker = IndexWorker::new(store.clone(), self.bg_tx.clone(), ctx.clone())
                .map_err(|err| eprintln!("Could not start index worker: {err}"))
                .ok()?;
            worker
                .send(IndexTask::Init(self.settings.cache_ttl_days))
                .ok()?;
            Some(worker)
        });
        #[cfg(target_os = "macos")]
        self.refresh_snapshots();
        self.refresh_volumes_async();
        self.restore_filter();
        if std::env::var("SPACE_RENDERER").as_deref() == Ok("recover") {
            self.show_error(crate::i18n::t("Switched to OpenGL. Check interrupted work.").into());
        }
        self
    }

    fn stop_for_graphics_restart(&mut self, ctx: &egui::Context) {
        // Stop between destructive operations, let the in-flight item finish,
        // and drain its result before closing. No selection is ever replayed.
        jobs::stop(self.jobs.delete.clone());
        jobs::stop(self.jobs.snapshots.clone());
        self.poll_bg(ctx);
        if self.delete_progress.is_some() || self.tm_cleaning {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn toggle_fullscreen(ctx: &egui::Context) {
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
    }

    fn command_key(ctx: &egui::Context, key: Key, shift: bool) -> bool {
        ctx.input(|i| {
            i.events.iter().any(|event| {
                matches!(event,
                    egui::Event::Key{key:logical,physical_key,pressed:true,repeat:false,modifiers}
                    if (*logical==key||*physical_key==Some(key))
                        && (modifiers.command||modifiers.ctrl)
                        && !(modifiers.mac_cmd&&modifiers.ctrl)
                        && !modifiers.alt && modifiers.shift==shift
                )
            })
        })
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.palette.is_some() {
            self.palette_keys(ctx);
            return;
        }
        if self.show_settings {
            if let Some(editor) = self.shortcut_editor.as_mut() {
                if editor.handle(ctx) {
                    self.shortcut_editor = None;
                }
            } else if ctx.input(|i| i.key_pressed(Key::Escape))
                || Self::command_key(ctx, Key::Comma, false)
            {
                self.close_settings();
            }
            return;
        }
        let input = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Home),
                i.key_pressed(Key::End),
                i.key_pressed(Key::Slash),
                i.key_pressed(Key::Questionmark),
                i.modifiers,
                i.key_pressed(Key::Num1),
                i.key_pressed(Key::Num2),
                i.key_pressed(Key::Num3),
                i.key_pressed(Key::Num4),
                i.key_pressed(Key::C),
                i.key_pressed(Key::F),
                i.key_pressed(Key::O),
                i.key_pressed(Key::J),
                i.key_pressed(Key::L),
                i.key_pressed(Key::Y),
                i.key_pressed(Key::Delete),
                i.key_pressed(Key::Backspace),
                i.key_pressed(Key::Space),
                i.key_pressed(Key::Comma),
            )
        });
        let (
            up,
            down,
            left,
            right,
            enter,
            esc,
            home,
            end,
            slash,
            question,
            mods,
            n1,
            n2,
            n3,
            n4,
            key_c,
            key_f,
            key_o,
            key_j,
            key_l,
            key_y,
            key_del,
            key_back,
            space,
            key_comma,
        ) = input;
        if self.delete_report.open {
            // The report modal handles Escape. No underlying shortcuts.
            return;
        }

        let fullscreen_key = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } if (*key == Key::F11 && modifiers.is_none())
                    || (*key == Key::F
                        && modifiers.ctrl
                        && modifiers.mac_cmd
                        && !modifiers.shift
                        && !modifiers.alt) =>
                {
                    Some(*repeat)
                }
                _ => None,
            })
        });
        if let Some(repeated) = fullscreen_key {
            if !repeated {
                Self::toggle_fullscreen(ctx);
            }
            return;
        }

        if self.settings.bindings.palette_key_is_free()
            && !self.any_modal_open()
            && self.file_dialog.is_none()
            && shortcuts::take_palette_key(ctx)
        {
            self.open_palette(ctx);
            return;
        }

        let widget_input = ctx.wants_keyboard_input() && !ui::Pane::navigation_focus(ctx);
        let in_explore = self.mode == Mode::Explore && !self.choosing_target && self.tree.is_some();

        if in_explore
            && !self.any_modal_open()
            && (!widget_input || ctx.memory(|m| m.has_focus(ui::Pane::Search.id())))
            && Self::command_key(ctx, Key::G, mods.shift)
        {
            self.jump_match(mods.shift);
            return;
        }

        if !widget_input && !self.any_modal_open() {
            if let Some(shortcut) = self.settings.bindings.pressed(ctx) {
                let idle = self.scan.is_none() && !self.busy;
                match shortcut {
                    Shortcut::RefreshVolumes if !self.volumes_loading => {
                        self.refresh_volumes_async()
                    }
                    Shortcut::Reveal if in_explore => self.reveal_selected(),
                    Shortcut::RescanFolder if idle && in_explore => self.incremental_rescan_focus(),
                    Shortcut::Rescan if idle && in_explore => self.rescan_current(),
                    Shortcut::Rescan
                        if idle
                            && matches!(self.mode, Mode::Home | Mode::Clean)
                            && !self.junk.loading
                            && !self.downloads.loading =>
                    {
                        self.start_quick_clean_scan()
                    }
                    _ => {}
                }
                return;
            }
        }
        if (question || (mods.shift && slash)) && !widget_input {
            self.show_shortcuts = !self.show_shortcuts;
        }
        if mods.command || mods.ctrl {
            if in_explore {
                if n1 {
                    self.set_view(ViewMode::Sunburst);
                }
                if n2 {
                    self.set_view(ViewMode::Container);
                }
                if n3 {
                    self.set_view(ViewMode::Radial);
                }
                if n4 {
                    self.set_view(ViewMode::Cascade);
                }
                if up && !widget_input && !self.any_modal_open() {
                    self.select_parent();
                    return;
                }
                if key_c && mods.shift {
                    self.copy_focus_path(ctx);
                }
                if key_f {
                    self.focus_filter = true;
                }
                if !widget_input && !self.any_modal_open() {
                    if Self::command_key(ctx, Key::A, false) {
                        self.select_visible();
                        return;
                    }
                    if Self::command_key(ctx, Key::OpenBracket, false)
                        || Self::command_key(ctx, Key::Z, false)
                        || Self::command_key(ctx, Key::ArrowLeft, false)
                    {
                        self.go_back();
                        return;
                    }
                    if Self::command_key(ctx, Key::CloseBracket, false)
                        || Self::command_key(ctx, Key::ArrowRight, false)
                    {
                        self.go_forward();
                        return;
                    }
                }
            }
            if key_o && self.scan.is_none() && !self.busy {
                self.request_file_dialog(FileAction::Scan);
            }
            if key_j {
                self.open_junk_panel();
            }
            if key_l {
                self.open_goto_dialog();
            }
            if key_y && in_explore && !widget_input {
                self.quick_look_selected();
            }
            if key_comma {
                self.show_settings = true;
                self.show_about = false;
                self.show_goto = false;
            }
            if (key_del || key_back) && !widget_input {
                if mods.alt {
                    let direct_ids = if in_explore {
                        self.selected_deletable_nodes()
                    } else {
                        Vec::new()
                    };
                    if !direct_ids.is_empty() {
                        self.request_delete_nodes(
                            &direct_ids,
                            space_clean::DeleteMethod::Permanent,
                        );
                    } else if self.basket_len() > 0 {
                        self.request_permanent_basket();
                    }
                } else {
                    let selected_deletable = if in_explore {
                        self.selected_deletable_nodes().into_iter().next()
                    } else {
                        None
                    };
                    if self.basket_len() == 0 {
                        if let (Some(id), Some(tree)) = (selected_deletable, self.tree.as_ref()) {
                            review::toggle_in_tree(tree, &mut self.review, id);
                        }
                    }
                    if self.basket_len() > 0 {
                        self.request_trash();
                    }
                }
            }
            return;
        }

        if slash && in_explore && !widget_input {
            self.focus_filter = true;
        }
        if esc {
            if in_explore && !self.any_modal_open() {
                if let Some(GeomCache::Treemap { marquee, .. }) = &mut self.geom {
                    if marquee.take().is_some() {
                        ctx.stop_dragging();
                        return;
                    }
                }
            }
            if self.stop_active_job() {
                return;
            } else if self.show_goto {
                self.show_goto = false;
            } else if self.show_about {
                self.show_about = false;
            } else if self.show_shortcuts {
                self.show_shortcuts = false;
            } else if self.confirm_delete && self.delete_progress.is_none() {
                self.confirm_delete = false;
                self.delete_source = DeleteSource::default();
            } else if self.rules.open {
                self.rules.open = false;
            } else if self.show_tm_panel {
                self.confirm_tm_clean = false;
                self.show_tm_panel = false;
            } else if self.choosing_target && self.tree.is_some() {
                self.choosing_target = false;
            } else if self.filter.is_active() || !self.filter_draft.is_empty() {
                self.reset_filters();
            } else if in_explore {
                // Esc never switches tabs; going up only means something here.
                self.go_up();
            }
        }
        if in_explore && !widget_input && !mods.command && !mods.ctrl {
            if !self.any_modal_open() {
                if space {
                    self.quick_look_selected();
                    return;
                }
                if key_del || key_back {
                    self.toggle_selected_in_basket();
                    return;
                }
            }
            if self.any_modal_open() && (up || down || left || right || home || end) {
                return;
            }
            if mods.alt && self.view == ViewMode::Sunburst && (up || down || left || right) {
                let key = if up {
                    Key::ArrowUp
                } else if down {
                    Key::ArrowDown
                } else if left {
                    Key::ArrowLeft
                } else {
                    Key::ArrowRight
                };
                self.ring_step(key);
                return;
            }
            if !ctx.memory(|m| m.has_focus(ui::Pane::Map.id()))
                && self.tree_keys(up, down, left, right, mods.shift)
            {
                return;
            }
            if left || right {
                self.cycle_map_child(right);
            }
            if up {
                self.go_up();
            }
            if home {
                if let Some(tree) = &self.tree {
                    self.navigate(tree.root, true);
                }
            }
            if end || down {
                // Select / focus largest visible child in narrow map mode.
                if let Some(tree) = self.tree.clone() {
                    let first = tree.children(self.focus).iter().copied().find(|&cid| {
                        !self.filter.is_active() || {
                            let n = tree.node(cid);
                            self.filter.matches_node(n, self.size_mode)
                        }
                    });
                    if let Some(first) = first {
                        self.select_single(first);
                    }
                }
            }
        }
        if enter {
            if self.confirm_delete && (widget_input || self.delete_source.explicit) {
                // Let a focused sort, inspect or remove control handle Enter.
                return;
            }
            if self.confirm_delete
                && self.delete_progress.is_none()
                && !self.active_delete_items().is_empty()
            {
                self.apply_basket();
                return;
            }
            if self.show_tm_panel && self.confirm_tm_clean {
                self.apply_tm_clean();
                return;
            }
            if self.show_shortcuts {
                self.show_shortcuts = false;
                return;
            }
            if in_explore && !widget_input {
                let id = self.selected.or(self.hovered);
                if let Some(id) = id {
                    let is_dir = self
                        .tree
                        .as_ref()
                        .is_some_and(|t| t.try_node(id).is_some_and(|n| n.is_dir));
                    if is_dir {
                        self.navigate(id, true);
                    } else {
                        self.select_single(id);
                        self.reveal_selected();
                    }
                }
            }
        }
    }
}

impl eframe::App for SpaceApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        // Scripted gallery captures should not depend on the mouse position.
        if self.review_path.is_some() && std::env::var_os("SPACE_UI_STATIC").is_some() {
            input.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::PointerMoved(_)
                        | egui::Event::PointerButton { .. }
                        | egui::Event::MouseMoved(_)
                )
            });
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.review_path.is_none()
            && (self.settings.remember_folder || self.settings.saved_filter.is_some())
        {
            self.snapshot_filter();
            self.remember_folder();
            self.settings.save();
        }
        // Finish accepted writes. Never re-save a deleted, partial-in-flight or historical tree.
        self.finish_json_export();
        self.index_worker.take();
    }

    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        if self.review_path.is_some() {
            return;
        }
        self.remember_folder();
        self.snapshot_filter();
        self.settings.default_view = self.view;
        self.settings.default_size_mode = self.size_mode;
        self.settings.save();
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.graphics.failed() {
            self.stop_for_graphics_restart(ctx);
            return;
        }
        #[cfg(target_os = "macos")]
        if self.pending_open.is_none()
            && !self.any_modal_open()
            && self.file_dialog.is_none()
            && !self.busy
            && self.scan.is_none()
        {
            if let Some(path) = self
                .folder_service
                .as_ref()
                .and_then(crate::service::Provider::take)
                .or_else(crate::links::mac::take)
            {
                self.offer_folder(ctx, path);
            }
        }
        if let Some(path) = self.pending_open.take() {
            if path.to_str().is_some_and(|s| s.contains("://")) {
                if let Some(link) = path.to_str().and_then(crate::links::parse_link) {
                    self.goto_draft = link.display().to_string();
                    self.open_goto_dialog();
                } else {
                    self.show_error(crate::i18n::t("Invalid folder link").into());
                }
            } else if path.is_dir() {
                self.start_scan(path, false);
            } else {
                self.retryable_error(
                    crate::tr!("Folder not found: {}", path.display()),
                    notices::Retry::Scan(path),
                );
            }
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(path) = dropped.into_iter().next() {
            let dir = if path.is_dir() {
                path
            } else {
                path.parent().map(PathBuf::from).unwrap_or(path)
            };
            self.start_scan(dir, false);
        } else if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            ctx.request_repaint();
        }
        self.poll_bg(ctx);
        self.poll_scan(ctx);
        self.poll_volume_watch(ctx);
        #[cfg(target_os = "macos")]
        self.poll_folder_watch(ctx);
        self.handle_screenshot_events(ctx);
        self.dev_screenshot(ctx);
        self.apply_filter_debounce();
        self.handle_keys(ctx);
        self.persist_settings_from_viewport(ctx);
        #[cfg(target_os = "macos")]
        self.poll_menu_extra(ctx);
        #[cfg(target_os = "macos")]
        self.poll_touch_bar(ctx);

        if let Some(title) = self.caches.changed_title(self.tree.as_ref(), self.focus) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        self.ui(ctx);
        self.poll_file_dialog(ctx, frame);
    }
}

pub(crate) fn folder_arg(args: impl IntoIterator<Item = String>) -> Option<PathBuf> {
    args.into_iter()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .map(PathBuf::from)
}

/// Node for an absolute path inside the scanned tree, matching raw or NFC names.
fn find_path(tree: &space_core::SpaceTree, path: &std::path::Path) -> Option<NodeId> {
    tree.find_path(path)
}

fn is_live_node(tree: &SpaceTree, id: NodeId) -> bool {
    live_nodes(tree, 1)(id)
}

/// Validate both directions of the edges to the root. For a large batch,
/// index the children of wide directories once instead of rescanning a
/// sibling list for every queued row. Nothing is cached across tree changes.
fn live_nodes(tree: &SpaceTree, count: usize) -> impl FnMut(NodeId) -> bool + '_ {
    let mut wide = std::collections::HashMap::<NodeId, HashSet<NodeId>>::new();
    move |mut cur| {
        for _ in 0..tree.nodes.len() {
            let Some(node) = tree.try_node(cur) else {
                return false;
            };
            if cur == tree.root {
                return true;
            }
            let Some(parent) = node.parent else {
                return false;
            };
            let Some(parent_node) = tree.try_node(parent) else {
                return false;
            };
            let kids = &parent_node.children;
            let reachable = if count > 16 && kids.len() > 64 {
                wide.entry(parent)
                    .or_insert_with(|| kids.iter().copied().collect())
                    .contains(&cur)
            } else {
                kids.contains(&cur)
            };
            if !reachable {
                return false;
            }
            cur = parent;
        }
        false
    }
}

fn prune_deleted_from_tree(tree: &mut SpaceTree, deleted_paths: &[PathBuf]) {
    let mut ids: Vec<NodeId> = deleted_paths
        .iter()
        .filter_map(|p| find_path(tree, p))
        .filter(|&id| id != tree.root)
        .collect();
    ids.sort_by_key(|&id| std::cmp::Reverse(tree.path_to(id).len()));
    ids.dedup();
    for id in ids {
        if is_live_node(tree, id) {
            tree.remove_node(id);
        }
    }
}

fn capture_rescan_paths(
    tree: &SpaceTree,
    focus: NodeId,
    selected: Option<NodeId>,
    expanded: &HashSet<NodeId>,
    review: &[NodeId],
    history_back: &[NodeId],
    history_fwd: &[NodeId],
) -> RescanSavedPaths {
    RescanSavedPaths {
        focus: tree.fs_path(focus),
        selected_set: Vec::new(),
        selected: selected.map(|id| tree.fs_path(id)),
        expanded: expanded.iter().map(|&id| tree.fs_path(id)).collect(),
        review: review.iter().map(|&id| tree.fs_path(id)).collect(),
        history_back: history_back.iter().map(|&id| tree.fs_path(id)).collect(),
        history_fwd: history_fwd.iter().map(|&id| tree.fs_path(id)).collect(),
    }
}

#[cfg(test)]
mod folder_arg_tests {
    use super::folder_arg;
    use std::path::PathBuf;

    #[test]
    fn skips_flags() {
        let args = ["bin", "--offline", "/tmp/foo"].map(String::from);
        assert_eq!(folder_arg(args), Some(PathBuf::from("/tmp/foo")));
    }

    #[test]
    fn none_without_path() {
        let args = ["bin", "--offline"].map(String::from);
        assert_eq!(folder_arg(args), None);
    }
}

#[cfg(test)]
mod tree_state_tests {
    use super::{capture_rescan_paths, find_path, is_live_node, prune_deleted_from_tree};
    use space_core::{rescan_subtree, scan_path, Node, NodeId, ScanEvent, SizeMode, SpaceTree};
    use std::collections::HashSet;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn prune_deleted_removes_node_marks_descendants_dead_and_subtracts_ancestors() {
        let dir = Node {
            name: "root".into(),
            apparent_size: 300,
            allocated_size: 300,
            file_count: 2,
            is_dir: true,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 0,
            children: vec![NodeId(1), NodeId(3)],
            parent: None,
        };
        let sub = Node {
            name: "sub".into(),
            apparent_size: 200,
            allocated_size: 200,
            file_count: 1,
            is_dir: true,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 0,
            children: vec![NodeId(2)],
            parent: Some(NodeId(0)),
        };
        let child = Node {
            name: "child.bin".into(),
            apparent_size: 200,
            allocated_size: 200,
            file_count: 1,
            is_dir: false,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 0,
            children: vec![],
            parent: Some(NodeId(1)),
        };
        let keep = Node {
            name: "keep.bin".into(),
            apparent_size: 100,
            allocated_size: 100,
            file_count: 1,
            is_dir: false,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 0,
            children: vec![],
            parent: Some(NodeId(0)),
        };
        let mut tree = SpaceTree {
            root_path: "/tmp/test_root".into(),
            nodes: vec![dir, sub, child, keep],
            root: NodeId(0),
            scanned_at_unix: 0,
            item_count: 4,
            skipped_errors: 0,
            hardlink_candidates: 0,
            hardlinks_deduped: 0,
            skipped_roots: Vec::new(),
            volume_key: None,
            max_depth: None,
            include_hidden: None,
            raw_root_bytes: None,
            raw_names: std::collections::HashMap::new(),
        };

        assert!(is_live_node(&tree, NodeId(1)));
        assert!(is_live_node(&tree, NodeId(2)));

        prune_deleted_from_tree(
            &mut tree,
            &[
                PathBuf::from("/tmp/test_root/sub"),
                PathBuf::from("/tmp/test_root/sub/child.bin"),
            ],
        );

        assert!(is_live_node(&tree, NodeId(0)));
        assert!(is_live_node(&tree, NodeId(3)));
        assert!(!is_live_node(&tree, NodeId(1)));
        assert!(!is_live_node(&tree, NodeId(2)));
        assert_eq!(tree.node(NodeId(0)).size(SizeMode::OnDisk), 100);
        assert_eq!(tree.node(NodeId(0)).file_count, 1);
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(tag: &str) -> Self {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "space-app-test-{}-{}-{n}",
                tag,
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn incremental_rescan_preserves_focus_expanded_and_review_paths() {
        let dir = TestDir::new("rescan");
        let sub_a = dir.path().join("alpha");
        let sub_b = dir.path().join("beta");
        fs::create_dir_all(&sub_a).unwrap();
        fs::create_dir_all(&sub_b).unwrap();
        fs::write(sub_a.join("a.bin"), vec![1_u8; 600_000]).unwrap();
        fs::write(sub_b.join("b.bin"), vec![2_u8; 600_000]).unwrap();

        let handle = scan_path(dir.path().to_path_buf());
        let mut scanned = None;
        for ev in handle.events.iter() {
            if let ScanEvent::Done(t) = ev {
                scanned = Some(*t);
                break;
            }
        }
        let tree = scanned.expect("scan completes");
        let id_a = find_path(&tree, &sub_a).unwrap();
        let id_b = find_path(&tree, &sub_b).unwrap();
        let id_b_file = find_path(&tree, &sub_b.join("b.bin")).unwrap();

        let expanded = HashSet::from([id_b]);
        let review = vec![id_b_file];
        let saved = capture_rescan_paths(
            &tree,
            id_a,
            Some(id_a),
            &expanded,
            &review,
            &[tree.root],
            &[],
        );

        fs::write(sub_a.join("new.bin"), vec![3_u8; 700_000]).unwrap();
        let rescanned = rescan_subtree(&tree, id_a).expect("rescan succeeds");

        assert!(find_path(&rescanned, &saved.focus).is_some());
        assert_eq!(
            find_path(&rescanned, &sub_a.join("new.bin"))
                .map(|id| rescanned.node(id).apparent_size),
            Some(700_000)
        );
        assert!(saved
            .expanded
            .iter()
            .all(|p| find_path(&rescanned, p).is_some()));
        assert!(saved
            .review
            .iter()
            .all(|p| find_path(&rescanned, p).is_some()));
    }
}

#[cfg(test)]
mod ui_smoke_tests;
