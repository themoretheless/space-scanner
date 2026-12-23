#[cfg(target_os = "macos")]
mod cleanup;
use super::*;
use crate::i18n::{self, Lang};
use crate::largest_files::{InsightData, InsightTab, LargestFiles};
use crate::theme::{self, Skin};
use space_core::{Node, NodeId, SizeMode, SpaceTree};

#[test]
fn fixed_shortcuts_use_native_key_names_in_both_languages() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let mac = cfg!(target_os = "macos");
        let search = i18n::t("Search this scan  ⌘F");
        assert!(
            search.ends_with(if mac { "⌘F" } else { "Ctrl+F" }),
            "{search}"
        );
        assert!(search.starts_with(if lang == Lang::Ru {
            "Поиск"
        } else {
            "Search"
        }));
        assert_eq!(i18n::t("⌘⇧G"), if mac { "⌘⇧G" } else { "Ctrl+Shift+G" });
        assert_eq!(i18n::t("F11   ⌃⌘F"), if mac { "F11   ⌃⌘F" } else { "F11" });
        assert_eq!(
            i18n::t("⌥ ← → ↑ ↓"),
            if mac {
                "⌥ ← → ↑ ↓"
            } else {
                "Alt + ← → ↑ ↓"
            }
        );
        let hint = i18n::t(ViewMode::Sunburst.click_hint());
        assert!(hint.contains(if mac { "⌘-" } else { "Ctrl+" }), "{hint}");
        assert_eq!(i18n::t("Show in Finder").contains("Finder"), mac);
        let preview = i18n::t("Quick Look preview");
        if mac {
            assert_eq!(
                preview,
                if lang == Lang::Ru {
                    "Быстрый просмотр"
                } else {
                    "Quick Look preview"
                }
            );
        } else {
            assert_eq!(preview, i18n::t("Show in file manager"));
        }
        assert_eq!(i18n::t("files/⌘F.txt"), "files/⌘F.txt");
        assert_eq!(i18n::t("Show in Finder/⌘Z"), "Show in Finder/⌘Z");
    }
}

#[test]
fn more_menu_exposes_local_snapshots_only_where_supported() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        let ctx = egui::Context::default();
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.settings.reduce_motion = true;
        i18n::set(lang);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 800.));
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            )
        };
        frame(vec![]);
        let menu = label_center(&frame(vec![]), "More", screen);
        frame(vec![egui::Event::PointerMoved(menu)]);
        frame(click_at(menu));
        frame(vec![]);
        let panel = frame(vec![]);
        label_center(&panel, "Cleanup rules…", screen);
        label_center(&panel, "Choose folder…  ⌘O", screen);
        let snapshots = panel.shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Text(text)
            if text.galley.text() == i18n::t("Local snapshots…") && s.clip_rect.contains(text.pos))
        });
        assert_eq!(snapshots, cfg!(target_os = "macos"));
    }
}

#[test]
fn startup_skips_quick_clean_for_paths_and_links() {
    for arg in ["/tmp/scan here", "space-scanner://open?path=%2Ftmp"] {
        let request = folder_arg(["space-scanner".to_string(), arg.to_string()]);
        let app = SpaceApp::prepare(AppSettings::default(), Default::default(), request);
        assert_eq!(app.pending_open.as_deref(), Some(std::path::Path::new(arg)));
        assert!(matches!(app.mode, Mode::Explore));
        assert!(!app.junk.loading && !app.downloads.loading);
        assert!(app.jobs.junk.is_none() && app.jobs.downloads.is_none());
        assert!(app.cache.is_none() && app.index_worker.is_none());
    }
}

#[test]
fn aborting_before_renderer_attach_cancels_both_quick_clean_workers() {
    let mut jobs = jobs::Jobs::default();
    let junk = jobs::begin(&mut jobs.junk);
    let downloads = jobs::begin(&mut jobs.downloads);
    assert!(!jobs::stopped(&junk) && !jobs::stopped(&downloads));
    drop(jobs);
    assert!(jobs::stopped(&junk) && jobs::stopped(&downloads));
}

struct RestoreUiGlobals {
    lang: Lang,
    high_contrast: bool,
    skin: Skin,
}

impl Drop for RestoreUiGlobals {
    fn drop(&mut self) {
        i18n::set(self.lang);
        theme::set_high_contrast(self.high_contrast);
        let ctx = egui::Context::default();
        theme::set_skin(&ctx, self.skin);
    }
}

fn synthetic_tree() -> SpaceTree {
    let nodes = vec![
        Node {
            name: "root".into(),
            apparent_size: 10_000,
            allocated_size: 12_288,
            file_count: 3,
            is_dir: true,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 1_700_000_000,
            children: vec![NodeId(1), NodeId(3)],
            parent: None,
        },
        Node {
            name: "alpha".into(),
            apparent_size: 6_000,
            allocated_size: 8_192,
            file_count: 1,
            is_dir: true,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 1_700_000_000,
            children: vec![NodeId(2)],
            parent: Some(NodeId(0)),
        },
        Node {
            name: "big.bin".into(),
            apparent_size: 6_000,
            allocated_size: 8_192,
            file_count: 1,
            is_dir: false,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 1_700_000_000,
            children: Vec::new(),
            parent: Some(NodeId(1)),
        },
        Node {
            name: "beta".into(),
            apparent_size: 4_000,
            allocated_size: 4_096,
            file_count: 2,
            is_dir: true,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 1_650_000_000,
            children: vec![NodeId(4), NodeId(5)],
            parent: Some(NodeId(0)),
        },
        Node {
            name: "old.zip".into(),
            apparent_size: 3_000,
            allocated_size: 3_072,
            file_count: 1,
            is_dir: false,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 1_600_000_000,
            children: Vec::new(),
            parent: Some(NodeId(3)),
        },
        Node {
            name: "dup.log".into(),
            apparent_size: 1_000,
            allocated_size: 1_024,
            file_count: 1,
            is_dir: false,
            synthetic: false,
            permission_denied: false,
            birthtime_unix: None,
            mtime_unix: 1_650_000_000,
            children: Vec::new(),
            parent: Some(NodeId(3)),
        },
    ];
    SpaceTree {
        root_path: "/tmp/space-smoke-fixture".into(),
        nodes,
        root: NodeId(0),
        scanned_at_unix: 1_700_000_100,
        item_count: 6,
        skipped_errors: 0,
        hardlink_candidates: 0,
        hardlinks_deduped: 0,
        skipped_roots: Vec::new(),
        volume_key: None,
        max_depth: None,
        include_hidden: None,
        raw_root_bytes: None,
        raw_names: std::collections::HashMap::new(),
    }
}

impl SpaceApp {
    fn test_instance(tree: SpaceTree) -> Self {
        let (bg_tx, bg_rx) = crossbeam_channel::unbounded();
        let mut largest = LargestFiles::default();
        if let Some(req) = largest.begin(NodeId(0), SizeMode::OnDisk) {
            largest.complete_data(
                req,
                InsightData {
                    extensions: tree.extension_index(tree.root, 150_000),
                    consumers: vec![NodeId(1), NodeId(3)],
                    files: vec![
                        (NodeId(2), "alpha/big.bin".into(), 8_192),
                        (NodeId(4), "beta/old.zip".into(), 3_072),
                    ],
                    folders: vec![
                        (NodeId(1), "alpha".into(), 8_192),
                        (NodeId(3), "beta".into(), 4_096),
                    ],
                    oldest: vec![(NodeId(4), "beta/old.zip".into(), 3_072, 1_600_000_000)],
                    duplicates: vec![("dup.log".into(), 1_024, vec![NodeId(5)])],
                    types: vec![("bin".into(), 8_192, 1), ("zip".into(), 3_072, 1)],
                },
            );
        }
        Self {
            mode: Mode::Explore,
            graphics: Default::default(),
            #[cfg(target_os = "macos")]
            scoped_folder: Default::default(),
            #[cfg(target_os = "macos")]
            folder_service: None,
            #[cfg(target_os = "macos")]
            menu_extra: None,
            #[cfg(target_os = "macos")]
            touch_bar: None,
            tree: Some(Arc::new(tree)),
            focus: NodeId(0),
            selected: Some(NodeId(2)),
            selected_set: [NodeId(1), NodeId(2)].into(),
            selection_anchor: Some(NodeId(1)),
            hovered: Some(NodeId(1)),
            view: ViewMode::Sunburst,
            size_mode: SizeMode::OnDisk,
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
            goto_draft: "/tmp/space-smoke-fixture/alpha".into(),
            focus_goto: false,
            file_dialog: None,
            update_check: Default::default(),
            json_writer: None,
            pending_screenshot: None,
            review_path: None,
            last_exported_file: None,
            skipped_expanded: false,
            exclude_draft: String::new(),
            filter: ViewFilter::default(),
            history_back: Vec::new(),
            history_fwd: Vec::new(),
            volumes: Vec::new(),
            volume_sort: volumes::VolumeSort::default(),
            volumes_loading: false,
            volume_deadline: None,
            review: vec![NodeId(2)],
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
            largest,
            insight_tab: InsightTab::Files,
            geom: None,
            settings: AppSettings::default(),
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
            pending_open: None,
            show_largest: true,
            expanded: HashSet::from([NodeId(0), NodeId(1)]),
            tree_rows: Default::default(),
            tree_revealed: None,
            tree_scroll: None,
            compact_map: false,
            caches: caches::AppCaches::default(),
            #[cfg(target_os = "macos")]
            active_share_picker: None,
        }
    }
}

fn step_ui(ctx: &egui::Context, app: &mut SpaceApp, width: f32, height: f32) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        ..Default::default()
    };
    let output = ctx.run(input, |ctx| app.ui(ctx));
    assert!(
        !output.shapes.is_empty(),
        "expected rendered shapes at {width}x{height}"
    );
}

#[test]
fn minimum_for_insights_applies_before_aggregation_and_survives_refresh() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let ctx = egui::Context::default();
    let mut tree = synthetic_tree();
    for id in [1, 2, 3, 4] {
        let node = tree.node_mut(NodeId(id));
        node.allocated_size = 1 << 20;
        node.apparent_size = (1 << 20) - 1;
        if !node.is_dir {
            node.name = "match.zip".into();
        }
    }
    let mut app = SpaceApp::test_instance(tree);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 900.));
    let frame = |app: &mut SpaceApp, events| {
        ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        )
    };
    frame(&mut app, vec![]);
    let menu = label_center(&frame(&mut app, vec![]), "Any size", screen);
    frame(&mut app, click_at(menu));
    let gate = label_center(
        &frame(&mut app, vec![]),
        &format!("≥ {}", crate::i18n::bytes(1 << 20)),
        screen,
    );
    frame(&mut app, click_at(gate));
    assert_eq!(app.largest.minimum, 1 << 20);
    assert!(app.largest.is_loading());
    let poll = |app: &mut SpaceApp| {
        let msg = app
            .bg_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        app.bg_tx.send(msg).unwrap();
        app.poll_bg(&ctx);
    };
    poll(&mut app);
    assert_eq!(app.largest.minimum, 1 << 20);
    let data = app.largest.data();
    assert_eq!(
        (
            data.files.len(),
            data.folders.len(),
            data.oldest.len(),
            data.consumers.len()
        ),
        (2, 2, 2, 2)
    );
    assert_eq!(data.duplicates.len(), 1);
    assert_eq!(data.extensions.files().count(), 2);
    assert_eq!(data.types, [("zip".to_string(), 2 << 20, 2)]);
    app.size_mode = SizeMode::Apparent;
    app.schedule_largest();
    poll(&mut app);
    let data = app.largest.data();
    assert!(
        data.files.is_empty()
            && data.folders.is_empty()
            && data.oldest.is_empty()
            && data.duplicates.is_empty()
            && data.types.is_empty()
            && data.consumers.is_empty()
    );
    assert_eq!(data.extensions.files().count(), 0);
    app.largest.minimum = 0;
    app.schedule_largest();
    poll(&mut app);
    assert_eq!(app.largest.data().files.len(), 3);
}

#[test]
fn refreshing_insights_recomputes_same_focus_and_keeps_selection() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let initial = app.largest.state_token();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 900.));
    let mut frame = |events| {
        ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        )
    };
    frame(vec![]);
    let refresh = label_center(&frame(vec![]), "Refresh", screen);
    frame(click_at(refresh));
    assert!(app.largest.is_loading());
    assert!(app.largest.data().files.is_empty());
    let msg = app
        .bg_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    app.bg_tx.send(msg).unwrap();
    app.poll_bg(&ctx);
    assert_ne!(app.largest.state_token(), initial);
    assert_eq!(app.largest.data().files.len(), 3);
    assert_eq!(app.review, [NodeId(2)]);
    assert_eq!(app.selected, Some(NodeId(2)));
    assert!(app.show_largest && app.scan.is_none());
}

#[test]
fn histogram_filters_exports_and_opens_only_matching_files() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let ctx = egui::Context::default();
    let mut tree = synthetic_tree();
    tree.node_mut(NodeId(4)).allocated_size = 1 << 20;
    let mut app = SpaceApp::test_instance(tree);
    app.insight_tab = InsightTab::Sizes;
    app.clear_selection();
    app.filter.exclude = "dup".into();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 900.));
    let frame = |app: &mut SpaceApp, events| {
        ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        )
    };
    frame(&mut app, vec![]);
    let panel = frame(&mut app, vec![]);
    let csv = label_center(&panel, "Export CSV…", screen);
    frame(&mut app, click_at(csv));
    let dialog = app.file_dialog.take().unwrap();
    let (name, contents) = dialog.pending_export().unwrap();
    assert_eq!(name, "sizes.csv");
    let text = std::str::from_utf8(contents).unwrap();
    assert!(text.contains("0,1048576,1,8192\n"), "{text}");
    assert!(text.contains("1048576,10485760,1,1048576\n"));
    let row = label_center(&panel, "1 to <10 MiB", screen);
    frame(&mut app, click_at(row));
    assert_eq!(app.listed_ids().as_slice(), &[NodeId(4)]);
    app.largest.choose_bucket(None);
    assert!(app.listed_ids().is_empty());
}

#[test]
fn checking_listed_contents_is_opt_in_cancellable_and_never_queues_matches() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let root = std::env::temp_dir().join(format!(
        "space-check-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for (part, byte) in [("a", 1), ("b", 1), ("c", 2)] {
        std::fs::create_dir_all(root.join(part)).unwrap();
        std::fs::write(root.join(part).join("file.bin"), vec![byte; 1024 * 1024]).unwrap();
    }
    std::fs::write(root.join("a/copy.bin"), vec![1; 1024 * 1024]).unwrap();
    std::fs::write(root.join("a/other.bin"), vec![2; 1024 * 1024]).unwrap();
    std::fs::write(root.join("a/different.bin"), vec![1; 1024 * 1024 + 1]).unwrap();
    let tree = space_core::scan_path(&root).wait().unwrap();
    let mut app = SpaceApp::test_instance(tree);
    let ctx = egui::Context::default();
    app.review.clear();
    app.clear_selection();
    app.size_mode = SizeMode::Apparent;
    app.insight_tab = InsightTab::Duplicates;
    app.invalidate_largest();
    app.schedule_largest();
    let poll = |app: &mut SpaceApp| {
        let msg = app
            .bg_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        app.bg_tx.send(msg).unwrap();
        app.poll_bg(&ctx);
    };
    poll(&mut app);
    assert_eq!(app.listed_ids().len(), 3);
    assert!(app.jobs.comparing.is_none() && app.largest.checked.is_none());
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 920.));
    let frame = |app: &mut SpaceApp, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |c| app.ui(c),
        )
    };
    frame(&mut app, vec![]);
    let button = label_center(&frame(&mut app, vec![]), "Check listed contents", screen);
    frame(&mut app, click_at(button));
    assert!(app.jobs.comparing.is_some());
    poll(&mut app);
    assert_eq!(app.largest.checked.as_ref().unwrap().checked, 3);
    assert_eq!(app.listed_ids().len(), 2);
    assert!(app.review.is_empty() && app.selected.is_none());
    let button = label_center(&frame(&mut app, vec![]), "Show candidates", screen);
    frame(&mut app, click_at(button));
    assert_eq!(app.listed_ids().len(), 3);
    frame(&mut app, vec![]);
    let same = label_center(&frame(&mut app, vec![]), "Same folder only", screen);
    frame(&mut app, click_at(same));
    assert!(app.largest.is_loading() && app.largest.siblings);
    poll(&mut app);
    let ids = app.listed_ids();
    let tree = app.tree.as_ref().unwrap().clone();
    assert_eq!(ids.len(), 3);
    assert!(ids
        .iter()
        .all(|&id| tree.fs_path(id).parent() == Some(root.join("a").as_path())));
    app.compare_candidates();
    poll(&mut app);
    let mut names: Vec<_> = app
        .listed_ids()
        .iter()
        .map(|&id| tree.node(id).name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["copy.bin", "file.bin"]);
    app.largest.set_checked(None);
    app.compare_candidates();
    let token = app.jobs.comparing.as_ref().unwrap().clone();
    app.cancel_comparison();
    app.bg_tx
        .send(BgMsg::Compared(token, Default::default()))
        .unwrap();
    app.poll_bg(&ctx);
    assert!(app.largest.checked.is_none());
    assert_eq!(app.listed_ids().len(), 3);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn duplicate_warning_explains_soft_links_in_both_languages() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let ctx = egui::Context::default();
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.insight_tab = InsightTab::Duplicates;
        app.clear_selection();
        step_ui(&ctx, &mut app, 1280., 800.);
        let out = ctx.run(Default::default(), |ctx| app.ui(ctx));
        let label = i18n::t("Only name and size match. Symbolic links are skipped.");
        assert!(out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label && s.clip_rect.contains(t.pos))));
    }
}

#[test]
fn basket_jump_closes_review_selects_the_scanned_file_and_preserves_the_queue() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.filter.query = "no match".into();
    app.compact_map = true;
    app.review_basket();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 800.));
    let mut frame = |events| {
        ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        )
    };
    frame(vec![]);
    frame(vec![]);
    let target = label_center(&frame(vec![]), "Show in list", screen);
    frame(click_at(target));
    frame(vec![]);
    assert!(!app.confirm_delete && !app.show_largest && !app.compact_map && !app.busy);
    assert!(!app.filter.is_active());
    assert_eq!(app.selected_set.as_slice(), &[NodeId(2)]);
    assert!(app.tree_rows.contains(&NodeId(2)));
    assert_eq!(app.focus, NodeId(1));
    assert_eq!(app.review, [NodeId(2)]);
}

