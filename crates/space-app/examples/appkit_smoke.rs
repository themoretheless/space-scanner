//! Run on an interactive Mac to exercise Cocoa targets on the main thread.
#[cfg(target_os = "macos")]
use space_app::macos::{handoff, service, status};

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("AppKit smoke checks require macOS");
}

#[cfg(target_os = "macos")]
fn main() {
    use status::{Action, Status};
    let mtm = objc2::MainThreadMarker::new().unwrap();
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    let ctx = egui::Context::default();
    let status = Status::install(&ctx, ["Show", "Choose", "Refresh"]).unwrap();
    let item = status.item.clone();
    let menu = item.menu(mtm).unwrap();
    assert_eq!(menu.numberOfItems(), 3);
    assert!(item.button(mtm).is_some());
    for (index, action) in [Action::Show, Action::Choose, Action::Refresh]
        .into_iter()
        .enumerate()
    {
        menu.performActionForItemAtIndex(index as isize);
        assert_eq!(status.take(), Some(action));
        assert_eq!(status.take(), None);
    }
    drop(status);
    assert!(item.menu(mtm).is_none());
    println!("NSStatusItem dispatched three menu actions and detached");
    check_service(&ctx, &app);
    check_touch_bar(&ctx, &app);
    for screen in [space_app::Mode::Clean, space_app::Mode::Explore] {
        let activity = handoff::prepare(screen);
        assert_eq!(handoff::screen(&activity), Some(screen));
        assert!(!activity.isEligibleForHandoff());
        activity.invalidate();
    }
    println!("Two NSUserActivity screen identifiers round-tripped locally");
}

#[cfg(target_os = "macos")]
fn check_service(ctx: &egui::Context, app: &objc2_app_kit::NSApplication) {
    use objc2_foundation::NSString;
    let service = service::Provider::install(ctx, "Invalid selection").unwrap();
    let board = objc2_app_kit::NSPasteboard::pasteboardWithUniqueName();
    let receiver = app.servicesProvider().unwrap();
    let send = |s: &str| {
        board.clearContents();
        assert!(board.setString_forType(
            &NSString::from_str(s),
            &NSString::from_str("public.file-url")
        ));
        let mut error: *mut NSString = std::ptr::null_mut();
        // SAFETY: exercise the same service selector and error slot used by AppKit.
        unsafe {
            let _: () = objc2::msg_send![&*receiver,openSpaceFolder:&*board,userData:None::<&NSString>,error:&raw mut error];
        }
        error.is_null()
    };
    for invalid in [
        "file://elsewhere/tmp",
        "file:///tmp/%00",
        "space-scanner://open?path=%2Ftmp",
        "https://example.com/",
    ] {
        assert!(!send(invalid));
        assert_eq!(service.take(), None);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a folder");
    std::fs::create_dir(&path).unwrap();
    let url = url::Url::from_directory_path(&path).unwrap();
    assert!(send(url.as_str()));
    assert!(!send(url.as_str()));
    assert_eq!(service.take().unwrap(), path);
    assert_eq!(service.take(), None);
    board.clearContents();
    drop(service);
    println!(
        "NSServices received one local path and rejected remote, invalid and overlapping requests"
    );
}

#[cfg(target_os = "macos")]
fn check_touch_bar(ctx: &egui::Context, app: &objc2_app_kit::NSApplication) {
    use space_app::macos::{status::Action, touch_bar::Controls};
    let saved = app.touchBar();
    let controls = Controls::install(ctx, ["Choose folder", "Refresh disks"]).unwrap();
    let bar = app.touchBar().unwrap();
    let ids = bar.defaultItemIdentifiers();
    assert_eq!(ids.len(), 2);
    for (n, action) in [Action::Choose, Action::Refresh].into_iter().enumerate() {
        let item = bar.itemForIdentifier(&ids.objectAtIndex(n)).unwrap();
        let view = item.view().unwrap();
        let button = view.downcast::<objc2_app_kit::NSButton>().unwrap();
        // SAFETY: the controls retain their target and the call is on the main thread.
        unsafe {
            button.performClick(None);
        }
        assert_eq!(controls.take(), Some(action));
        assert_eq!(controls.take(), None);
    }
    drop(controls);
    assert_eq!(app.touchBar(), saved);
    println!("NSTouchBar dispatched folder and refresh buttons, prior bar restored");
}
