//! Exercise both destructive entry points using only fresh, private fixtures.
use super::*;
use objc2_foundation::{NSString, NSURL};
use std::{fs, path::Path, time::Duration};

fn click_label(app: &mut SpaceApp, ctx: &egui::Context, label: &str) {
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
    frame(vec![]);
    let pos = label_center(&frame(vec![]), label, screen);
    let hover = frame(vec![egui::Event::PointerMoved(pos)]);
    frame(click_at(label_center(&hover, label, screen)));
}

fn settle(app: &mut SpaceApp, ctx: &egui::Context) {
    let started = Instant::now();
    while app.scan.is_some() || app.busy {
        app.poll_scan(ctx);
        app.poll_bg(ctx);
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{}",
            app.status
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.confirm_delete, "{}", app.status);
}

fn queue(app: &mut SpaceApp, path: &Path) {
    let id = app.tree.as_ref().unwrap().find_path(path).unwrap();
    app.select_single(id);
    app.toggle_selected_in_basket();
    let items = app.basket_items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].path, path);
}

#[test]
#[ignore = "requires Finder and permission to move an isolated fixture to Trash"]
fn rendered_cleanup_confirms_cancels_restores_and_rescans() {
    let _ui = UI_GLOBALS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _restore = RestoreUiGlobals {
        lang: i18n::get(),
        high_contrast: theme::high_contrast(),
        skin: theme::skin(),
    };
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = SpaceApp::test_instance(synthetic_tree());
    app.show_largest = false;
    app.settings.reduce_motion = true;
    app.settings.language = Some(Lang::En);
    app.settings.apply_preferences(&ctx);
    i18n::set(Lang::En);

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let trash = root.join(format!("space-{}-trash.bin", std::process::id()));
    let permanent = root.join("permanent.bin");
    let untouched = root.join("untouched.txt");
    let original = vec![1u8; 4 << 20];
    let backup = vec![2u8; 2 << 20];
    fs::write(&trash, &original).unwrap();
    fs::write(&permanent, &backup).unwrap();
    fs::write(&untouched, b"unchanged").unwrap();
    let reference = NSURL::fileURLWithPath(&NSString::from_str(trash.to_str().unwrap()))
        .fileReferenceURL()
        .unwrap();

    app.start_scan(root.clone(), true);
    settle(&mut app, &ctx);
    queue(&mut app, &trash);
    click_label(&mut app, &ctx, "Move to Trash…");
    assert!(app.confirm_delete && !app.busy);
    assert_eq!(app.active_delete_items()[0].path, trash);
    assert!(trash.is_file());
    click_label(&mut app, &ctx, "Move 1 item to Trash");
    settle(&mut app, &ctx);
    assert!(!trash.exists(), "{}", app.status);
    assert_eq!(app.basket_len(), 0);
    assert!(app.tree.as_ref().unwrap().find_path(&trash).is_none());
    let tree = app.tree.as_ref().unwrap();
    let current = crate::tr!(
        "Indexed {} items · {}",
        tree.item_count,
        i18n::bytes(tree.total_size_mode(app.size_mode))
    );
    let updates = live_messages(&ctx, &mut app);
    assert!(
        updates.iter().any(|(_, message)| message == &current),
        "{updates:?}"
    );
    assert!(updates
        .iter()
        .all(|(_, message)| !message.starts_with("Scan finished · ")));
    assert!(matches!(&*app.recovery.items, [Some(_)]));
    let moved = PathBuf::from(reference.filePathURL().unwrap().path().unwrap().to_string());
    assert!(moved.parent().unwrap().ends_with(".Trash"));
    assert!(fs::read(&moved).unwrap() == original);
    fs::rename(moved, &trash).unwrap();

    app.start_scan(root.clone(), true);
    settle(&mut app, &ctx);
    assert!(app.tree.as_ref().unwrap().find_path(&trash).is_some());
    queue(&mut app, &permanent);
    click_label(&mut app, &ctx, "Delete permanently…");
    assert!(app.confirm_delete && !app.busy);
    click_label(&mut app, &ctx, "Cancel");
    assert!(!app.confirm_delete && !app.busy);
    assert!(fs::read(&permanent).unwrap() == backup);
    assert_eq!(app.basket_len(), 1);
    click_label(&mut app, &ctx, "Delete permanently…");
    assert_eq!(app.active_delete_items().len(), 1);
    assert_eq!(app.active_delete_items()[0].path, permanent);
    click_label(&mut app, &ctx, "Delete 1 item permanently");
    settle(&mut app, &ctx);
    assert!(!permanent.exists(), "{}", app.status);
    assert_eq!(app.basket_len(), 0);
    app.start_scan(root, true);
    settle(&mut app, &ctx);
    let tree = app.tree.as_ref().unwrap();
    assert!(tree.find_path(&permanent).is_none());
    assert!(tree.find_path(&trash).is_some());
    assert!(fs::read(&trash).unwrap() == original);
    assert_eq!(fs::read(untouched).unwrap(), b"unchanged");
}