#[test]
fn queue_jump_reveals_last_virtual_finding_and_download_without_a_rescan() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.review.clear();
    app.junk.set_report(space_clean::ScanReport {
        total_bytes: 2000,
        findings: (0..2000)
            .map(|i| space_clean::Finding {
                rule_id: "cache.case".into(),
                category: "cache".into(),
                risk: "low".into(),
                path: format!("/tmp/queue-proof/{i}.log").into(),
                bytes: 1,
                is_dir: false,
                report_only: false,
                root: None,
                min_age_days: 0,
                modified_unix: None,
            })
            .collect(),
        rules_matched: 1,
        rules_scanned: 1,
        skipped_roots: vec![],
    });
    app.downloads.set_items(
        (0..80)
            .map(|i| crate::downloads::DownloadItem {
                path: format!("/tmp/dl/file-{i}.dmg").into(),
                name: format!("file-{i}.dmg"),
                bytes: 1024,
                is_dir: false,
                kind: crate::downloads::DownloadKind::Installer,
                age_secs: None,
            })
            .collect(),
    );
    app.downloads.set_selected(79, true);
    let count = app.basket_len();
    assert_eq!(count, 2001);
    for (i, (path, display)) in [
        ("/tmp/queue-proof/1999.log", "/tmp/queue-proof/1999.log"),
        ("/tmp/dl/file-79.dmg", "file-79.dmg"),
    ]
    .into_iter()
    .enumerate()
    {
        app.review_basket();
        app.show_queued_item(std::path::Path::new(path));
        assert!(
            !app.confirm_delete
                && app.mode == Mode::Clean
                && !app.junk.loading
                && !app.downloads.loading
        );
        let mut visible = false;
        for step in 1..=6 {
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280., 800.),
                    )),
                    time: Some((i * 6 + step) as f64),
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            );
            visible=output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==display&&s.clip_rect.contains(t.pos)));
        }
        assert!(visible, "Expected {path} in the visible viewport");
        assert_eq!(app.basket_len(), count);
    }
}

#[test]
fn review_only_never_executes_and_sorts_a_frozen_queue_in_both_languages() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let ctx = egui::Context::default();
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.settings.confirm_trash = false;
        app.review = vec![NodeId(4), NodeId(5)];
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
        let frame = |app: &mut SpaceApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            )
        };
        frame(&mut app, vec![]);
        let link = label_center(
            &frame(&mut app, vec![]),
            &crate::widgets::count_noun(2, "item"),
            screen,
        );
        frame(&mut app, click_at(link));
        assert!(app.confirm_delete && app.delete_source.review_only);
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        assert!(app.active_delete_items()[0].path.ends_with("old.zip"));
        app.review.push(NodeId(1));
        let panel = frame(&mut app, vec![]);
        label_center(&panel, "Close", screen);
        let by_path = label_center(&panel, "By path", screen);
        frame(&mut app, click_at(by_path));
        assert_eq!(app.active_delete_items().len(), 2);
        assert!(app.active_delete_items()[0].path.ends_with("dup.log"));
        send_key(&mut app, &ctx, Key::Enter, egui::Modifiers::NONE, false);
        app.apply_basket();
        assert!(app.confirm_delete && !app.busy && app.delete_progress.is_none());
        let size = label_center(&frame(&mut app, vec![]), "By size", screen);
        frame(&mut app, click_at(size));
        assert!(app.active_delete_items()[0].path.ends_with("old.zip"));
        assert_eq!(app.review, [NodeId(4), NodeId(5), NodeId(1)]);
    }
}

#[test]
fn removal_confirmations_keep_actions_visible_with_large_text_and_long_queues() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        for (size, font_size) in [
            (egui::vec2(640., 480.), Some(18)),
            (egui::vec2(760., 560.), None),
            (egui::vec2(760., 560.), Some(18)),
            (egui::vec2(1280., 800.), Some(18)),
        ] {
            for method in [
                space_clean::DeleteMethod::Trash,
                space_clean::DeleteMethod::Permanent,
            ] {
                let ctx = egui::Context::default();
                let mut app = SpaceApp::test_instance(synthetic_tree());
                app.settings.font_size = font_size;
                app.settings.language = Some(lang);
                app.settings.apply_preferences(&ctx);
                i18n::set(lang);
                app.review = vec![NodeId(4), NodeId(5)];
                match method {
                    space_clean::DeleteMethod::Trash => app.request_trash(),
                    space_clean::DeleteMethod::Permanent => app.request_permanent_basket(),
                }
                assert!(app.confirm_delete && !app.busy);
                // One caution group is the tallest case: it starts open and adds a notice.
                for item in &mut app.delete_source.items {
                    item.origin = BasketOrigin::QuickClean {
                        root: None,
                        min_age_days: 0,
                        category: "leftovers".into(),
                        caution: true,
                    };
                }
                let mut item = app.active_delete_items()[0].clone();
                for index in 2..100 {
                    item.path=PathBuf::from(format!("/tmp/space-smoke-fixture/a very long folder name for the removal confirmation/extra name {index}.zip"));
                    app.delete_source.items.push(item.clone());
                }
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let bytes = i18n::bytes(crate::app::basket_total_bytes(app.active_delete_items()));
                let mut frame = |events| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        },
                        |ctx| app.ui(ctx),
                    )
                };
                frame(vec![]);
                frame(vec![]);
                let out = frame(vec![]);
                let label = match method {
                    space_clean::DeleteMethod::Trash => crate::tr!("Move to Trash · {}", bytes),
                    space_clean::DeleteMethod::Permanent => {
                        crate::tr!("Delete permanently · {}", bytes)
                    }
                };
                label_center(&out, "Delete permanently, skipping the Trash", screen);
                label_center(&out, &label, screen);
                let title = match method {
                    space_clean::DeleteMethod::Trash => crate::tr!("Move {} to Trash?", bytes),
                    space_clean::DeleteMethod::Permanent => {
                        crate::tr!("Delete {} permanently?", bytes)
                    }
                };
                label_center(&out, &title, screen);
                let rect = |text: &str| {
                    out.shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(t) if t.galley.text() == text => {
                                Some(t.galley.rect.translate(t.pos.to_vec2()))
                            }
                            _ => None,
                        })
                        .unwrap()
                };
                let boxes = ["Delete permanently, skipping the Trash", "Cancel"]
                    .map(|text| rect(i18n::t(text)))
                    .into_iter()
                    .chain([rect(&label), rect(&title)])
                    .collect::<Vec<_>>();
                for (at, a) in boxes.iter().enumerate() {
                    assert!(screen.shrink(8.).contains_rect(*a), "{a:?} at {size:?}");
                    assert!(boxes[at + 1..].iter().all(|b| !a.intersects(*b)));
                }
                let pos = label_center(&out, "Cancel", screen);
                frame(vec![egui::Event::PointerMoved(pos)]);
                frame(click_at(pos));
                assert!(!app.confirm_delete && !app.busy && app.delete_progress.is_none());
                assert_eq!(app.review, [NodeId(4), NodeId(5)]);
            }
        }
    }
}

#[test]
fn checked_sources_tooltip_explains_the_deduplicated_total() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.mode = Mode::Clean;
        let path = app.tree.as_ref().unwrap().fs_path(NodeId(2));
        app.downloads
            .set_items(vec![crate::downloads::DownloadItem {
                path,
                name: "big.bin".into(),
                bytes: 8192,
                is_dir: false,
                kind: crate::downloads::DownloadKind::Installer,
                age_secs: None,
            }]);
        app.downloads.set_selected(0, true);
        assert_eq!(app.basket_bytes(), 8192);
        let ctx = egui::Context::default();
        app.settings.language = Some(lang);
        app.settings.apply_preferences(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(760., 560.));
        let mut frame = |time, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            )
        };
        frame(0., vec![]);
        let out = frame(0.1, vec![]);
        let target = out
            .shapes
            .iter()
            .filter_map(|s| {
                let egui::Shape::Text(t) = &s.shape else {
                    return None;
                };
                (t.galley.text() == i18n::bytes(8192))
                    .then(|| t.galley.rect.translate(t.pos.to_vec2()))
            })
            .max_by(|a, b| a.height().total_cmp(&b.height()))
            .unwrap();
        let pos = target.center();
        frame(0.2, vec![egui::Event::PointerMoved(pos)]);
        frame(0.7, vec![]);
        let shown = frame(0.8, vec![]);
        label_center(
            &shown,
            "Checked in each section before combining paths",
            screen,
        );
        for name in ["From Downloads", "From Folders"] {
            label_center(
                &shown,
                &crate::tr!("{}: {} · {}", i18n::t(name), 1, i18n::bytes(8192)),
                screen,
            );
        }
    }
}

#[test]
fn same_path_in_folders_and_quick_clean_retains_age_check_and_counts_once() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    for method in [
        space_clean::DeleteMethod::Trash,
        space_clean::DeleteMethod::Permanent,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut tree = synthetic_tree();
        tree.root_path = dir
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let path = tree.fs_path(NodeId(2));
        let root = path.parent().unwrap().to_owned();
        std::fs::create_dir(&root).unwrap();
        std::fs::write(&path, b"fresh data").unwrap();
        let mut app = SpaceApp::test_instance(tree);
        app.downloads
            .set_items(vec![crate::downloads::DownloadItem {
                path: path.clone(),
                name: "big.bin".into(),
                bytes: 8192,
                is_dir: false,
                kind: crate::downloads::DownloadKind::Installer,
                age_secs: None,
            }]);
        app.downloads.set_selected(0, true);
        app.junk.set_report(space_clean::ScanReport {
            total_bytes: 8192,
            findings: vec![space_clean::Finding {
                rule_id: "cache.fixture".into(),
                category: "cache".into(),
                risk: "low".into(),
                path: path.clone(),
                bytes: 8192,
                is_dir: false,
                report_only: false,
                root: Some(root.clone()),
                min_age_days: 7,
                modified_unix: None,
            }],
            rules_matched: 1,
            rules_scanned: 1,
            skipped_roots: vec![],
        });
        assert_eq!(app.junk.selected_count(), 1);
        assert_eq!(app.review, [NodeId(2)]);
        match method {
            space_clean::DeleteMethod::Trash => app.request_trash(),
            space_clean::DeleteMethod::Permanent => app.request_permanent_basket(),
        }
        assert_eq!(app.active_delete_items().len(), 1);
        assert_eq!(
            app.active_delete_items()[0].origin,
            BasketOrigin::QuickClean {
                root: Some(root),
                min_age_days: 7,
                category: "cache".into(),
                caution: false,
            }
        );
        app.junk.exclude_paths(std::slice::from_ref(&path));
        app.downloads.set_selected(0, false);
        app.review.clear();
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024., 720.));
        step_ui(&ctx, &mut app, 1024., 720.);
        step_ui(&ctx, &mut app, 1024., 720.);
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        );
        label_center(&out, i18n::t("Caches"), screen);
        assert!(app.confirm_delete && !app.busy);
        app.apply_basket();
        let start = Instant::now();
        while app.busy {
            app.poll_bg(&ctx);
            assert!(start.elapsed().as_secs() < 20);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(app.delete_report.errors.len(), 1);
        assert!(
            app.delete_report.errors[0].contains("modified"),
            "{}",
            app.delete_report.text()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"fresh data");
    }
}

#[test]
fn deletion_review_freezes_the_queue_and_allows_only_explicit_removals() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.settings.confirm_trash = true;
    app.request_trash();
    let reviewed = app.active_delete_items()[0].path.clone();
    app.review = vec![NodeId(1)];
    assert_ne!(app.basket_items()[0].path, reviewed);
    assert_eq!(app.active_delete_items().len(), 1);
    assert_eq!(app.active_delete_items()[0].path, reviewed);
    app.remove_from_active_delete(std::slice::from_ref(&reviewed));
    assert!(app.active_delete_items().is_empty());
    assert_eq!(app.review, vec![NodeId(1)]);
    app.confirm_delete = false;
    app.request_delete_nodes(&[NodeId(2)], space_clean::DeleteMethod::Trash);
    assert!(app.is_direct_delete());
    app.remove_from_active_delete(std::slice::from_ref(&reviewed));
    assert!(app.active_delete_items().is_empty());
    assert_eq!(app.review, vec![NodeId(1)]);
}

fn review_fixture() -> SpaceApp {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.settings.confirm_trash = true;
    let finding = |path: &str, category: &str, risk: &str, bytes| space_clean::Finding {
        rule_id: format!("{category}.case"),
        category: category.into(),
        risk: risk.into(),
        path: path.into(),
        bytes,
        is_dir: true,
        report_only: false,
        root: None,
        min_age_days: 0,
        modified_unix: None,
    };
    app.junk.set_report(space_clean::ScanReport {
        total_bytes: 0,
        findings: vec![
            finding("/tmp/review/cache/a", "caches", "low", 9 << 30),
            finding("/tmp/review/cache/b", "caches", "low", 4 << 30),
            finding("/tmp/review/old", "leftovers", "medium", 5 << 30),
        ],
        rules_matched: 2,
        rules_scanned: 2,
        skipped_roots: vec![],
    });
    use crate::junk_panel::JunkGroup;
    app.junk
        .set_category_selected(JunkGroup::Safe, "caches", true);
    app.junk
        .set_category_selected(JunkGroup::Review, "leftovers", true);
    app
}

#[test]
fn removal_review_groups_open_and_leave_the_list_and_the_method_can_change() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let ctx = egui::Context::default();
        let mut app = review_fixture();
        app.request_trash();
        assert_eq!(app.active_delete_items().len(), 4);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 800.));
        let frame = |app: &mut SpaceApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            )
        };
        let has = |out: &egui::FullOutput, text: &str| {
            out.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(t)
                    if t.galley.text() == text && shape.clip_rect.contains(t.pos))
            })
        };
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        let out = frame(&mut app, vec![]);
        assert!(!has(&out, "a"), "groups start closed");
        let caches = label_center(&out, "Caches", screen);
        frame(&mut app, click_at(caches));
        frame(&mut app, vec![]);
        let out = frame(&mut app, vec![]);
        assert!(has(&out, "a") && has(&out, "b"));

        // Switching the method keeps the list and renames the action; nothing starts.
        let permanent = label_center(&out, "Delete permanently, skipping the Trash", screen);
        frame(&mut app, click_at(permanent));
        assert_eq!(app.delete_method, space_clean::DeleteMethod::Permanent);
        frame(&mut app, vec![]);
        let out = frame(&mut app, vec![]);
        let total = i18n::bytes(app.basket_bytes());
        label_center(&out, &crate::tr!("Delete permanently · {}", total), screen);
        assert!(has(&out, "a"), "the open group stays open");
        assert!(app.confirm_delete && !app.busy && app.active_delete_items().len() == 4);

        // Taking a whole group off the list also clears it on the Quick clean screen.
        let groups = app.delete_source.groups();
        let paths: Vec<PathBuf> = groups[0]
            .indices
            .iter()
            .map(|&i| app.active_delete_items()[i].path.clone())
            .collect();
        assert_eq!(paths.len(), 2);
        let row = label_center(&out, "Caches", screen).y + 7.0;
        let close = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::LineSegment { points, .. } => Some(points[0]),
                egui::Shape::Path(path) => path.points.first().copied(),
                _ => None,
            })
            .filter(|p| (p.y - row).abs() < 14.0 && p.x > 900.0 && p.x < 985.0)
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .expect("the group has a remove button");
        frame(&mut app, click_at(close));
        assert_eq!(app.active_delete_items().len(), 2);
        assert_eq!(app.junk.selected_count(), 1);
        assert!(app.confirm_delete && !app.busy);
    }
}

#[test]
fn enter_never_accepts_removal_after_keyboard_work_inside_the_dialog() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let ctx = egui::Context::default();
    let mut app = review_fixture();
    app.request_trash();
    // Nothing on disk may be touched even if the assertion below fails.
    app.delete_source
        .items
        .retain(|item| item.path.starts_with("/tmp/review/cache"));
    app.delete_source.items.push({
        let mut other = app.delete_source.items[0].clone();
        other.origin = BasketOrigin::Folder;
        other.path = "/tmp/review/other".into();
        other
    });
    // Keys and drawing share a frame, as in the running app.
    let press_enter = |app: &mut SpaceApp| {
        let events = [true, false].map(|pressed| egui::Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 800.),
            )),
            events: events.into(),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            app.handle_keys(ctx);
            app.ui(ctx);
        });
    };
    for _ in 0..3 {
        step_ui(&ctx, &mut app, 1280., 800.);
    }
    let key = app.delete_source.groups()[0].key.clone();
    let id = egui::Id::new(("review_group", &key));
    ctx.memory_mut(|m| m.request_focus(id));
    step_ui(&ctx, &mut app, 1280., 800.);
    for open in [true, false, true] {
        press_enter(&mut app);
        for _ in 0..2 {
            step_ui(&ctx, &mut app, 1280., 800.);
        }
        assert_eq!(app.delete_source.is_open(&key), open);
        assert!(ctx.memory(|m| m.has_focus(id)), "the group keeps the focus");
        assert!(app.confirm_delete && !app.busy);
    }
    ctx.memory_mut(|m| m.surrender_focus(id));
    step_ui(&ctx, &mut app, 1280., 800.);
    press_enter(&mut app);
    assert!(
        app.confirm_delete && !app.busy,
        "a lost focus must not accept"
    );
}

/// One frame as in the running app: keys first, then drawing.
fn app_frame(
    ctx: &egui::Context,
    app: &mut SpaceApp,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        modifiers: events
            .iter()
            .find_map(|event| match event {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default(),
        events,
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        app.handle_keys(ctx);
        app.ui(ctx);
    })
}

fn key_press(key: Key, physical_key: Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    [true, false]
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: Some(physical_key),
            pressed,
            repeat: false,
            modifiers,
        })
        .into()
}

fn shows(out: &egui::FullOutput, text: &str) -> bool {
    out.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Text(t)
            if t.galley.text() == text && shape.clip_rect.contains(t.pos))
    })
}

const COMMAND_K: egui::Modifiers = egui::Modifiers {
    alt: false,
    ctrl: !cfg!(target_os = "macos"),
    shift: false,
    mac_cmd: cfg!(target_os = "macos"),
    command: true,
};

#[test]
fn palette_opens_from_a_text_field_finds_commands_in_both_languages_and_runs_them() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    let size = egui::vec2(1280., 800.);
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let ctx = egui::Context::default();
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.filter_draft = "keep me".into();
        app.focus_filter = true;
        for _ in 0..3 {
            app_frame(&ctx, &mut app, size, vec![]);
        }
        let search = ctx
            .memory(|m| m.focused())
            .expect("the search box has focus");
        // The letter on the K key of a Russian layout has no egui name.
        app_frame(
            &ctx,
            &mut app,
            size,
            key_press(Key::Quote, Key::K, COMMAND_K),
        );
        assert!(app.palette.is_some());
        assert_eq!(app.filter_draft, "keep me");
        app_frame(&ctx, &mut app, size, vec![]);
        let out = app_frame(&ctx, &mut app, size, vec![]);
        assert!(shows(&out, i18n::t("Scan")), "commands show before typing");

        app_frame(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::Text("экспорт".into())],
        );
        let out = app_frame(&ctx, &mut app, size, vec![]);
        assert_eq!(shows(&out, i18n::t("HTML report…")), lang == Lang::Ru);
        app_frame(
            &ctx,
            &mut app,
            size,
            key_press(Key::Escape, Key::Escape, egui::Modifiers::NONE),
        );
        assert!(app.palette.is_none());
        assert_eq!(
            app.filter_draft, "keep me",
            "Escape only closes the palette"
        );
        for _ in 0..3 {
            app_frame(&ctx, &mut app, size, vec![]);
        }
        assert_eq!(ctx.memory(|m| m.focused()), Some(search));

        // English names work in either language; Enter counts letters of its own frame.
        app.open_palette(&ctx);
        app_frame(&ctx, &mut app, size, vec![]);
        let mut events = vec![egui::Event::Text("keyboard sh".into())];
        events.extend(key_press(Key::Enter, Key::Enter, egui::Modifiers::NONE));
        app_frame(&ctx, &mut app, size, events);
        assert!(app.palette.is_none() && app.show_shortcuts);
        assert!(!app.busy && !app.confirm_delete);
        // Another dialog is open, so the palette stays out of the way.
        app_frame(&ctx, &mut app, size, key_press(Key::K, Key::K, COMMAND_K));
        assert!(app.palette.is_none());
    }
}

#[test]
fn palette_arrows_skip_commands_that_cannot_run_and_wrap() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let size = egui::vec2(640., 480.);
    app.view = ViewMode::Sunburst;
    app.open_palette(&ctx);
    app_frame(&ctx, &mut app, size, vec![]);
    app_frame(&ctx, &mut app, size, vec![egui::Event::Text("map".into())]);
    // "Map PNG screenshot…" fits best, then the Map group: Rings, Rectangles.
    for _ in 0..2 {
        let down = key_press(Key::ArrowDown, Key::ArrowDown, egui::Modifiers::NONE);
        app_frame(&ctx, &mut app, size, down);
    }
    let enter = key_press(Key::Enter, Key::Enter, egui::Modifiers::NONE);
    app_frame(&ctx, &mut app, size, enter);
    assert!(app.palette.is_none() && app.view == ViewMode::Container);

    // One step up from the first match wraps to the last one.
    app.open_palette(&ctx);
    app_frame(&ctx, &mut app, size, vec![]);
    app_frame(&ctx, &mut app, size, vec![egui::Event::Text("map".into())]);
    let up = key_press(Key::ArrowUp, Key::ArrowUp, egui::Modifiers::NONE);
    app_frame(&ctx, &mut app, size, up);
    let enter = key_press(Key::Enter, Key::Enter, egui::Modifiers::NONE);
    app_frame(&ctx, &mut app, size, enter);
    assert!(app.palette.is_none() && app.file_dialog.is_none());

    app.file_dialog = None;
    app.history_back.clear();
    app.history_fwd.clear();
    app.open_palette(&ctx);
    app_frame(&ctx, &mut app, size, vec![]);
    let focus = app.focus;
    app_frame(
        &ctx,
        &mut app,
        size,
        vec![egui::Event::Text("forward".into())],
    );
    let out = app_frame(&ctx, &mut app, size, vec![]);
    assert!(shows(&out, i18n::t("Not available now")));
    app_frame(
        &ctx,
        &mut app,
        size,
        key_press(Key::Enter, Key::Enter, egui::Modifiers::NONE),
    );
    assert!(app.palette.is_some(), "nothing to run keeps it open");
    assert_eq!(app.focus, focus);
}

#[test]
fn palette_hands_the_focus_on_and_ignores_a_held_key() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let size = egui::vec2(1280., 800.);
    let plain = |key| key_press(key, key, egui::Modifiers::NONE);
    let opened = |app: &mut SpaceApp, ctx: &egui::Context| {
        app_frame(ctx, app, size, key_press(Key::K, Key::K, COMMAND_K));
        for _ in 0..2 {
            app_frame(ctx, app, size, vec![]);
        }
        assert!(app.palette.is_some());
    };
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.focus_filter = true;
    for _ in 0..3 {
        app_frame(&ctx, &mut app, size, vec![]);
    }
    let search = ctx.memory(|m| m.focused()).unwrap();

    // Tab and a click outside both leave the focus where it was before.
    opened(&mut app, &ctx);
    app_frame(&ctx, &mut app, size, plain(Key::Tab));
    app_frame(&ctx, &mut app, size, vec![]);
    app_frame(&ctx, &mut app, size, click_at(egui::pos2(20., 780.)));
    for _ in 0..4 {
        app_frame(&ctx, &mut app, size, vec![]);
    }
    assert!(app.palette.is_none());
    assert_eq!(ctx.memory(|m| m.focused()), Some(search));

    // A command that opens a text field leaves the cursor in it.
    for (query, field_is_search) in [("search this", true), ("go to folder", false)] {
        ctx.memory_mut(|m| m.surrender_focus(search));
        opened(&mut app, &ctx);
        let mut events = vec![egui::Event::Text(query.into())];
        events.extend(plain(Key::Enter));
        app_frame(&ctx, &mut app, size, events);
        for _ in 0..4 {
            app_frame(&ctx, &mut app, size, vec![]);
        }
        let focused = ctx.memory(|m| m.focused()).expect("a field has the focus");
        assert_eq!(focused == search, field_is_search);
        assert_eq!(app.show_goto, !field_is_search);
        app.show_goto = false;
    }
    for _ in 0..2 {
        app_frame(&ctx, &mut app, size, vec![]);
    }

    // Down twice and back once with Tab stops on the second row.
    app.view = ViewMode::Sunburst;
    opened(&mut app, &ctx);
    app_frame(&ctx, &mut app, size, vec![egui::Event::Text("map".into())]);
    for modifiers in [
        egui::Modifiers::NONE,
        egui::Modifiers::NONE,
        egui::Modifiers::NONE,
        egui::Modifiers::SHIFT,
    ] {
        app_frame(
            &ctx,
            &mut app,
            size,
            key_press(Key::Tab, Key::Tab, modifiers),
        );
    }
    app_frame(&ctx, &mut app, size, plain(Key::Enter));
    assert!(app.view == ViewMode::Container);

    // egui marks a key as repeated while it stays down across frames.
    let hold = || key_press(Key::K, Key::K, COMMAND_K)[..1].to_vec();
    for _ in 0..6 {
        app_frame(&ctx, &mut app, size, hold());
        assert!(app.palette.is_some());
    }
}

#[test]
fn palette_keeps_the_chosen_file_when_a_rescan_replaces_the_tree() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let ctx = egui::Context::default();
    let size = egui::vec2(1280., 800.);
    for kept in [true, false] {
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.open_palette(&ctx);
        app_frame(&ctx, &mut app, size, vec![]);
        app_frame(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::Text("big.bin".into())],
        );
        let down = key_press(Key::ArrowDown, Key::ArrowDown, egui::Modifiers::NONE);
        app_frame(&ctx, &mut app, size, down);
        let mut tree = synthetic_tree();
        if !kept {
            // Another file now has the old id.
            tree.nodes[2].name = "other big.bin".into();
        }
        app.tree = Some(Arc::new(tree));
        app.caches.bump_tree_epoch();
        let enter = key_press(Key::Enter, Key::Enter, egui::Modifiers::NONE);
        app_frame(&ctx, &mut app, size, enter);
        assert_eq!(app.palette.is_none(), kept);
    }
}

#[test]
fn palette_finds_files_and_selects_them_in_folders() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|g| g.into_inner());
    let ctx = egui::Context::default();
    let mut tree = synthetic_tree();
    let parent = tree.nodes[5].parent.unwrap();
    // An entry detached by an earlier removal still sits in the array.
    let mut removed = tree.nodes[2].clone();
    removed.name = "big.bin.gone".into();
    removed.parent = Some(parent);
    tree.nodes.push(removed);
    let mut app = SpaceApp::test_instance(tree);
    app.mode = Mode::Home;
    app.filter.query = "hides everything".into();
    let size = egui::vec2(1280., 800.);
    app.open_palette(&ctx);
    app_frame(&ctx, &mut app, size, vec![]);
    app_frame(
        &ctx,
        &mut app,
        size,
        vec![egui::Event::Text("BIG.b".into())],
    );
    app_frame(&ctx, &mut app, size, vec![]);
    let out = app_frame(&ctx, &mut app, size, vec![]);
    assert!(shows(&out, "big.bin") && !shows(&out, "big.bin.gone"));
    let row = label_center(
        &out,
        "big.bin",
        egui::Rect::from_min_size(egui::Pos2::ZERO, size),
    );
    app_frame(&ctx, &mut app, size, click_at(row));
    assert!(app.palette.is_none() && app.mode == Mode::Explore);
    assert_eq!(app.selected, Some(NodeId(2)));
    assert!(!app.filter.is_active());
    assert_eq!(app.review, [NodeId(2)], "the basket is untouched");
}

#[test]
fn native_dialog_requests_are_deferred_and_do_not_replace_each_other() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.request_file_dialog(FileAction::Scan);
    app.request_file_dialog(FileAction::Screenshot);
    assert!(app.file_dialog.is_some());
    assert!(app.scan.is_none() && app.pending_screenshot.is_none());
    assert!(app.file_dialog.unwrap().is_scan_request());
}

#[test]
fn saved_partial_results_and_cleanup_size_are_explicit_in_both_languages() {
    let _ui = UI_GLOBALS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let ctx = egui::Context::default();
        let mut tree = synthetic_tree();
        let node = &mut tree.nodes[2];
        node.name = "· 1 small files".into();
        assert_eq!(i18n::node_label(node), "· 1 small files"); // literal filename
        node.synthetic = true;
        assert_eq!(
            i18n::node_label(node),
            if lang == Lang::Ru {
                "· 1 мелкий файл"
            } else {
                "· 1 small file"
            }
        );
        assert_eq!(node.name, "· 1 small files");
        // The sample of skipped paths can be empty even with IO errors.
        tree.skipped_errors = 9;
        tree.skipped_roots.clear();
        let mut app = SpaceApp::test_instance(tree);
        app.from_cache = true;
        app.review = vec![NodeId(1)];
        app.mode = Mode::Explore;
        theme::apply(&ctx, app.settings.skin);
        for size in [egui::vec2(760.0, 560.0), egui::vec2(1280.0, 800.0)] {
            step_ui(&ctx, &mut app, size.x, size.y);
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            );
            for expected in [
                i18n::t("Saved result").to_owned(),
                crate::tr!("Partial scan · {} skipped", 9),
                crate::tr!(
                    "From Folders · {} · {}",
                    i18n::count(1, "item"),
                    i18n::bytes(8192)
                ),
            ] {
                assert!(out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == expected && shape.clip_rect.contains(t.pos))), "missing {expected} at {size:?}");
            }
        }
        app.mode = Mode::Clean;
        app.review = vec![NodeId(1)];
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(760.0, 560.0),
                )),
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        );
        for expected in [
            i18n::t("Selected across tabs").to_owned(),
            crate::tr!("· Quick clean found {}", i18n::bytes(0)),
        ] {
            assert!(out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == expected && shape.clip_rect.contains(t.pos))), "missing {expected}");
        }
        let mut outcome = TrashOutcome {
            already_gone: 0,
            #[cfg(target_os = "macos")]
            receipts: vec![],
            deleted_paths: vec![PathBuf::from("fixture")],
            processed_bytes: 4096,
            freed_bytes: 4096,
            method: space_clean::DeleteMethod::Permanent,
            errors: vec![],
        };
        let status = outcome.summary();
        assert!(status.contains(&i18n::bytes(4096)));
        assert!(!status.contains("freed") && !status.contains("освобождено"));
        outcome.method = space_clean::DeleteMethod::Trash;
        let status = outcome.summary();
        assert!(status.contains(&i18n::bytes(4096)));
        assert!(!status.contains("1 items"));
    }
}

#[test]
fn selection_export_is_separate_from_review_and_omits_deleted_rows() {
    let mut tree = synthetic_tree();
    tree.remove_node(NodeId(5));
    let mut app = SpaceApp::test_instance(tree);
    app.review = vec![NodeId(2)];
    app.selected_set = [NodeId(4), NodeId(1), NodeId(4), NodeId(5), NodeId(9999)].into();
    app.selected = Some(NodeId(1));
    app.export_selection(None);
    let dialog = app.file_dialog.take().unwrap();
    let (name, bytes) = dialog.pending_export().unwrap();
    assert_eq!(name, "selection.csv");
    let check = |text: &str| {
        assert_eq!(text.lines().count(), 3);
        assert!(text.lines().nth(1).unwrap().contains("old.zip"));
        assert!(text.lines().nth(2).unwrap().contains("alpha"));
        assert!(!text.contains("big.bin") && !text.contains("dup.log"));
    };
    check(std::str::from_utf8(bytes).unwrap());
    let out = egui::Context::default().run(egui::RawInput::default(), |ctx| {
        app.export_selection(Some(ctx))
    });
    let text = out
        .platform_output
        .commands
        .into_iter()
        .find_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(s) => Some(s),
            _ => None,
        })
        .unwrap();
    assert!(text.starts_with("size_bytes\t"));
    check(&text);
    app.clear_selection();
    app.export_selection(None);
    assert!(app.file_dialog.is_none());
    app.select_single(NodeId(4));
    app.export_selection(None);
    let (_, bytes) = app.file_dialog.as_ref().unwrap().pending_export().unwrap();
    assert_eq!(std::str::from_utf8(bytes).unwrap().lines().count(), 2);
    assert_eq!(app.review, [NodeId(2)]);
}

#[test]
fn copy_targets_the_selected_path_or_synthetic_parent() {
    let ctx = egui::Context::default();
    let mut tree = synthetic_tree();
    tree.nodes[5].synthetic = true;
    let expected = [tree.fs_path(NodeId(2)), tree.fs_path(NodeId(3))];
    let mut app = SpaceApp::test_instance(tree);
    for (id, path) in [2, 5].into_iter().zip(expected) {
        app.selected = Some(NodeId(id));
        let out = ctx.run(egui::RawInput::default(), |ctx| app.copy_focus_path(ctx));
        assert!(out.platform_output.commands.iter().any(
            |cmd| matches!(cmd,egui::OutputCommand::CopyText(text) if std::path::Path::new(text)==path)
        ));
    }
}

#[test]
fn parent_selection_stops_at_root_without_changing_the_queue() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let queued = app.review.clone();
    app.navigate(NodeId(1), true);
    app.select_single(NodeId(2));
    app.select_parent();
    assert_eq!(app.selected, Some(NodeId(1)));
    assert_eq!(app.focus, NodeId(1));
    app.select_parent();
    app.select_parent();
    assert_eq!(app.focus, NodeId(0));
    assert_eq!(app.selected_set.as_slice(), &[NodeId(0)]);
    assert_eq!(app.review, queued);
}

fn press_tab(ctx: &egui::Context, app: &mut SpaceApp, shift: bool) -> Option<egui::Id> {
    let modifiers = egui::Modifiers {
        shift,
        ..Default::default()
    };
    let input = egui::RawInput {
        modifiers,
        events: [true, false]
            .map(|pressed| egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
            .to_vec(),
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| {
        app.handle_keys(ctx);
        app.ui(ctx);
    });
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
    ctx.memory(|m| m.focused())
}

fn live_messages(
    ctx: &egui::Context,
    app: &mut SpaceApp,
) -> Vec<(egui::accesskit::NodeId, String)> {
    let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
    out.platform_output
        .accesskit_update
        .unwrap()
        .nodes
        .into_iter()
        .filter(|(_, n)| {
            n.role() == egui::accesskit::Role::Status
                && n.live() == Some(egui::accesskit::Live::Polite)
        })
        .map(|(id, n)| (id, n.value().unwrap().to_string()))
        .collect()
}

#[test]
fn scan_announcements_separate_real_completion_from_progress_and_partial_clean() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let dir = std::env::temp_dir().join(format!("space-live-scan-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("clip"), b"sample").unwrap();
    app.start_scan(dir.clone(), true);
    assert!(app.announcements.scan.is_none());
    let started = Instant::now();
    while app.scan.is_some() {
        app.poll_scan(&ctx);
        assert!(started.elapsed().as_secs() < 10);
        std::thread::yield_now();
    }
    assert!(app.tree.is_some());
    let summary = crate::tr!("Scan finished · {}", app.status);
    let updates = live_messages(&ctx, &mut app);
    assert!(updates.iter().any(|(_, s)| *s == summary));
    app.status = "other action".into();
    assert_eq!(updates, live_messages(&ctx, &mut app));
    app.bg_tx
        .send(BgMsg::JunkScanDone {
            gen: app.junk_scan_gen,
            result: Ok(space_clean::ScanReport {
                findings: vec![],
                total_bytes: 0,
                rules_matched: 0,
                rules_scanned: 1,
                skipped_roots: vec!["denied".into()],
            }),
        })
        .unwrap();
    app.poll_bg(&ctx);
    let updated = live_messages(&ctx, &mut app);
    assert!(updated
        .iter()
        .any(|(_, s)| s.ends_with(&crate::tr!(" · {} skipped", 1))));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn selection_live_regions_change_on_selection_and_queue_but_not_hover() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    app.clear_selection();
    app.review.clear();
    step_ui(&ctx, &mut app, 1340., 940.);
    assert!(live_messages(&ctx, &mut app).is_empty());
    app.select_single(NodeId(2));
    let one = live_messages(&ctx, &mut app);
    assert_eq!(one.len(), 1);
    assert!(one[0].1.contains("alpha/big.bin") || one[0].1.contains("alpha\\big.bin"));
    app.hovered = Some(NodeId(3));
    assert_eq!(live_messages(&ctx, &mut app), one);
    app.toggle_select_node(NodeId(3));
    let two = live_messages(&ctx, &mut app);
    assert_eq!(two[0].0, one[0].0);
    assert!(two[0].1.contains(&crate::tr!("{} items selected", 2)));
    app.review.push(NodeId(2));
    let queued = live_messages(&ctx, &mut app);
    assert!(queued.iter().any(|(_, s)| s.contains(&i18n::bytes(8192))));
    app.clear_selection();
    assert!(live_messages(&ctx, &mut app)
        .iter()
        .any(|(_, s)| s == i18n::t("Nothing selected")));
}

#[test]
fn accessible_ids_survive_relayout_and_activate_a_ring_without_a_pointer() {
    use egui::accesskit::{Action, ActionRequest, Role, Toggled};
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.view = ViewMode::Sunburst;
    app.show_largest = false;
    app.clear_selection();
    app.review = vec![NodeId(1)];
    let mut last = None;
    for width in [1400., 1020., 1320.] {
        step_ui(&ctx, &mut app, width, 835.);
        let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        let (tab, _) = nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Tab && n.is_selected() == Some(true))
            .unwrap();
        let (row, r) = nodes
            .iter()
            .find(|(_, n)| n.role() == Role::TreeItem && n.label() == Some("alpha"))
            .unwrap();
        assert_eq!(r.toggled(), Some(Toggled::True));
        assert_eq!(r.level(), Some(1));
        let (ring, _) = nodes
            .iter()
            .find(|(_, n)| {
                n.role() == Role::Button
                    && n.label() == Some("alpha")
                    && n.supports_action(Action::Click)
            })
            .unwrap();
        let keys = (*tab, *row, *ring);
        if let Some(previous) = last {
            assert_eq!(previous, keys);
        }
        last = Some(keys);
    }
    let event = egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target: last.unwrap().2,
        data: None,
    });
    let _ = ctx.run(
        egui::RawInput {
            events: vec![event],
            ..Default::default()
        },
        |ctx| app.ui(ctx),
    );
    assert_eq!(app.selected, Some(NodeId(1)));
    assert_eq!(app.focus, NodeId(0));
}

#[test]
fn optional_columns_extend_the_accessible_row_instead_of_replacing_the_path() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.settings.modified_column = true;
    app.settings.extension_column = true;
    app.show_largest = false;
    app.expanded.insert(NodeId(1));
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    step_ui(&ctx, &mut app, 1300., 920.);
    let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
    let access = out.platform_output.accesskit_update.unwrap();
    let row = access
        .nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == egui::accesskit::Role::TreeItem && n.label() == Some("big.bin"))
        .unwrap();
    let desc = row.description().unwrap();
    assert!(desc.contains(" · bin"), "{desc}");
    assert!(
        desc.contains("alpha")
            && desc.contains("big.bin")
            && desc.contains(&i18n::bytes(8192))
            && desc.contains(&i18n::date_ymd(1_700_000_000)),
        "{desc}"
    );
}

#[test]
fn accessibility_tree_describes_paths_and_synthetic_parents_in_both_languages() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        for synthetic in [false, true] {
            let mut tree = synthetic_tree();
            tree.nodes[2].synthetic = synthetic;
            let target = if synthetic { NodeId(1) } else { NodeId(2) };
            let path = tree.fs_path(target).display().to_string();
            let label = i18n::node_label(tree.node(NodeId(2))).into_owned();
            let mut app = SpaceApp::test_instance(tree);
            app.select_single(NodeId(2));
            app.show_largest = false;
            app.expanded.insert(NodeId(1));
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            step_ui(&ctx, &mut app, 1300., 920.);
            let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
            let access = out.platform_output.accesskit_update.unwrap();
            let (_, node) = access
                .nodes
                .iter()
                .find(|(_, n)| n.label() == Some(label.as_str()) && n.description().is_some())
                .expect("described row");
            let desc = node.description().unwrap();
            assert!(
                desc.contains(&path) && desc.contains(&i18n::bytes(8192)),
                "{desc}"
            );
            assert_eq!(node.is_selected(), Some(true));
            assert_eq!(desc.contains("big.bin"), !synthetic);
        }
    }
}

#[test]
fn tab_cycles_rendered_folder_panels_only() {
    use ui::Pane::*;
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for (width, map, order) in [
        (1400., false, vec![Search, List, Map, Details]),
        (1060., false, vec![Search, List, Map, Details]),
        (780., false, vec![Search, List, Details]),
        (780., true, vec![Search, Map, Details]),
    ] {
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.compact_map = map;
        let ctx = egui::Context::default();
        step_ui(&ctx, &mut app, width, 900.);
        for panel in order.into_iter().chain([Search]) {
            assert_eq!(
                press_tab(&ctx, &mut app, false),
                Some(panel.id()),
                "width={width}, {panel:?}"
            );
        }
        app.show_settings = true;
        let other = press_tab(&ctx, &mut app, false);
        assert_ne!(other, Some(List.id()));
        assert_eq!(app.selected, Some(NodeId(2)));
    }
}

#[test]
fn shift_tab_cycles_back_without_invisible_targets() {
    use ui::Pane::*;
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for (width, selected, order) in [
        (1380., true, vec![Details, Map, List, Search, Details]),
        (1010., false, vec![Map, List, Search, Map]),
        (710., false, vec![Map, Search, Map]),
    ] {
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.compact_map = true;
        if !selected {
            app.clear_selection();
        }
        let ctx = egui::Context::default();
        step_ui(&ctx, &mut app, width, 830.);
        for panel in order {
            assert_eq!(
                press_tab(&ctx, &mut app, true),
                Some(panel.id()),
                "{panel:?}"
            );
        }
        assert_eq!(press_tab(&ctx, &mut app, false), Some(Search.id()));
    }
}

#[test]
fn losing_scanned_volume_cancels_confirmation_and_keeps_selection_for_review() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut tree = synthetic_tree();
    tree.volume_key = Some([3; 16]);
    let mut app = SpaceApp::test_instance(tree);
    app.volumes = vec![VolumeInfo {
        network: false,
        external: false,
        name: "Disposable disk".into(),
        mount: "/tmp/space-smoke-fixture".into(),
        offline: false,
        total: 200,
        available: 11,
        snapshot_count: 0,
        apfs_consumed: None,
    }];
    app.request_trash();
    assert!(app.confirm_delete);
    app.bg_tx.send(BgMsg::Volumes(Ok(vec![]))).unwrap();
    let ctx = egui::Context::default();
    app.poll_bg(&ctx);
    assert!(app.cache_offline && !app.confirm_delete && !app.busy);
    assert!(app.status.contains(i18n::t(volume_watch::NOTICE)));
    app.request_permanent_basket();
    assert!(!app.confirm_delete && !app.busy);
    assert_eq!(app.review, [NodeId(2)]);
    app.review_basket();
    assert!(app.confirm_delete && app.delete_source.review_only);
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "creates and detaches a private APFS sparse image"]
fn real_replaced_disk_cannot_receive_a_pending_deletion() {
    use std::{fs, process::Command};
    let fixture = std::env::temp_dir().join(format!(
        "space-eject-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&fixture).unwrap();
    let root = fixture.join("mount");
    let image = fixture.join("test.sparseimage");
    fs::create_dir(&root).unwrap();
    let disk = || Command::new("/usr/bin/hdiutil");
    assert!(disk()
        .args([
            "create",
            "-quiet",
            "-size",
            "64m",
            "-type",
            "SPARSE",
            "-fs",
            "APFS",
            "-volname",
            "SpaceQueueQA"
        ])
        .arg(&image)
        .status()
        .unwrap()
        .success());
    assert!(disk()
        .args([
            "attach",
            "-quiet",
            "-nobrowse",
            "-noautoopen",
            "-mountpoint"
        ])
        .arg(&root)
        .arg(&image)
        .status()
        .unwrap()
        .success());
    struct Detach(PathBuf);
    impl Drop for Detach {
        fn drop(&mut self) {
            assert!(Command::new("/usr/bin/hdiutil")
                .args(["detach", "-quiet"])
                .arg(&self.0)
                .status()
                .unwrap()
                .success());
        }
    }
    let mounted = Detach(root.clone());
    let path = root.join("candidate");
    fs::write(&path, vec![1u8; 1024 * 1024]).unwrap();
    let tree = space_core::scan_path(&root).wait().unwrap();
    let id = tree.find_path(&path).unwrap();
    let mut app = SpaceApp::test_instance(tree);
    app.review = vec![id];
    app.settings.confirm_permanent_delete = true;
    app.request_permanent_basket();
    assert!(app.confirm_delete && app.delete_source.volume.as_ref().unwrap().matches());
    drop(mounted);
    fs::create_dir_all(&root).unwrap();
    fs::write(&path, b"other filesystem").unwrap();
    assert!(!app.delete_source.volume.as_ref().unwrap().matches());
    app.apply_basket();
    let msg = app
        .bg_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    assert!(matches!(&msg,BgMsg::DeleteDone(Err(e)) if e==&[i18n::t(volume_watch::NOTICE)]));
    assert_eq!(fs::read(&path).unwrap(), b"other filesystem");
    assert_eq!(app.review, [id]);
    fs::remove_dir_all(fixture).unwrap();
}

#[test]
fn picker_capacity_changes_visible_order_on_click() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.choosing_target = true;
    let fake = |name: &str, total, available| VolumeInfo {
        name: name.into(),
        mount: format!("/Volumes/{name}").into(),
        total,
        available,
        external: false,
        network: false,
        offline: false,
        apfs_consumed: None,
        snapshot_count: 0,
    };
    app.volumes = vec![fake("Amber", 100, 10), fake("Blue", 900, 870)];
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180., 820.));
    step_ui(&ctx, &mut app, 1180., 820.);
    let draw = |a: &mut SpaceApp, events| {
        ctx.run(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| a.ui(ctx),
        )
    };
    let out = draw(&mut app, vec![]);
    assert!(label_center(&out, "Amber", screen).y < label_center(&out, "Blue", screen).y);
    let out = draw(&mut app, click_at(label_center(&out, "Capacity", screen)));
    assert_eq!(app.volume_sort, volumes::VolumeSort::Capacity);
    assert!(label_center(&out, "Amber", screen).y > label_center(&out, "Blue", screen).y);
    let out = draw(&mut app, click_at(label_center(&out, "Name", screen)));
    assert_eq!(app.volume_sort, volumes::VolumeSort::Name);
    assert!(label_center(&out, "Amber", screen).y < label_center(&out, "Blue", screen).y);
}

#[test]
fn picker_shows_age_for_current_volume_even_before_index_save() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut tree = synthetic_tree();
    tree.root_path = "/".into();
    tree.scanned_at_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 7200;
    let mut app = SpaceApp::test_instance(tree);
    app.choosing_target = true;
    app.volumes = vec![VolumeInfo {
        network: false,
        external: true,
        name: "Test volume".into(),
        mount: "/".into(),
        offline: false,
        total: 100,
        available: 20,
        apfs_consumed: None,
        snapshot_count: 0,
    }];
    let ctx = egui::Context::default();
    step_ui(&ctx, &mut app, 1180., 820.);
    let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
    label_center(
        &out,
        "External",
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180., 820.)),
    );
    #[cfg(not(windows))]
    label_center(
        &out,
        "Startup disk",
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180., 820.)),
    );
    app.volumes[0].external = false;
    app.volumes[0].network = true;
    let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
    label_center(
        &out,
        "Network",
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180., 820.)),
    );
    let expected = crate::tr!("Last scanned {}", i18n::age(7200));
    assert!(out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==expected && s.clip_rect.contains(t.pos))));
}

#[test]
fn consumer_rows_do_not_overlap_and_follow_size_mode() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut tree = synthetic_tree();
    assert_eq!(
        tree.top_children(tree.root, SizeMode::OnDisk, 2),
        vec![NodeId(1), NodeId(3)]
    );
    let children = tree.top_children(tree.root, SizeMode::OnDisk, 100);
    assert_eq!(
        children
            .iter()
            .map(|&id| tree.node(id).allocated_size)
            .sum::<u64>(),
        tree.node(tree.root).allocated_size
    );
    tree.nodes[3].apparent_size = 9000;
    assert_eq!(
        tree.top_children(tree.root, SizeMode::Apparent, 1),
        vec![NodeId(3)]
    );
    assert_eq!(
        tree.top_children(NodeId(1), SizeMode::Apparent, 10),
        vec![NodeId(2)]
    );
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.insight_tab = InsightTab::Consumers;
    step_ui(&ctx, &mut app, 1400., 920.);
    let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
    for name in [i18n::t("Consumer"), "alpha", "beta", "67%", "33%"] {
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==name && s.clip_rect.contains(t.pos))), "missing {name}");
    }
}

#[test]
fn default_open_action_is_only_shown_for_real_files() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let ctx = egui::Context::default();
    for (id, synthetic, expected) in [(2, false, true), (1, false, false), (2, true, false)] {
        let mut tree = synthetic_tree();
        tree.nodes[2].synthetic = synthetic;
        let mut app = SpaceApp::test_instance(tree);
        app.select_single(NodeId(id));
        step_ui(&ctx, &mut app, 1480., 970.);
        let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
        let shown=out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==i18n::t("Open with default app") && s.clip_rect.contains(t.pos)));
        assert_eq!(shown, expected, "id={id}, synthetic={synthetic}");
        if !synthetic {
            for label in ["Quick Look", "Open in Terminal"] {
                let visible = out.shapes.iter().any(|s| {
                    matches!(&s.shape, egui::Shape::Text(text)
                    if text.galley.text() == i18n::t(label) && s.clip_rect.contains(text.pos))
                });
                assert_eq!(visible, cfg!(target_os = "macos"), "{label}, id={id}");
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn service_path_waits_for_explicit_go_and_escape_preserves_tree_and_basket() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    let tree = app.tree.clone().unwrap();
    let review = app.review.clone();
    let dir = tempfile::tempdir().unwrap();
    app.offer_folder(&ctx, dir.path().to_owned());
    assert!(app.show_goto && app.focus_goto && app.scan.is_none());
    assert_eq!(PathBuf::from(&app.goto_draft), dir.path());
    send_key(&mut app, &ctx, Key::Escape, Default::default(), false);
    assert!(!app.show_goto && app.scan.is_none() && !app.busy);
    assert!(Arc::ptr_eq(app.tree.as_ref().unwrap(), &tree));
    assert_eq!(app.review, review);
}

#[cfg(target_os = "macos")]
#[test]
fn menu_extra_actions_guard_pending_confirmations_and_folder_sheet() {
    use crate::status::Action;
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    assert!(!app.settings.menu_extra && app.menu_extra.is_none());
    assert!(!app.settings.touch_bar && app.touch_bar.is_none());
    app.confirm_delete = true;
    let review = app.review.clone();
    for action in [Action::Show, Action::Choose, Action::Refresh] {
        app.native_action(&ctx, action);
        assert!(app.confirm_delete && app.file_dialog.is_none() && !app.volumes_loading);
        assert_eq!(app.review, review);
    }
    app.confirm_delete = false;
    app.native_action(&ctx, Action::Choose);
    assert!(app.file_dialog.as_ref().unwrap().is_scan_request());
    app.native_action(&ctx, Action::Refresh);
    assert!(!app.volumes_loading);
}

#[cfg(target_os = "macos")]
#[test]
fn scoped_folder_is_explicit_and_does_not_serialize_access_into_settings() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("opt-in");
    std::fs::create_dir(&dir).unwrap();
    let file = temp.path().join("folder.bookmark");
    app.scoped_folder = scoped_folder::Store::at(Some(file.clone()));
    let ctx = egui::Context::default();
    app.settings.pinned_roots.push(dir.clone());
    assert!(!file.exists());
    app.show_settings = true;
    app.request_file_dialog(FileAction::RememberFolder);
    app.choose_test_destination(&ctx, dir.canonicalize().unwrap());
    assert!(file.exists() && app.scan.is_none());
    app.settings.pinned_roots.clear();
    let json = serde_json::to_string(&app.settings).unwrap();
    assert!(!json.contains("opt-in") && !json.contains("bookmark"));
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 720.));
    let mut frame = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        )
    };
    frame(vec![]);
    frame(vec![]);
    let pos = label_center(&frame(vec![]), "Open saved folder", screen);
    frame(click_at(pos));
    assert!(!app.show_settings);
    assert_eq!(
        app.scan.as_ref().unwrap().requested_root(),
        dir.canonicalize().unwrap()
    );
    app.scan.take().unwrap().wait().unwrap();
}

#[test]
fn first_run_access_copy_works_in_both_tabs_and_persists_dismissal() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        skin: theme::skin(),
        high_contrast: theme::high_contrast(),
    };
    for lang in [Lang::En, Lang::Ru] {
        for mode in [Mode::Explore, Mode::Clean] {
            let ctx = egui::Context::default();
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("settings.json");
            let mut app = SpaceApp::test_instance(synthetic_tree());
            app.settings = AppSettings::load_from(&path);
            assert!(app.settings.access_tip_pending);
            app.mode = mode;
            app.clear_selection();
            app.review_path = Some(temp.path().join("test.png"));
            app.settings.language = Some(lang);
            app.settings.font_size = Some(18);
            app.settings.apply_preferences(&ctx);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
            let mut frame = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.ui(ctx),
                )
            };
            frame(vec![]);
            let out = frame(vec![]);
            label_center(&out, "Folder access", screen);
            label_center(&out, SpaceApp::ACCESS_TIP, screen);
            let pos = label_center(&out, "Got it", screen);
            frame(click_at(pos));
            assert!(!app.settings.access_tip_pending);
            app.settings.write_to(&path).unwrap();
            let restored = AppSettings::load_from(&path);
            assert!(
                !restored.access_tip_pending
                    && restored.confirm_trash
                    && restored.confirm_permanent_delete
            );
            assert!(app.file_dialog.is_none() && app.tree.is_some());
        }
    }
}

#[test]
fn retry_click_scans_original_missing_root_and_never_replays_delete() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        skin: theme::skin(),
        high_contrast: theme::high_contrast(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let mut app = SpaceApp::test_instance(synthetic_tree());
        let ctx = egui::Context::default();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("returned disk");
        let wait = |app: &mut SpaceApp| {
            let start = Instant::now();
            while app.scan.is_some() {
                app.poll_scan(&ctx);
                assert!(start.elapsed().as_secs() < 10);
                std::thread::yield_now();
            }
        };
        app.start_scan(root.clone(), true);
        wait(&mut app);
        assert!(app.tree.is_none() && app.error_notice.is_some());
        std::fs::create_dir(&root).unwrap();
        let path = root.join("recover.txt");
        std::fs::write(&path, b"recover").unwrap();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
        let frame = |app: &mut SpaceApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            )
        };
        let has_retry = |out: &egui::FullOutput| {
            out.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(text) if text.galley.text()==i18n::t("Retry")))
        };
        app.show_settings = true;
        frame(&mut app, vec![]);
        assert!(!has_retry(&frame(&mut app, vec![])));
        app.close_settings();
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        let pos = label_center(&frame(&mut app, vec![]), "Retry", screen);
        frame(&mut app, click_at(pos));
        assert!(app.error_notice.is_none() && app.scan.is_some());
        assert_eq!(app.scan.as_ref().unwrap().requested_root(), root);
        wait(&mut app);
        assert_eq!(app.tree.as_ref().unwrap().root_fs_path(), root);
        app.bg_tx
            .send(BgMsg::DeleteDone(Err(vec!["denied".into()])))
            .unwrap();
        app.poll_bg(&ctx);
        app.delete_report.open = false;
        frame(&mut app, vec![]);
        assert!(!has_retry(&frame(&mut app, vec![])));
        assert_eq!(std::fs::read(path).unwrap(), b"recover");
        assert!(!app.busy && app.jobs.delete.is_none());
    }
}

#[test]
fn errors_reach_narrow_windows_and_expire_without_erasing_status() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.bg_tx
        .send(BgMsg::OpenError("broken.bin".into()))
        .unwrap();
    app.poll_bg(&ctx);
    assert!(app.status.contains("broken.bin"));
    step_ui(&ctx, &mut app, 680., 520.);
    for (time, visible) in [(1., true), (12., false)] {
        let out = ctx.run(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        );
        assert_eq!(
            out.platform_output
                .accesskit_update
                .unwrap()
                .nodes
                .iter()
                .any(|(_, n)| n.role() == egui::accesskit::Role::Alert
                    && n.value() == Some(&app.status)),
            visible
        );
        assert!(app.status.contains("broken.bin"));
    }
}

#[test]
fn long_session_navigation_is_bounded_and_reversible() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    for i in 0..10_000 {
        app.navigate(NodeId(if i % 2 == 0 { 1 } else { 3 }), true);
    }
    assert_eq!(app.history_back.len(), actions::HISTORY_LIMIT);
    for _ in 0..actions::HISTORY_LIMIT {
        app.go_back();
    }
    assert_eq!(app.history_fwd.len(), actions::HISTORY_LIMIT);
    assert!(app.history_back.is_empty());
    for _ in 0..actions::HISTORY_LIMIT {
        app.go_forward();
    }
    assert!(app.history_fwd.is_empty());
    assert_eq!(app.focus, NodeId(3));
}

#[cfg(target_os = "macos")]
#[test]
fn native_fsevents_refreshes_and_keeps_selection() {
    let root = std::env::temp_dir().join(format!(
        "space-events-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("folder")).unwrap();
    let file = root.join("folder/original");
    std::fs::write(&file, vec![17; 700_000]).unwrap();
    let tree = space_core::scan_path(&root).wait().unwrap();
    let child = tree.find_path(&file).unwrap();
    let folder = tree.find_path(&root.join("folder")).unwrap();
    let mut app = SpaceApp::test_instance(tree);
    app.settings.watch_folder = true;
    app.show_largest = false;
    app.focus = folder;
    app.selected = Some(child);
    app.selected_set = [folder, child].into();
    app.review = vec![child];
    let ctx = egui::Context::default();
    app.poll_folder_watch(&ctx);
    assert!(app.watch.is_some(), "{}", app.status);
    let added = root.join("new");
    std::fs::write(&added, vec![0; 600_000]).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    loop {
        app.poll_bg(&ctx);
        app.poll_folder_watch(&ctx);
        if app.tree.as_ref().unwrap().find_path(&added).is_some() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{}", app.status);
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let tree = app.tree.as_ref().unwrap();
    assert_eq!(tree.fs_path(app.focus), root.join("folder"));
    assert_eq!(app.selected_set.len(), 2);
    assert_eq!(tree.fs_path(app.review[0]), file);
    app.settings.watch_folder = false;
    app.poll_folder_watch(&ctx);
    assert!(app.watch.is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn depth_bound_blocks_direct_and_queued_directory_delete_even_after_settings_change() {
    let mut tree = synthetic_tree();
    tree.max_depth = Some(1);
    let mut app = SpaceApp::test_instance(tree);
    app.settings.scan_depth = None;
    app.review.clear();
    app.selected = Some(NodeId(1));
    app.selected_set = [NodeId(1)].into();
    app.toggle_selected_in_basket();
    assert!(app.review.is_empty());
    assert!(app.selected_deletable_nodes().is_empty());
    app.request_delete_nodes(&[NodeId(1)], space_clean::DeleteMethod::Permanent);
    assert!(app.active_delete_items().is_empty());
    assert!(!app.busy);
}

#[test]
fn cancel_rejects_queued_folder_and_quick_clean_messages() {
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let folder = jobs::begin(&mut app.jobs.folder);
    let downloads = jobs::begin(&mut app.jobs.downloads);
    let junk = jobs::begin(&mut app.jobs.junk);
    app.busy = true;
    app.downloads.loading = true;
    app.junk.loading = true;
    app.bg_tx
        .send(BgMsg::CacheResult {
            stop: folder.clone(),
            path: "/ignored".into(),
            loaded: None,
        })
        .unwrap();
    app.bg_tx
        .send(BgMsg::RescanDone(
            folder.clone(),
            NodeId(0),
            Err("stale".into()),
        ))
        .unwrap();
    app.bg_tx
        .send(BgMsg::DownloadsDone(downloads.clone(), Vec::new()))
        .unwrap();
    app.bg_tx
        .send(BgMsg::JunkScanDone {
            gen: app.junk_scan_gen,
            result: Err("stale".into()),
        })
        .unwrap();
    assert!(app.stop_active_job());
    assert!(jobs::stopped(&folder) && !app.busy);
    assert!(!jobs::stopped(&downloads));
    assert!(app.stop_active_job());
    assert!(jobs::stopped(&downloads) && jobs::stopped(&junk));
    assert!(!app.junk.loading && !app.downloads.loading);
    app.busy = true;
    app.downloads.loading = true;
    app.poll_bg(&ctx);
    assert!(app.busy && app.downloads.loading && app.scan.is_none() && app.junk.error.is_none());
    assert_eq!(app.review, [NodeId(2)]);
}

#[test]
fn status_color_clears_after_success() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    step_ui(&ctx, &mut app, 1440., 820.);
    app.show_error("Failed".into());
    for expected in [crate::theme::DANGER(), crate::theme::MUTED()] {
        let out = ctx.run(Default::default(), |ctx| app.ui(ctx));
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==app.status && t.pos.y<crate::theme::metrics::APP_BAR_H && t.galley.job.sections[0].format.color==expected)));
        app.status = "Saved".into();
    }
}

#[test]
fn status_keeps_focus_name_and_last_operation() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.status = "Test status".into();
    for (id, expected) in [(NodeId(1), "alpha"), (NodeId(0), "root")] {
        app.navigate(id, true);
        step_ui(&ctx, &mut app, 1420., 840.);
        let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
        for msg in [expected, "Test status"] {
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==msg && t.pos.y<crate::theme::metrics::APP_BAR_H && s.clip_rect.contains(t.pos))),"missing {msg}");
        }
    }
}

#[test]
fn density_changes_actual_tree_row_positions() {
    use crate::settings::ContentDensity;
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.mode = Mode::Explore;
    app.choosing_target = false;
    app.expanded.clear();
    app.show_largest = false;
    app.clear_selection();
    for density in [
        ContentDensity::Compact,
        ContentDensity::Standard,
        ContentDensity::Spacious,
        ContentDensity::LargeText,
    ] {
        app.settings.density = density;
        app.settings.apply_text(&ctx);
        step_ui(&ctx, &mut app, 760., 620.);
        let out = ctx.run(egui::RawInput::default(), |ctx| app.ui(ctx));
        let pos = |text: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t)
                        if t.galley.text() == text && s.clip_rect.contains(t.pos) =>
                    {
                        Some(t.pos.y)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no {text} at {density:?}"))
        };
        assert!((pos("beta") - pos("alpha") - density.row_height()).abs() < 1.);
        if density == ContentDensity::LargeText {
            assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text()=="alpha" && t.galley.job.sections[0].format.font_id.size==17.)));
        }
    }
}

#[test]
fn ring_tail_is_not_redistributed_to_the_top_eighteen() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut tree = synthetic_tree();
    let file = tree.node(NodeId(2)).clone();
    tree.nodes.truncate(1);
    tree.nodes[0].children.clear();
    for i in 1..=20 {
        tree.nodes.push(Node {
            name: format!("entry-{i}"),
            allocated_size: 10,
            apparent_size: 10,
            parent: Some(tree.root),
            ..file.clone()
        });
        tree.nodes[0].children.push(NodeId(i));
    }
    tree.nodes[0].allocated_size = 200;
    tree.nodes[0].apparent_size = 200;
    let mut app = SpaceApp::test_instance(tree);
    app.clear_selection();
    app.review.clear();
    app.show_largest = false;
    step_ui(&egui::Context::default(), &mut app, 1400., 860.);
    let Some(GeomCache::Sunburst { hits, .. }) = &app.geom else {
        panic!("no rings");
    };
    assert_eq!(hits.len(), 19);
    let other = hits.iter().find(|h| h.id.is_none()).unwrap();
    assert!(((other.a1 - other.a0) / std::f32::consts::TAU - 0.10).abs() < 0.00001);
}

#[test]
fn dense_rings_bound_geometry_without_starving_top_level_siblings() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut tree = synthetic_tree();
    tree.nodes.truncate(1);
    tree.nodes[0].children.clear();
    fn branch(tree: &mut SpaceTree, parent: NodeId, n: usize, depth: usize) {
        for _ in 0..n {
            let id = NodeId(tree.nodes.len() as u32);
            let size = if depth == 1 { 600 } else { 100 };
            tree.nodes.push(Node {
                name: format!("node-{}", id.0),
                parent: Some(parent),
                is_dir: depth < 4,
                children: vec![],
                apparent_size: size,
                allocated_size: size,
                ..tree.nodes[0].clone()
            });
            tree.node_mut(parent).children.push(id);
            if depth < 4 {
                branch(tree, id, if depth == 1 { 6 } else { 1 }, depth + 1);
            }
        }
    }
    branch(&mut tree, NodeId(0), 10, 1);
    tree.nodes[0].allocated_size = 6000;
    let first = tree.children(tree.root).to_vec();
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(tree);
    app.clear_selection();
    app.review.clear();
    app.show_largest = false;
    app.settings.sunburst_rings = 4;
    step_ui(&ctx, &mut app, 2240., 1750.);
    let Some(GeomCache::Sunburst { hits, .. }) = &app.geom else {
        panic!("no rings");
    };
    assert_eq!(hits.len(), 160);
    for id in first {
        assert!(hits.iter().any(|h| h.id == Some(id)));
    }
    assert!(hits.iter().all(|h| h.a0 < h.a1 && h.outer > h.inner));
    app.settings.sunburst_rings = 2;
    step_ui(&ctx, &mut app, 2240., 1750.);
    assert!(matches!(&app.geom,Some(GeomCache::Sunburst{hits,..}) if hits.len()<=120));
}

#[test]
fn keyboard_can_reveal_the_last_item_beyond_the_old_sidebar_limit() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut tree = synthetic_tree();
    let file = tree.node(NodeId(2)).clone();
    for n in 0..2300 {
        let id = NodeId(tree.nodes.len() as u32);
        tree.nodes.push(Node {
            name: format!("row-{n:04}"),
            parent: Some(tree.root),
            allocated_size: 1,
            apparent_size: 1,
            ..file.clone()
        });
        tree.node_mut(tree.root).children.push(id);
    }
    let mut app = SpaceApp::test_instance(tree);
    app.clear_selection();
    app.expanded.clear();
    app.show_largest = false;
    let ctx = egui::Context::default();
    step_ui(&ctx, &mut app, 1380., 770.);
    assert_eq!(app.tree_rows.len(), 2302);
    send_key(&mut app, &ctx, Key::A, egui::Modifiers::COMMAND, false);
    assert_eq!(app.selected_set.len(), 2302);
    assert_eq!(app.selected_set.last(), app.tree_rows.last());
    assert_eq!(app.selected_deletable_nodes().len(), 2302);
    app.review.clear();
    app.filter.only_files = true;
    app.queue_filtered();
    assert_eq!(app.review.len(), 2300);
    assert_eq!(app.basket_len(), 2300);
    app.review.clear();
    app.reset_filters();
    let last = *app.tree_rows.last().unwrap();
    app.select_single(app.tree_rows[2300]);
    assert!(app.tree_keys(false, true, false, false, false));
    assert_eq!(app.selected, Some(last));
    for frame in 1..=4 {
        let out = ctx.run(
            egui::RawInput {
                time: Some(frame as f64),
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        );
        if out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="row-2299" && t.pos.x<400. && s.clip_rect.contains(t.pos))){return;}
    }
    panic!("last row not painted in contents");
}

#[test]
fn marquee_drag_selects_only_painted_leaves_and_escape_cancels() {
    let _guard = UI_GLOBALS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    app.view = ViewMode::Container;
    app.settings.treemap_depth = 3;
    app.clear_selection();
    let ctx = egui::Context::default();
    let frame = |app: &mut SpaceApp, events| {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440., 900.),
                )),
                events,
                ..Default::default()
            },
            |c| app.ui(c),
        );
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let Some(GeomCache::Treemap { tiles, .. }) = &app.geom else {
        panic!()
    };
    let rect = tiles
        .iter()
        .find(|t| t.0 == NodeId(3))
        .unwrap()
        .1
        .shrink(9.);
    let from = rect.right_bottom();
    let to = rect.left_top();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let drag = |app: &mut SpaceApp| {
        frame(
            app,
            vec![egui::Event::PointerMoved(from), button(from, true)],
        );
        frame(app, vec![egui::Event::PointerMoved(to)]);
        assert!(matches!(
            app.geom,
            Some(GeomCache::Treemap {
                marquee: Some(_),
                ..
            })
        ));
    };
    drag(&mut app);
    send_key(&mut app, &ctx, Key::Escape, Default::default(), false);
    frame(&mut app, vec![button(to, false)]);
    assert!(app.selected_set.is_empty());
    drag(&mut app);
    frame(&mut app, vec![button(to, false)]);
    assert_eq!(app.selected_set.as_slice(), &[NodeId(4), NodeId(5)]);
    frame(&mut app, vec![]);
    let Some(GeomCache::Treemap { tiles, .. }) = &app.geom else {
        panic!()
    };
    let child = tiles.iter().find(|t| t.0 == NodeId(4)).unwrap().1.center();
    frame(&mut app, click_at(child));
    assert_eq!(app.selected_set.as_slice(), &[NodeId(4)]);
    assert_eq!(app.review, [NodeId(2)]);
    assert_eq!(app.focus, NodeId(0));
}

#[test]
fn map_hover_reveals_a_row_once_without_changing_selection() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    app.select_single(NodeId(3));
    app.expanded.clear();
    step_ui(&ctx, &mut app, 1400., 850.);
    let Some(GeomCache::Sunburst { center, hits, .. }) = &app.geom else {
        panic!("missing rings");
    };
    let hit = hits.iter().find(|h| h.id == Some(NodeId(2))).unwrap();
    let pos =
        *center + egui::Vec2::angled((hit.a0 + hit.a1) * 0.5) * ((hit.inner + hit.outer) * 0.5);
    let _ = ctx.run(
        egui::RawInput {
            events: vec![egui::Event::PointerMoved(pos)],
            ..Default::default()
        },
        |ctx| app.ui(ctx),
    );
    assert_eq!(
        app.tree_scroll,
        Some(NodeId(2)),
        "hover={:?} expanded={:?} rows={:?} pos={pos:?}",
        app.hovered,
        app.expanded,
        app.tree_rows
    );
    assert!(app.expanded.contains(&NodeId(1)));
    step_ui(&ctx, &mut app, 1400., 850.);
    assert!(app.tree_rows.contains(&NodeId(2)));
    assert_eq!(app.tree_scroll, None);
    assert_eq!(app.selected, Some(NodeId(3)));
}

fn send_key(app: &mut SpaceApp, ctx: &egui::Context, key: Key, mods: egui::Modifiers, hold: bool) {
    let input = egui::RawInput {
        modifiers: mods,
        events: [true, false]
            .into_iter()
            .take(if hold { 1 } else { 2 })
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers: mods,
            })
            .collect(),
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| app.handle_keys(ctx));
}

fn label_center(frame: &egui::FullOutput, english: &str, screen: egui::Rect) -> egui::Pos2 {
    let label = i18n::t(english);
    for shape in &frame.shapes {
        if let egui::Shape::Text(text) = &shape.shape {
            if text.galley.text() == label {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                assert!(
                    screen
                        .intersect(shape.clip_rect)
                        .expand(1.)
                        .contains_rect(rect),
                    "{label}: {rect:?}, clip {:?}",
                    shape.clip_rect
                );
                return rect.center();
            }
        }
    }
    panic!("{label} not painted");
}
fn click_at(pos: egui::Pos2) -> Vec<egui::Event> {
    std::iter::once(egui::Event::PointerMoved(pos))
        .chain([true, false].map(|pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }))
        .collect()
}
#[test]
fn export_preferences_narrow_click_and_roundtrip_omit_private_state() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let ctx = egui::Context::default();
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.settings.pinned_roots = vec!["PRIVATE".into()];
        app.settings.recent_queries = Some(vec![("PRIVATE".into(), false)]);
        app.settings.exclude_names = vec!["PRIVATE".into()];
        app.settings.font_size = Some(18);
        app.settings.confirm_trash = false;
        app.settings.high_contrast = true;
        app.settings.language = Some(lang);
        app.settings.apply_preferences(&ctx);
        app.show_settings = true;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            )
        };
        frame(vec![]);
        frame(vec![]);
        let output = frame(vec![]);
        label_center(&output, "Import settings…", screen);
        label_center(&output, "Reset defaults…", screen);
        let export = label_center(&output, "Export settings…", screen);
        let hovered = frame(vec![egui::Event::PointerMoved(export)]);
        let button = label_center(&hovered, "Export settings…", screen);
        let clicked = frame(click_at(button));
        assert_eq!(
            button,
            label_center(&clicked, "Export settings…", screen),
            "{lang:?}"
        );
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("preferences.json");
        assert!(
            app.file_dialog.is_some(),
            "{lang:?} at {button:?}, initially {export:?}"
        );
        app.settings.font_size = None;
        app.choose_test_destination(&ctx, path.clone());
        assert!(app.last_exported_file.is_none());
        let json = std::fs::read_to_string(&path).unwrap();
        for key in [
            "PRIVATE",
            "pinned_roots",
            "confirm_trash",
            "history",
            "cookies",
            "exclude_",
            "recent_queries",
            "folder_history",
            "cross_mount",
        ] {
            assert!(!json.contains(key), "{key}");
        }
        app.settings.confirm_trash = true;
        app.preview_preferences(&path);
        assert!(app.pending_preferences.is_some());
        app.commit_preferences(&ctx, |_| Ok(())).unwrap();
        assert_eq!(app.settings.font_size, Some(18));
        assert!(app.settings.confirm_trash);
    }
}
#[test]
fn import_preferences_rejects_unsafe_fields_and_waits_for_confirmation() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("settings.json");
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_settings = true;
    app.settings.pinned_roots = vec!["private".into()];
    app.settings.recent_queries = Some(vec![("private".into(), false)]);
    app.settings.skip_hidden = true;
    app.settings.confirm_trash = true;
    let other = AppSettings {
        language: Some(Lang::Ru),
        font_size: Some(18),
        default_view: ViewMode::Container,
        high_contrast: true,
        ..Default::default()
    };
    let good = serde_json::to_value(preferences::Portable::from(&other)).unwrap();
    for (field, value) in [
        ("schema_version", serde_json::json!(9)),
        ("scan_browser_cookies", true.into()),
        ("confirm_trash", false.into()),
        ("font_size", 255.into()),
        ("cascade_depth", 0.into()),
        ("pinned_roots", serde_json::json!([])),
        ("cross_mount", true.into()),
        ("skin", "bad".into()),
    ] {
        let mut bad = good.clone();
        bad[field] = value;
        std::fs::write(&path, bad.to_string()).unwrap();
        app.preview_preferences(&path);
        assert!(
            app.pending_preferences.is_none() && app.error_notice.is_some(),
            "{field}"
        );
        app.error_notice = None;
    }
    for bad in [b"{".to_vec(), vec![b' '; 65537]] {
        std::fs::write(&path, bad).unwrap();
        app.preview_preferences(&path);
        assert!(app.pending_preferences.is_none() && app.error_notice.take().is_some());
    }
    std::fs::write(&path, good.to_string()).unwrap();
    app.request_file_dialog(FileAction::ImportSettings);
    app.choose_test_destination(&ctx, path.clone());
    assert!(app.pending_preferences.is_some() && app.settings.font_size.is_none());
    app.close_settings();
    assert!(app.pending_preferences.is_none() && app.settings.font_size.is_none());
    app.show_settings = true;
    app.preview_preferences(&path);
    std::fs::write(&path, "replaced").unwrap();
    app.commit_preferences(&ctx, |s| s.write_to(&temp.path().join("local.json")))
        .unwrap();
    assert!(theme::high_contrast() && i18n::get() == Lang::Ru && app.view == ViewMode::Container);
    assert_eq!(app.settings.font_size, Some(18));
    assert!(app.settings.skip_hidden && app.settings.confirm_trash);
    assert_eq!(app.settings.pinned_roots, vec![PathBuf::from("private")]);
    assert_eq!(app.settings.recent_queries.unwrap()[0].0, "private");
}
#[test]
fn reset_preferences_is_atomic_and_keeps_scan_and_personal_lists() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.settings.confirm_permanent_delete = false;
    app.settings.confirm_trash = false;
    app.settings.font_size = Some(18);
    app.settings.remember_folder = true;
    app.settings.watch_folder = true;
    app.settings.flags.scan_browser_cookies = true;
    app.settings.pinned_roots.push("/test".into());
    app.settings.exclude_names = vec!["private".into()];
    app.settings
        .filter_presets
        .push(("saved".into(), Default::default()));
    app.settings.recent_queries = Some(vec![("last".into(), false)]);
    app.settings.saved_filter = Some(Default::default());
    app.restore_filter();
    app.filter_draft = "active".to_owned();
    app.show_settings = true;
    app.pending_preferences = Some(PreferenceChange::Reset);
    app.close_settings();
    app.commit_preferences(&ctx, |_| panic!("cancelled"))
        .unwrap();
    assert_eq!(app.settings.font_size, Some(18));
    let file = tempfile::tempdir().unwrap();
    let path = file.path().join("prefs.json");
    app.show_settings = true;
    app.pending_preferences = Some(PreferenceChange::Reset);
    let ids = app.selected_set.clone();
    let review = app.review.clone();
    assert!(app
        .commit_preferences(&ctx, |s| s.write_to(file.path()))
        .is_err());
    assert!(app.show_settings && app.pending_preferences.is_some());
    assert_eq!(app.settings.font_size, Some(18));
    app.size_mode = SizeMode::Apparent;
    app.commit_preferences(&ctx, |s| s.write_to(&path)).unwrap();
    assert_eq!(app.size_mode, SizeMode::OnDisk);
    assert_eq!(app.view, ViewMode::Sunburst);
    assert!(app.tree.is_some() && review == app.review && ids == app.selected_set);
    assert!(app.filter_draft.is_empty() && app.searches.is_empty());
    assert!(!app.show_settings && app.pending_preferences.is_none());
    let saved: AppSettings = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert!(
        saved.confirm_permanent_delete && saved.confirm_trash && !saved.flags.scan_browser_cookies
    );
    assert!(
        saved.recent_queries.is_none()
            && saved.saved_filter.is_none()
            && !saved.remember_folder
            && !saved.watch_folder
    );
    assert_eq!(saved.pinned_roots, vec![PathBuf::from("/test")]);
    assert_eq!(saved.exclude_names, vec!["private"]);
    assert_eq!(saved.filter_presets[0].0, "saved");
    assert_eq!(saved.font_size, None);
}
#[test]
fn narrow_filter_menu_allows_size_preset_in_both_languages() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let ctx = egui::Context::default();
        let mut app = SpaceApp::test_instance(synthetic_tree());
        theme::apply(&ctx, app.settings.skin);
        app.show_largest = false;
        app.clear_selection();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            )
        };
        frame(vec![]);
        let button = label_center(&frame(vec![]), "Filter", screen);
        frame(click_at(button));
        let popup = frame(vec![]);
        label_center(&popup, "Reset filter", screen);
        let size = label_center(&popup, "Size range", screen);
        frame(vec![egui::Event::PointerMoved(size)]);
        frame(vec![]);
        let preset = label_center(&frame(vec![]), "1 GiB or more", screen);
        frame(click_at(preset));
        assert_eq!(app.filter.min_size, 1 << 30);
        assert_eq!(app.filter.max_size, None);
    }
}

#[test]
fn similar_extension_respects_filter_and_real_parent_and_ignores_empty_extensions() {
    let mut tree = synthetic_tree();
    tree.node_mut(NodeId(2)).name = "other.zip".into();
    tree.node_mut(NodeId(5)).name = "copy.ZIP".into();
    let mut app = SpaceApp::test_instance(tree);
    app.review.clear();
    app.filter.exclude = "copy".into();
    app.queue_same_extension(NodeId(4));
    assert_eq!(app.review, [NodeId(4)]);
    app.reset_filters();
    app.queue_same_extension(NodeId(5));
    assert_eq!(app.review, [NodeId(4), NodeId(5)]);
    app.review.clear();
    let tree = Arc::make_mut(app.tree.as_mut().unwrap());
    tree.node_mut(NodeId(4)).name = ".profile".into();
    tree.node_mut(NodeId(5)).name = "README".into();
    app.queue_same_extension(NodeId(4));
    app.queue_same_extension(NodeId(1));
    assert!(app.review.is_empty() && !app.confirm_delete);
}

#[test]
fn queue_filtered_is_scoped_idempotent_and_skips_navigation_folders() {
    let mut tree = synthetic_tree();
    tree.node_mut(NodeId(5)).name = "copy.ZIP".into();
    let mut app = SpaceApp::test_instance(tree);
    app.show_largest = false;
    app.review.clear();
    app.queue_filtered();
    assert!(app.review.is_empty());
    app.filter.exts.push("zip".into());
    app.queue_filtered();
    assert!(app.review.is_empty()); // both folders are only navigational
    app.focus = NodeId(3);
    app.queue_filtered();
    app.queue_filtered();
    assert_eq!(app.review, [NodeId(4), NodeId(5)]);
    app.focus = NodeId(0);
    app.reset_filters();
    app.filter_draft = "beta".into();
    app.filter_edited_at = Some(Instant::now());
    app.queue_filtered();
    assert_eq!(app.review, [NodeId(3)]); // replaces its descendants
    app.filter.use_regex = true;
    app.filter_draft = "(".into();
    app.filter_edited_at = Some(Instant::now());
    app.queue_filtered();
    assert_eq!(app.review, [NodeId(3)]);
    assert!(!app.confirm_delete);
    assert!(!app.busy);
    app.reset_filters();
    app.filter.only_dirs = true;
    app.cache_offline = true;
    app.queue_filtered();
    assert_eq!(app.review, [NodeId(3)]);
}

#[test]
fn review_batch_omits_protected_entries_and_covered_items_in_either_order() {
    let mut tree = synthetic_tree();
    tree.node_mut(NodeId(4)).permission_denied = true;
    tree.node_mut(NodeId(5)).synthetic = true;
    for ids in [[1, 2, 0, 4, 5, 99], [2, 1, 4, 0, 99, 5]] {
        let mut queue = vec![];
        assert_eq!(review::add_many(&tree, &mut queue, ids.map(NodeId)), 1);
        assert_eq!(queue, [NodeId(1)]);
        assert_eq!(review::add_many(&tree, &mut queue, [NodeId(2)]), 0);
        tree.max_depth = Some(1);
        queue.clear();
        assert_eq!(review::add_many(&tree, &mut queue, ids.map(NodeId)), 1);
        assert_eq!(queue, [NodeId(2)]);
        tree.max_depth = None;
    }
}

#[test]
fn select_all_observes_tree_expansion_filter_scope_and_input_focus() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    let ctx = egui::Context::default();
    let cmd = egui::Modifiers::COMMAND;
    send_key(&mut app, &ctx, Key::A, cmd, false);
    assert_eq!(
        app.selected_set.iter().copied().collect::<Vec<_>>(),
        [NodeId(1), NodeId(2), NodeId(3)]
    );
    assert_eq!(app.selected, Some(NodeId(1)));
    assert_eq!(app.selection_anchor, app.selected);
    let tree = app.tree.as_ref().unwrap();
    assert_eq!(
        crate::review::selection_bytes(tree, &app.selected_set, app.size_mode),
        tree.node(NodeId(1)).size(app.size_mode) + tree.node(NodeId(3)).size(app.size_mode)
    );
    app.filter_draft = "beta".into();
    app.filter_edited_at = Some(Instant::now());
    send_key(&mut app, &ctx, Key::A, cmd, false);
    assert_eq!(app.selected_set.as_slice(), &[NodeId(3)]);
    assert_eq!(app.review, [NodeId(2)]);
    app.reset_filters();
    app.show_settings = true;
    send_key(&mut app, &ctx, Key::A, cmd, false);
    assert_eq!(app.selected_set.as_slice(), &[NodeId(3)]);
    app.show_settings = false;
    ctx.memory_mut(|m| m.request_focus(ui::Pane::Search.id()));
    send_key(&mut app, &ctx, Key::A, cmd, false);
    assert_eq!(app.selected_set.as_slice(), &[NodeId(3)]);
    app.mode = Mode::Clean;
    send_key(&mut app, &ctx, Key::A, cmd, false);
    assert_eq!(app.selected_set.as_slice(), &[NodeId(3)]);
}

#[test]
fn size_presets_roundtrip_binary_units_and_guard_invalid_fields() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.filter.query = "a".into();
    for min in [100, 1024, 10240] {
        app.apply_size_range(min, None);
        assert!(!app.filter.matches("a", false, (min << 20) - 1));
        assert!(app.filter.matches("a", false, min << 20));
        assert!(!app.filter.matches("b", false, min << 20));
        assert_eq!(app.min_mb_draft, min.to_string());
    }
    app.apply_size_range(0, Some(10));
    assert!(app.filter.matches("a", false, 10 << 20));
    assert!(!app.filter.matches("a", false, (10 << 20) + 1));
    for bad in ["-1", "abc", "18446744073709551615", "11"] {
        app.min_mb_draft = bad.into();
        app.commit_size_fields();
        assert!(!app.filter.matches("a", false, 1 << 20));
    }
    app.apply_size_range(0, None);
    assert!(app.filter.matches("a", false, 0));
    assert_eq!(app.filter.query, "a");
}

#[test]
fn named_filters_persist_and_reject_silent_overwrites_or_bad_patterns() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.filter_draft = "^work".into();
    app.filter.use_regex = true;
    app.filter.exts.push("txt".into());
    app.filter.min_size = 5 << 20;
    app.preset_name = " Notes ".into();
    app.save_preset().unwrap();
    app.preset_name = "notes".into();
    assert!(app.save_preset().is_err());
    app.settings = serde_json::from_str(&serde_json::to_string(&app.settings).unwrap()).unwrap();
    app.reset_filters();
    app.use_preset(0);
    assert!(app.filter.matches("work.txt", false, 6 << 20));
    assert!(!app.filter.matches("work.txt", false, 4 << 20));
    assert_eq!(app.min_mb_draft, "5");
    app.preset_name = "invalid".into();
    app.filter_draft = "[".into();
    assert!(app.save_preset().is_err());
    assert_eq!(app.settings.filter_presets.len(), 1);
}

#[test]
fn query_history_is_capped_explicit_and_deduplicates_per_mode() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    for n in 0..24 {
        app.filter_draft = format!("sample{n}");
        app.record_search();
    }
    assert_eq!(app.searches.len(), 12);
    assert!(app.settings.recent_queries.is_none());
    app.settings.recent_queries = Some(vec![]);
    app.replay_search("sample20".into(), false);
    app.replay_search("sample20".into(), false);
    app.replay_search("sample20".into(), true);
    assert_eq!(app.searches.len(), 12);
    assert_eq!(app.searches.iter().filter(|e| e.0 == "sample20").count(), 2);
    assert!(app.filter.matches("SaMpLe20", false, 0));
    app.filter_draft = "[".into();
    app.record_search();
    assert_eq!(app.searches[0], ("sample20".to_owned(), true));
    app.searches.clear();
    app.restore_filter();
    assert_eq!(app.searches.len(), 12);
    app.clear_searches();
    app.restore_filter();
    assert!(app.searches.is_empty());
}

#[test]
fn remembered_filters_rebuild_runtime_matchers_and_restore_size_controls() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.filter.use_regex = true;
    app.filter.only_files = true;
    app.filter.exts = vec!["log".into(), "zip".into()];
    app.filter.min_size = 2 << 20;
    app.filter.max_size = Some(20 << 20);
    app.filter_draft = r"^test\.".into();
    app.filter_edited_at = Some(Instant::now());
    app.snapshot_filter();
    assert!(app.settings.saved_filter.is_none());
    app.settings.saved_filter = Some(Default::default());
    app.snapshot_filter();
    let json = serde_json::to_string(&app.settings).unwrap();
    assert!(!json.contains("compiled_regex"));
    app.reset_filters();
    app.settings = serde_json::from_str(&json).unwrap();
    app.restore_filter();
    assert_eq!(app.filter_draft, r"^test\.");
    assert_eq!(app.min_mb_draft, "2");
    assert_eq!(app.max_mb_draft, "20");
    assert!(app.filter.matches("TEST.LOG", false, 3 << 20));
    assert!(!app.filter.matches("TEST.LOG", true, 3 << 20));
    assert!(!app.filter.matches("TEST.bin", false, 3 << 20));
    let mut bad = app.filter.clone();
    bad.query = "[".into();
    app.activate_filter(bad);
    assert!(app.filter.regex_invalid);
    assert!(!app.filter.matches("TEST.LOG", false, 3 << 20));
    app.reset_filters();
    app.snapshot_filter();
    assert!(!app.settings.saved_filter.unwrap().is_active());
}

#[test]
fn previous_match_starts_at_last_and_keeps_modals_isolated() {
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    app.filter.only_dirs = true;
    app.clear_selection();
    let keys = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    app.show_settings = true;
    send_key(&mut app, &ctx, Key::G, keys, false);
    assert!(app.selected.is_none());
    app.show_settings = false;
    for id in [3, 1, 3] {
        send_key(&mut app, &ctx, Key::G, keys, false);
        assert_eq!(app.selected, Some(NodeId(id)));
        assert_eq!(app.tree_scroll, app.selected);
    }
    send_key(&mut app, &ctx, Key::G, egui::Modifiers::COMMAND, false);
    assert_eq!(app.selected, Some(NodeId(1)));
}

#[test]
fn next_match_uses_pending_query_and_wraps_without_stale_rows() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    let ctx = egui::Context::default();
    app.filter_draft = "A".into();
    app.filter_edited_at = Some(Instant::now());
    app.tree_rows = std::rc::Rc::new(vec![NodeId(5)]);
    for id in [1, 3, 1] {
        send_key(&mut app, &ctx, Key::G, egui::Modifiers::COMMAND, false);
        assert_eq!(app.selected, Some(NodeId(id)));
        assert_eq!(app.tree_scroll, app.selected);
        assert_eq!(app.selected_set.as_slice(), &[NodeId(id)]);
    }
    app.filter_draft = "unknown-file".into();
    app.filter_edited_at = Some(Instant::now());
    send_key(&mut app, &ctx, Key::G, egui::Modifiers::COMMAND, false);
    assert_eq!(app.tree_scroll, None);
    assert_eq!(app.selected, Some(NodeId(1)));
    assert_eq!(app.review, [NodeId(2)]);
}

#[test]
fn json_export_freezes_the_chosen_tree_and_writes_after_confirmation() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    let root = std::env::temp_dir().join(format!("space-app-export-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    for (full, gzip) in [(true, true), (true, false), (false, true), (false, false)] {
        let file = root.join(format!("{full}-{gzip}"));
        app.focus = NodeId(1);
        app.export_json(full, gzip);
        assert!(app.json_writer.is_none() && !file.exists());
        let tree = app.tree.take().unwrap();
        app.focus = NodeId(0);
        app.choose_test_destination(&ctx, file.clone());
        assert!(app.json_writer.is_some());
        app.finish_json_export();
        let result = std::fs::read(&file).unwrap();
        if gzip {
            assert!(result.starts_with(&[31, 139, 8]));
        } else {
            let data: serde_json::Value = serde_json::from_slice(&result).unwrap();
            assert_eq!(data["schema_version"], 1);
            assert_eq!(data["report_kind"], if full { "tree" } else { "summary" });
            if full {
                assert_eq!(data["nodes"].as_array().unwrap().len(), tree.nodes.len());
            } else {
                assert_eq!(data["children"][0]["name"], "big.bin");
            }
        }
        app.tree = Some(tree);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn email_body_emits_copy_only() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.focus = NodeId(1);
    let out =
        egui::Context::default().run(egui::RawInput::default(), |ctx| app.copy_email_body(ctx));
    assert!(
        matches!(&out.platform_output.commands[..],[egui::OutputCommand::CopyText(copy)] if copy.contains("8 KiB") && !copy.contains("alpha") && !copy.contains("big.bin"))
    );
    assert!(app.file_dialog.is_none());
}

#[test]
fn html_report_dialog_uses_focus() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.focus = NodeId(1);
    app.export_html();
    let (name, bytes) = app.file_dialog.as_ref().unwrap().pending_export().unwrap();
    assert_eq!(name, "storage-report.html");
    let report = std::str::from_utf8(bytes).unwrap();
    assert!(report.contains("big.bin") && !report.contains("old.zip"));
}

#[test]
fn graphics_restart_stops_queued_items_and_waits_for_outcome_before_close() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    let token = jobs::begin(&mut app.jobs.delete);
    app.busy = true;
    app.delete_progress = Some(Default::default());
    let review = app.review.clone();
    let frame = |app: &mut SpaceApp| {
        ctx.run(Default::default(), |ctx| app.stop_for_graphics_restart(ctx))
            .viewport_output
            .remove(&egui::ViewportId::ROOT)
            .unwrap()
            .commands
    };
    let commands = frame(&mut app);
    assert!(jobs::stopped(&token));
    assert!(commands
        .iter()
        .any(|c| matches!(c, egui::ViewportCommand::CancelClose)));
    assert!(!commands
        .iter()
        .any(|c| matches!(c, egui::ViewportCommand::Close)));
    app.bg_tx
        .send(BgMsg::DeleteDone(Err(vec!["interrupted".into()])))
        .unwrap();
    let commands = frame(&mut app);
    assert!(commands
        .iter()
        .any(|c| matches!(c, egui::ViewportCommand::Close)));
    assert!(!app.busy && app.jobs.delete.is_none() && app.delete_progress.is_none());
    assert_eq!(app.review, review);
}

#[test]
fn shortcut_editor_narrow_capture_validates_and_persists_only_after_save() {
    use egui::Modifiers as M;
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        skin: theme::skin(),
        high_contrast: theme::high_contrast(),
    };
    for lang in [Lang::En, Lang::Ru] {
        let mut app = SpaceApp::test_instance(synthetic_tree());
        let ctx = egui::Context::default();
        app.settings.language = Some(lang);
        app.settings.apply_preferences(&ctx);
        app.show_settings = true;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
        let frame = |app: &mut SpaceApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            )
        };
        let click = |app: &mut SpaceApp, label: &str| {
            frame(app, vec![]);
            frame(app, vec![]);
            let pos = label_center(&frame(app, vec![]), label, screen);
            frame(app, click_at(pos));
        };
        click(&mut app, "Edit shortcuts…");
        assert!(app.shortcut_editor.is_some());
        click(&mut app, "F5");
        send_key(&mut app, &ctx, Key::Backspace, M::COMMAND | M::ALT, false);
        assert!(app.show_settings && !app.confirm_delete && !app.busy);
        frame(&mut app, vec![]);
        label_center(
            &frame(&mut app, vec![]),
            "That shortcut is reserved. Choose another.",
            screen,
        );
        send_key(&mut app, &ctx, Key::R, M::COMMAND, false);
        label_center(
            &frame(&mut app, vec![]),
            "Another action uses this shortcut.",
            screen,
        );
        send_key(&mut app, &ctx, Key::Escape, M::NONE, false);
        assert!(app.shortcut_editor.is_some());
        click(&mut app, "F5");
        send_key(&mut app, &ctx, Key::F8, M::NONE, false);
        assert_eq!(app.settings.bindings.label(Shortcut::RefreshVolumes), "F5");
        assert!(app
            .commit_shortcuts(|_| Err(std::io::Error::other("disk full")))
            .is_err());
        assert_eq!(app.settings.bindings.label(Shortcut::RefreshVolumes), "F5");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        app.commit_shortcuts(|s| s.write_to(&path)).unwrap();
        let mut saved: AppSettings =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        saved.clamp();
        assert_eq!(saved.bindings.label(Shortcut::RefreshVolumes), "F8");
        assert_eq!(app.settings.bindings, saved.bindings);
        click(&mut app, "Edit shortcuts…");
        click(&mut app, "Restore shortcuts");
        label_center(&frame(&mut app, vec![]), "F5", screen);
        send_key(&mut app, &ctx, Key::Escape, M::NONE, false);
        assert!(app.shortcut_editor.is_none() && app.show_settings);
        app.close_settings();
        for (key, action) in [(Key::F5, None), (Key::F8, Some(Shortcut::RefreshVolumes))] {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers: M::NONE,
                }],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                assert_eq!(app.settings.bindings.pressed(ctx), action)
            });
        }
        app.show_shortcuts = true;
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        label_center(&frame(&mut app, vec![]), "F8", screen);
    }
}

#[test]
fn volume_timeout_stops_spinner_bounds_workers_and_ignores_late_results() {
    use std::time::Duration;
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    app.volumes = vec![VolumeInfo {
        mount: "/tmp/space-smoke-fixture".into(),
        name: "original".into(),
        total: 999,
        available: 1,
        external: true,
        offline: false,
        network: false,
        apfs_consumed: None,
        snapshot_count: 0,
    }];
    let (gate, rx) = crossbeam_channel::bounded(1);
    app.start_volume_refresh(Duration::from_millis(20), move |_| {
        rx.recv().unwrap();
        Vec::new()
    });
    assert!(app.volumes_loading);
    let started = Instant::now();
    while app.volumes_loading {
        app.poll_bg(&ctx);
        assert!(started.elapsed() < Duration::from_secs(2));
        std::thread::yield_now();
    }
    assert!(app.error_notice.is_some() && app.volume_deadline.is_some());
    let (extra, started_rx) = crossbeam_channel::unbounded();
    for _ in 0..50 {
        let extra = extra.clone();
        app.start_volume_refresh(Duration::from_secs(1), move |_| {
            extra.send(()).unwrap();
            Vec::new()
        });
    }
    drop(extra);
    assert!(started_rx.recv().is_err());
    assert!(!app.volumes_loading && app.volume_deadline.is_some());
    gate.send(()).unwrap();
    let finish = |app: &mut SpaceApp| {
        let start = Instant::now();
        while app.volume_deadline.is_some() {
            app.poll_bg(&ctx);
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
    };
    finish(&mut app);
    assert_eq!(app.volumes[0].name, "original");
    assert!(!app.volumes[0].offline && !app.cache_offline);
    let mut live = app.volumes.clone();
    live[0].name = "updated".into();
    app.start_volume_refresh(Duration::from_secs(3), move |_| live);
    finish(&mut app);
    assert!(!app.volumes_loading && app.error_notice.is_none());
    assert_eq!(app.volumes[0].name, "updated");
}

#[test]
fn refresh_volume_shortcut_ignores_modifiers_and_modals() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    send_key(&mut app, &ctx, Key::F5, egui::Modifiers::COMMAND, false);
    assert!(!app.volumes_loading);
    app.show_goto = true;
    send_key(&mut app, &ctx, Key::F5, egui::Modifiers::NONE, false);
    assert!(!app.volumes_loading);
    app.show_goto = false;
    app.volumes_loading = true;
    send_key(&mut app, &ctx, Key::F5, egui::Modifiers::NONE, false);
    assert!(app.volumes_loading && !app.busy && app.scan.is_none());
}

#[test]
#[ignore = "queries mounted drives using platform utilities"]
fn real_refresh_volume_shortcut_loads_disks() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    app.choosing_target = true;
    send_key(&mut app, &ctx, Key::F5, egui::Modifiers::NONE, false);
    assert!(app.volumes_loading);
    let start = Instant::now();
    while app.volumes_loading && start.elapsed() < std::time::Duration::from_secs(30) {
        app.poll_bg(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!app.volumes_loading);
    assert!(app
        .volumes
        .iter()
        .any(|v| v.is_boot() && v.total > 0 && !v.offline));
    assert!(!app.busy && app.scan.is_none() && app.choosing_target);
}

#[test]
fn reveal_shortcut_targets_selection_or_real_parent_and_ignores_modal() {
    let mut tree = synthetic_tree();
    tree.nodes[5].synthetic = true;
    let mut app = SpaceApp::test_instance(tree);
    app.selected = Some(NodeId(2));
    assert!(app.reveal_target().unwrap().ends_with("alpha/big.bin"));
    app.selected = Some(NodeId(5));
    assert!(app.reveal_target().unwrap().ends_with("beta"));
    app.selected = None;
    assert_eq!(
        app.reveal_target().unwrap(),
        app.tree.as_ref().unwrap().root_fs_path()
    );
    app.show_settings = true;
    let ctx = egui::Context::default();
    send_key(
        &mut app,
        &ctx,
        Key::R,
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        false,
    );
    assert!(app.scan.is_none() && !app.busy);
}

#[test]
fn undo_navigation_keeps_text_editing_and_basket_intact() {
    let ctx = egui::Context::default();
    let cmd = egui::Modifiers::COMMAND;
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    app.navigate(NodeId(1), true);
    let input = egui::Id::new("editing");
    ctx.memory_mut(|m| m.request_focus(input));
    send_key(&mut app, &ctx, Key::Z, cmd, false);
    assert_eq!(app.focus, NodeId(1));
    ctx.memory_mut(|m| m.surrender_focus(input));
    app.show_settings = true;
    send_key(&mut app, &ctx, Key::Z, cmd, false);
    app.show_settings = false;
    send_key(&mut app, &ctx, Key::Z, cmd | egui::Modifiers::ALT, false);
    assert_eq!(app.focus, NodeId(1));
    send_key(&mut app, &ctx, Key::Z, cmd, false);
    assert_eq!(app.focus, NodeId(0));
    assert_eq!(app.history_fwd, [NodeId(1)]);
    assert_eq!(app.review, [NodeId(2)]);
    send_key(&mut app, &ctx, Key::ArrowRight, cmd, false);
    assert_eq!(app.focus, NodeId(1));
}

#[test]
fn command_open_bracket_navigates_once_outside_modals() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    let ctx = egui::Context::default();
    let cmd = egui::Modifiers::COMMAND;
    app.navigate(NodeId(1), true);
    app.show_settings = true;
    send_key(&mut app, &ctx, Key::OpenBracket, cmd, false);
    app.show_settings = false;
    send_key(
        &mut app,
        &ctx,
        Key::OpenBracket,
        cmd | egui::Modifiers::SHIFT,
        false,
    );
    assert_eq!(app.focus, NodeId(1));
    // egui derives repeat from the key-down set, even across modal changes.
    app.show_settings = true;
    send_key(&mut app, &ctx, Key::OpenBracket, cmd, true);
    app.show_settings = false;
    send_key(&mut app, &ctx, Key::OpenBracket, cmd, false);
    assert_eq!(app.focus, NodeId(1));
    send_key(&mut app, &ctx, Key::OpenBracket, cmd, false);
    assert_eq!(app.focus, NodeId(0));
    assert_eq!(app.history_fwd, vec![NodeId(1)]);
    send_key(&mut app, &ctx, Key::OpenBracket, cmd, false);
    assert_eq!(app.history_fwd.len(), 1);
}

#[test]
fn close_bracket_respects_forward_history_and_discards_replaced_branch() {
    let ctx = egui::Context::default();
    let cmd = egui::Modifiers::COMMAND;
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    app.navigate(NodeId(1), true);
    send_key(&mut app, &ctx, Key::OpenBracket, cmd, false);
    app.show_settings = true;
    send_key(&mut app, &ctx, Key::CloseBracket, cmd, false);
    app.show_settings = false;
    send_key(
        &mut app,
        &ctx,
        Key::CloseBracket,
        cmd | egui::Modifiers::ALT,
        false,
    );
    assert_eq!(app.focus, NodeId(0));
    send_key(&mut app, &ctx, Key::CloseBracket, cmd, false);
    assert_eq!(app.focus, NodeId(1));
    assert_eq!(app.history_back, vec![NodeId(0)]);
    send_key(&mut app, &ctx, Key::ArrowLeft, cmd, false);
    app.navigate(NodeId(3), true);
    send_key(&mut app, &ctx, Key::CloseBracket, cmd, false);
    assert!(app.history_fwd.is_empty());
    assert_eq!(app.focus, NodeId(3));
}

#[test]
fn option_arrows_follow_painted_rings_instead_of_tree_rows() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.view = ViewMode::Sunburst;
    app.mode = Mode::Explore;
    app.choosing_target = false;
    app.clear_selection();
    step_ui(&ctx, &mut app, 1400., 850.);
    let mods = egui::Modifiers::ALT;
    for (key, id) in [
        (Key::ArrowRight, 1),
        (Key::ArrowRight, 3),
        (Key::ArrowRight, 1),
        (Key::ArrowDown, 2),
        (Key::ArrowUp, 1),
        (Key::ArrowLeft, 3),
    ] {
        let input = egui::RawInput {
            modifiers: mods,
            events: [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: mods,
                })
                .collect(),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.handle_keys(ctx));
        assert_eq!(app.selected, Some(NodeId(id)), "{key:?}");
        assert_eq!(app.focus, NodeId(0));
    }
}

#[test]
fn clicking_current_band_keeps_folder_contents_visible() {
    let _ui = crate::app::UI_GLOBALS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    theme::apply(&ctx, app.settings.skin);
    app.show_largest = false;
    app.view = ViewMode::Cascade;
    let root = app.focus;
    let size = egui::vec2(1400.0, 900.0);
    for _ in 0..2 {
        step_ui(&ctx, &mut app, size.x, size.y);
    }
    let Some(crate::views::GeomCache::Cascade { bands, .. }) = app.geom.as_ref() else {
        panic!("expected the Bands map");
    };
    let top = bands.first().expect("current folder band");
    assert_eq!(top.id, root);
    let pos = top.rect.center();
    for pressed in [true, false] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                    pressed,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.ui(ctx));
    }
    assert_eq!(app.selected, Some(root));
    // The contents pane processes the new selection on its next frame.
    step_ui(&ctx, &mut app, size.x, size.y);
    assert_eq!(app.focus, root);
    assert_eq!(app.selected, Some(root));
    assert!(app.tree_rows.contains(&NodeId(1)));

    // A deeper selection still opens its ancestors. Moving focus down
    // and selecting that folder again must also be safe.
    app.expanded.clear();
    app.selected = Some(NodeId(2));
    step_ui(&ctx, &mut app, size.x, size.y);
    assert!(app.expanded.contains(&NodeId(1)));
    assert!(app.tree_rows.contains(&NodeId(2)));
    app.focus = NodeId(1);
    app.selected = Some(app.focus);
    step_ui(&ctx, &mut app, size.x, size.y);
    assert_eq!(app.tree_rows.as_slice(), [NodeId(2)]);
}

#[test]
fn fullscreen_tracks_native_viewport_not_a_stale_flag() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctrl_cmd = egui::Modifiers {
        ctrl: true,
        command: true,
        mac_cmd: true,
        ..Default::default()
    };
    for (key, modifiers) in [
        (egui::Key::F11, egui::Modifiers::NONE),
        (egui::Key::F, ctrl_cmd),
    ] {
        for (active, repeat) in [(false, false), (true, false), (false, true)] {
            let ctx = egui::Context::default();
            let mut input = egui::RawInput {
                modifiers,
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat,
                    modifiers,
                }],
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .fullscreen = Some(active);
            // egui derives repeat from the previous frame's key-down set.
            if repeat {
                let _ = ctx.run(input.clone(), |ctx| app.handle_keys(ctx));
            }
            let out = ctx.run(input, |ctx| app.handle_keys(ctx));
            assert!(!app.focus_filter);
            let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
            assert_eq!(
                commands
                    .iter()
                    .filter(
                        |c| matches!(c,egui::ViewportCommand::Fullscreen(value) if *value!=active)
                    )
                    .count(),
                usize::from(!repeat)
            );
        }
    }
}

#[test]
fn transient_viewport_changes_do_not_overwrite_window_size() {
    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let normal = [app.settings.window_width, app.settings.window_height];
    for kind in 0..4 {
        let mut input = egui::RawInput::default();
        let v = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        v.minimized = Some(kind == 0);
        v.maximized = Some(kind == 1);
        v.fullscreen = Some(kind == 2);
        v.inner_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            if kind == 3 {
                egui::Vec2::ZERO
            } else {
                egui::vec2(1890., 1120.)
            },
        ));
        let _ = ctx.run(input, |ctx| app.persist_settings_from_viewport(ctx));
        assert_eq!(
            [app.settings.window_width, app.settings.window_height],
            normal
        );
    }
}

#[test]
fn review_viewport_preserves_interactive_dimensions() {
    let mut app = SpaceApp::test_instance(synthetic_tree());
    let ctx = egui::Context::default();
    let mut input = egui::RawInput::default();
    let size = egui::vec2(760., 560.);
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .inner_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
    let initial = [app.settings.window_width, app.settings.window_height];
    let _ = ctx.run(input, |ctx| {
        app.review_path = Some("review.png".into());
        app.persist_settings_from_viewport(ctx);
        assert_eq!(
            [app.settings.window_width, app.settings.window_height],
            initial
        );
        app.review_path = None;
        app.persist_settings_from_viewport(ctx);
        assert_eq!(
            [app.settings.window_width, app.settings.window_height],
            [size.x, size.y]
        );
    });
}

#[test]
fn headless_ui_renders_all_views_modes_dialogs_and_locales() {
    let _ui = crate::app::UI_GLOBALS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };

    i18n::set(Lang::En);
    theme::set_high_contrast(false);

    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    theme::apply(&ctx, app.settings.skin);

    // Wide layout across all 4 visualization modes.
    for mode in ViewMode::ALL {
        app.view = mode;
        step_ui(&ctx, &mut app, 1280.0, 800.0);
    }

    // All Insights tabs in Wide layout.
    app.show_largest = true;
    for tab in InsightTab::ALL {
        app.insight_tab = tab;
        step_ui(&ctx, &mut app, 1280.0, 800.0);
    }

    // Multi-selection + confirm delete modal (Trash and Permanent).
    app.selected_set = [NodeId(1), NodeId(3)].into();
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    app.request_trash();
    assert!(app.confirm_delete && !app.active_delete_items().is_empty());
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    app.delete_method = space_clean::DeleteMethod::Permanent;
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    app.delete_method = space_clean::DeleteMethod::Trash;
    app.confirm_delete = false;

    // Medium and Narrow layouts (both list and map panes).
    step_ui(&ctx, &mut app, 1000.0, 800.0);
    app.compact_map = false;
    step_ui(&ctx, &mut app, 700.0, 800.0);
    app.compact_map = true;
    step_ui(&ctx, &mut app, 700.0, 800.0);
    app.compact_map = false;

    // Modal dialogs + disk chooser.
    app.show_settings = true;
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    app.show_settings = false;

    app.show_about = true;
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    app.show_about = false;

    app.show_shortcuts = true;
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    app.show_shortcuts = false;

    app.show_goto = true;
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    app.show_goto = false;

    app.choosing_target = true;
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    app.choosing_target = false;

    // Clean mode in Wide & Narrow.
    app.mode = Mode::Clean;
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    step_ui(&ctx, &mut app, 700.0, 800.0);

    // Russian locale + high contrast + Light skin.
    i18n::set(Lang::Ru);
    theme::set_high_contrast(true);
    theme::set_skin(&ctx, Skin::Columns);
    step_ui(&ctx, &mut app, 1280.0, 800.0);
    app.mode = Mode::Explore;
    step_ui(&ctx, &mut app, 700.0, 800.0);
}

#[test]
fn report_only_card_opens_the_manual_rules_section_without_empty_state() {
    let _ui = crate::app::UI_GLOBALS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    i18n::set(Lang::En);
    theme::set_high_contrast(false);

    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    theme::apply(&ctx, app.settings.skin);
    app.mode = Mode::Clean;
    app.junk.set_report(space_clean::ScanReport {
        total_bytes: 4_096,
        findings: vec![space_clean::Finding {
            rule_id: "listed-only".into(),
            category: "cache".into(),
            risk: "report-only".into(),
            path: "/tmp/space-smoke-fixture/listed".into(),
            bytes: 4_096,
            is_dir: true,
            report_only: true,
            root: None,
            min_age_days: 0,
            modified_unix: None,
        }],
        rules_matched: 1,
        rules_scanned: 1,
        skipped_roots: Vec::new(),
    });
    // Keep the click from pulling the full on-disk catalog into a unit test.
    app.rule_mgr_loading = true;

    let mut frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.ui(ctx))
    };

    let painted = frame(Vec::new());
    let texts: Vec<&egui::epaint::TextShape> = painted
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text),
            _ => None,
        })
        .collect();
    assert!(
        texts.iter().any(|t| t.galley.text() == "ONLY SHOWN"),
        "list-only findings must be advertised on the Clean page"
    );
    assert!(
        !texts
            .iter()
            .any(|t| t.galley.text() == "Nothing to clean right now."),
        "list-only findings are not an empty Clean page"
    );
    let button = texts
        .iter()
        .find(|t| t.galley.text() == "Review in Rules")
        .expect("review button painted");
    let pos = button.pos + button.galley.size() / 2.0;

    frame(vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    frame(vec![egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);

    assert!(app.rules.open, "the Rules window must open");
    assert_eq!(
        app.rules.section,
        crate::rules_panel::Section::Manual,
        "Automatic hides report-only rules, so the button must land on Manual"
    );
    assert!(app.rules.category.is_none());
}

#[test]
fn basket_bar_actions_are_not_clipped_at_any_window_width() {
    let _ui = crate::app::UI_GLOBALS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _guard = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    theme::set_high_contrast(false);

    let ctx = egui::Context::default();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    theme::apply(&ctx, app.settings.skin);
    app.mode = Mode::Explore;
    app.review = vec![NodeId(1), NodeId(2)];
    assert!(app.basket_len() > 0, "fixture must fill the basket");

    use crate::settings::ContentDensity;
    for (density, font) in [
        (ContentDensity::Standard, None),
        (ContentDensity::LargeText, None),
        (ContentDensity::Compact, Some(18)),
        (ContentDensity::Spacious, Some(18)),
    ] {
        app.settings.density = density;
        app.settings.font_size = font;
        app.settings.apply_text(&ctx);
        for lang in [Lang::En, Lang::Ru] {
            i18n::set(lang);
            for (width, height) in [640.0_f32, 700.0, 860.0, 900.0, 1180.0, 1280.0]
                .map(|w| (w, 800.))
                .into_iter()
                .chain([(640., 480.), (700., 480.)])
            {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, height),
                    )),
                    ..Default::default()
                };
                let output = ctx.run(input, |ctx| app.ui(ctx));
                for key in ["Move to Trash…", "Delete permanently…", "Clear selection"] {
                    let want = i18n::t(key);
                    let found = output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) => Some((text, shape.clip_rect)),
                            _ => None,
                        })
                        .find(|(text, _)| text.galley.text().replace('\n', "") == want);
                    let (text, clip) = found.unwrap_or_else(|| {
                        panic!("{key} not painted at width {width} in {lang:?}")
                    });
                    let galley = text.galley.rect.translate(text.pos.to_vec2());
                    assert!(
                    galley.left() >= clip.left() - 0.5 && galley.right() <= clip.right() + 0.5 && galley.bottom()<=height+0.5 && galley.top()>=0.,
                    "{key} is clipped at width {width} in {lang:?}: text {galley:?} vs clip {clip:?}"
                );
                }
            }
        }
    }
}

#[test]
fn roadmap_done_checks() {
    let plan = include_str!("../../../../docs/PLAN.md");
    assert!(
        plan.contains("**200 / 200 DONE** (0 remaining)"),
        "docs/PLAN.md must record 200 / 200 DONE (0 remaining)"
    );
    let section2_rows: Vec<&str> = plan
        .lines()
        .filter(|line| line.starts_with("| `F"))
        .collect();
    assert_eq!(
        section2_rows.len(),
        200,
        "expected 200 P0 feature rows in Section 2.2"
    );
    let done_rows = section2_rows
        .iter()
        .filter(|line| line.contains("| DONE |"))
        .count();
    let todo_rows = section2_rows
        .iter()
        .filter(|line| line.contains("| TODO |"))
        .count();
    assert_eq!(done_rows, 200, "all 200 Section 2.2 rows must be DONE");
    assert_eq!(todo_rows, 0, "no Section 2.2 row may remain TODO");
    assert!(
        !plan
            .lines()
            .any(|line| line.contains("[P0 ·") && line.contains("TODO]")),
        "no [P0 · W* · TODO] checklist items may remain in Section 3"
    );
    assert!(
        plan.contains("- `F1090` [P1 · DONE] roadmap DONE checks"),
        "F1090 must be marked [P1 · DONE]"
    );
}

#[test]
fn cleanup_updates_live_totals_without_reannouncing_unrelated_scans() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut tree = synthetic_tree();
        tree.skipped_errors = 1;
        let path = tree.fs_path(NodeId(2));
        let mut app = SpaceApp::test_instance(tree);
        app.show_largest = false;
        app.volumes_loading = true;
        app.volume_deadline = Some(Instant::now() + std::time::Duration::from_secs(60));
        app.bg_tx
            .send(BgMsg::CacheResult {
                stop: Default::default(),
                path: app.tree.as_ref().unwrap().root_fs_path(),
                loaded: Some((app.tree.clone().unwrap(), false, false)),
            })
            .unwrap();
        app.bg_tx
            .send(BgMsg::JunkScanDone {
                gen: app.junk_scan_gen,
                result: Ok(space_clean::ScanReport {
                    findings: vec![space_clean::Finding {
                        rule_id: "cache.fixture".into(),
                        category: "cache".into(),
                        risk: "low".into(),
                        path: path.clone(),
                        bytes: 8192,
                        is_dir: false,
                        report_only: false,
                        root: path.parent().map(PathBuf::from),
                        min_age_days: 0,
                        modified_unix: None,
                    }],
                    total_bytes: 8192,
                    rules_matched: 1,
                    rules_scanned: 1,
                    skipped_roots: vec!["denied".into()],
                }),
            })
            .unwrap();
        app.poll_bg(&ctx);
        let before = live_messages(&ctx, &mut app);
        let skipped = crate::tr!(" · {} skipped", 1);
        let summaries: Vec<_> = before
            .iter()
            .filter(|(_, v)| v.ends_with(&skipped))
            .collect();
        assert_eq!(summaries.len(), 2);
        let remove = |app: &mut SpaceApp, path: PathBuf| {
            let outcome = TrashOutcome {
                already_gone: 0,
                #[cfg(target_os = "macos")]
                receipts: vec![],
                deleted_paths: vec![path],
                processed_bytes: 8192,
                freed_bytes: 0,
                method: space_clean::DeleteMethod::Trash,
                errors: vec![],
            };
            let summary = outcome.summary();
            app.bg_tx.send(BgMsg::DeleteDone(Ok(outcome))).unwrap();
            app.poll_bg(&ctx);
            assert_eq!(app.status, summary);
        };
        remove(&mut app, path.with_file_name("outside"));
        assert_eq!(before, live_messages(&ctx, &mut app));
        remove(&mut app, path);
        let after = live_messages(&ctx, &mut app);
        assert_eq!(app.tree.as_ref().unwrap().item_count, 5);
        assert_eq!(app.junk.report().unwrap().findings.len(), 0);
        for old in summaries {
            assert!(!after.contains(old), "stale live message: {}", old.1);
            assert!(after
                .iter()
                .any(|(id, value)| *id == old.0 && value.ends_with(&skipped)));
        }
        let cached = crate::tr!("Loaded cache · {} items · {}", 5, i18n::bytes(4096));
        let clean = crate::tr!(
            "Junk · {} · {}",
            i18n::bytes(0),
            crate::widgets::count_noun(0, "item")
        );
        for summary in [cached, clean] {
            assert!(after.iter().any(|(_, v)| v.contains(&summary)), "{after:?}");
        }
        assert_eq!(after, live_messages(&ctx, &mut app));
    }
}

#[test]
fn quick_clean_only_paints_capacity_for_the_home_mount() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    let (home, _) = crate::downloads::user_folders().unwrap();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(760., 560.));
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.mode = Mode::Clean;
        app.volumes_loading = true;
        let other = VolumeInfo {
            name: "Unrelated disk".into(),
            mount: home.join("unrelated"),
            network: false,
            external: true,
            total: 900 << 20,
            available: 600 << 20,
            apfs_consumed: None,
            offline: false,
            snapshot_count: 0,
        };
        app.volumes = vec![
            other.clone(),
            VolumeInfo {
                name: "Home".into(),
                mount: home.clone(),
                total: 0,
                available: 0,
                ..other
            },
        ];
        let ctx = egui::Context::default();
        step_ui(&ctx, &mut app, 760., 560.);
        let draw = |app: &mut SpaceApp| ctx.run(Default::default(), |ctx| app.ui(ctx));
        let before = draw(&mut app);
        label_center(&before, "Home folder", screen);
        let wrong = crate::tr!(
            "{} free of {}",
            i18n::bytes(600 << 20),
            i18n::bytes(900 << 20)
        );
        for shape in &before.shapes {
            if let egui::Shape::Text(text) = &shape.shape {
                assert_ne!(text.galley.text(), "Unrelated disk");
                assert_ne!(text.galley.text(), wrong);
            }
        }
        app.volumes_loading = false;
        let disk = &mut app.volumes[1];
        disk.name = "Profile SSD".into();
        disk.total = 100 << 20;
        disk.available = 25 << 20;
        let after = draw(&mut app);
        label_center(&after, "Profile SSD", screen);
        label_center(
            &after,
            &crate::tr!(
                "{} free of {}",
                i18n::bytes(25 << 20),
                i18n::bytes(100 << 20)
            ),
            screen,
        );
    }
}

#[test]
fn header_direction_mirrors_tabs_and_keeps_their_click_targets() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        for width in [640., 1280.] {
            for rtl in [false, true] {
                let ctx = egui::Context::default();
                let mut app = SpaceApp::test_instance(synthetic_tree());
                app.mode = Mode::Clean;
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 560.));
                let draw = |app: &mut SpaceApp, events| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            egui::TopBottomPanel::top("test_header")
                                .exact_height(crate::theme::metrics::APP_BAR_H)
                                .show(ctx, |ui| {
                                    app.workspace_header(ui, super::ui::Density::of(width), rtl)
                                });
                        },
                    )
                };
                draw(&mut app, vec![]);
                let frame = draw(&mut app, vec![]);
                let clean = label_center(&frame, "Quick clean", screen);
                let folders = label_center(&frame, "Folders", screen);
                let menu = label_center(&frame, "More", screen);
                assert_eq!(clean.x > folders.x, rtl);
                assert_eq!(folders.x > menu.x, rtl);
                for (key, center) in [("Quick clean", clean), ("Folders", folders)] {
                    let rect = ctx
                        .read_response(egui::Id::new(("workspace-tab", key)))
                        .unwrap()
                        .rect;
                    assert!(rect.contains(center));
                    // Text sits on the opposite side of the tab center from its icon.
                    assert_eq!(center.x < rect.center().x, rtl);
                }
                draw(&mut app, click_at(folders));
                assert!(app.mode == Mode::Explore);
            }
        }
    }
}

#[test]
fn startup_opens_overview_and_it_paints_capacity_and_largest_folders() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    let app = SpaceApp::prepare(AppSettings::default(), Default::default(), None);
    assert!(matches!(app.mode, Mode::Home));
    drop(app);

    let (home, _) = crate::downloads::user_folders().unwrap();
    for (width, height) in [(1280., 800.), (640., 480.)] {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
        for lang in [Lang::En, Lang::Ru] {
            i18n::set(lang);
            let mut app = SpaceApp::test_instance(synthetic_tree());
            app.mode = Mode::Home;
            app.volumes_loading = false;
            app.volumes = vec![VolumeInfo {
                name: "Profile SSD".into(),
                mount: home.clone(),
                network: false,
                external: false,
                total: 100 << 20,
                available: 25 << 20,
                apfs_consumed: None,
                offline: false,
                snapshot_count: 0,
            }];
            let ctx = egui::Context::default();
            step_ui(&ctx, &mut app, width, height);
            let frame = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            );
            label_center(
                &frame,
                &crate::tr!(
                    "{} free of {}",
                    i18n::bytes(25 << 20),
                    i18n::bytes(100 << 20)
                ),
                screen,
            );
            label_center(&frame, "See what takes space", screen);
            // At the minimum size the cards stack and the third scrolls below the fold.
            if width > 1000. {
                label_center(&frame, "LARGEST FOLDERS", screen);
                label_center(&frame, "/tmp/space-smoke-fixture", screen);
            }
            // Nothing safe was found, so no "Free …" button promises space.
            let button = crate::tr!("Free {}", i18n::bytes(0));
            for shape in &frame.shapes {
                if let egui::Shape::Text(text) = &shape.shape {
                    assert_ne!(text.galley.text(), button);
                }
            }
        }
    }
}

#[test]
fn folder_details_show_what_quick_clean_found_inside_and_link_to_it() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440., 900.));
    let finding = |path: &str, risk: &str, bytes: u64| space_clean::Finding {
        rule_id: "cache.case".into(),
        category: "cache".into(),
        risk: risk.into(),
        path: path.into(),
        bytes,
        is_dir: true,
        report_only: false,
        root: None,
        min_age_days: 0,
        modified_unix: None,
    };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.mode = Mode::Explore;
        app.junk.set_report(space_clean::ScanReport {
            total_bytes: 7 << 20,
            findings: vec![
                finding("/tmp/space-smoke-fixture/alpha/cache", "low", 5 << 20),
                finding("/tmp/space-smoke-fixture/alpha/docker", "medium", 2 << 20),
                finding("/tmp/elsewhere/cache", "low", 9 << 20),
            ],
            rules_matched: 1,
            rules_scanned: 1,
            skipped_roots: vec![],
        });
        app.selected = Some(NodeId(1));
        app.selected_set = [NodeId(1)].into();
        let ctx = egui::Context::default();
        step_ui(&ctx, &mut app, 1440., 900.);
        let frame = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        );
        label_center(&frame, "Quick clean found inside", screen);
        label_center(
            &frame,
            &crate::tr!("{} without risk", i18n::bytes(5 << 20)),
            screen,
        );
        label_center(
            &frame,
            &crate::tr!("{} worth a look", i18n::bytes(2 << 20)),
            screen,
        );
        // The view switcher shows every view at once.
        for mode in ViewMode::ALL {
            label_center(&frame, mode.label(), screen);
        }
        let review = label_center(&frame, "Review in Quick clean", screen);
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![
                    egui::Event::PointerMoved(review),
                    egui::Event::PointerButton {
                        pos: review,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    },
                    egui::Event::PointerButton {
                        pos: review,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: Default::default(),
                    },
                ],
                ..Default::default()
            },
            |ctx| app.ui(ctx),
        );
        assert!(matches!(app.mode, Mode::Clean));
    }
}

#[test]
fn quick_clean_lanes_sort_findings_and_toggle_or_open_a_category() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440., 900.));
    let finding =
        |path: &str, category: &str, risk: &str, report_only: bool| space_clean::Finding {
            rule_id: "lane.case".into(),
            category: category.into(),
            risk: risk.into(),
            path: path.into(),
            bytes: 3 << 20,
            is_dir: true,
            report_only,
            root: None,
            min_age_days: 0,
            modified_unix: None,
        };
    for lang in [Lang::En, Lang::Ru] {
        i18n::set(lang);
        let mut app = SpaceApp::test_instance(synthetic_tree());
        app.mode = Mode::Clean;
        app.junk.set_report(space_clean::ScanReport {
            total_bytes: 9 << 20,
            findings: vec![
                finding("/tmp/lanes/cache", "caches", "low", false),
                finding("/tmp/lanes/docker", "devops-infra", "medium", false),
                finding("/tmp/lanes/vm", "dev", "low", true),
            ],
            rules_matched: 1,
            rules_scanned: 1,
            skipped_roots: vec![],
        });
        assert_eq!(
            app.junk.lane_rows(Some(crate::junk_panel::JunkGroup::Safe))[0].selected,
            1
        );
        assert_eq!(
            app.junk
                .lane_rows(Some(crate::junk_panel::JunkGroup::Review))[0]
                .selected,
            0
        );
        assert_eq!(app.junk.lane_rows(None)[0].count, 1);
        let ctx = egui::Context::default();
        step_ui(&ctx, &mut app, 1440., 900.);
        let draw = |app: &mut SpaceApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| app.ui(ctx),
            )
        };
        let frame = draw(&mut app, vec![]);
        for label in [
            "WITHOUT RISK",
            "WORTH A LOOK",
            "ONLY SHOWN",
            "Review in Rules",
        ] {
            label_center(&frame, label, screen);
        }
        let docker = label_center(&frame, &junk_panel_title("devops-infra"), screen);
        draw(&mut app, click_at(docker));
        assert_eq!(
            app.junk.expanded_cat,
            Some((
                crate::junk_panel::JunkGroup::Review,
                "devops-infra".to_string()
            ))
        );
        app.junk
            .set_category_selected(crate::junk_panel::JunkGroup::Safe, "caches", false);
        assert_eq!(
            app.junk.lane_rows(Some(crate::junk_panel::JunkGroup::Safe))[0].selected,
            0
        );
    }
}

fn junk_panel_title(category: &str) -> String {
    crate::junk_panel::cat_title(category)
}
