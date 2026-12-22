mod anim;
mod app;
mod downloads;
mod graphics;
mod i18n;
mod icons;
mod junk_panel;
mod largest_files;
mod links;
mod locations;
mod review;
mod rules_panel;
mod settings;
#[cfg(target_os = "macos")]
use space_app::macos::{service, status};
mod theme;
mod tm_clean;
mod views;
mod volumes;
mod widgets;

use app::SpaceApp;

fn review_size() -> Option<[f32; 2]> {
    std::env::var_os("SPACE_UI_SHOT")?;
    parse_review_size(&std::env::var("SPACE_UI_SIZE").ok()?)
}

fn parse_review_size(value: &str) -> Option<[f32; 2]> {
    let (width, height) = value.split_once('x')?;
    let size = [
        width.trim().parse::<f32>().ok()?,
        height.trim().parse::<f32>().ok()?,
    ];
    size.iter()
        .all(|n| n.is_finite() && *n > 0.0)
        .then_some(size)
}

pub(crate) const MIN_WINDOW: [f32; 2] = [640.0, 480.0];

/// Fit restored content into the current usable desktop in logical points.
/// Reserve space for the native title bar and outer shadow.
#[cfg(any(target_os = "macos", test))]
fn fit_desktop(size: [f32; 2], visible: [f32; 2]) -> [f32; 2] {
    std::array::from_fn(|i| {
        let available = visible[i] - [16., 48.][i];
        if available.is_finite() && available > 0. {
            size[i].min(available).max(MIN_WINDOW[i])
        } else {
            size[i].max(MIN_WINDOW[i])
        }
    })
}

#[cfg(target_os = "macos")]
fn visible_desktop() -> Option<[f32; 2]> {
    let screen = objc2_app_kit::NSScreen::mainScreen(objc2::MainThreadMarker::new()?)?;
    let size = screen.visibleFrame().size;
    Some([size.width as f32, size.height as f32])
}

#[test]
fn stage_manager_restores_within_the_visible_frame() {
    assert_eq!(fit_desktop([1440., 920.], [720., 580.]), [704., 532.]);
    assert_eq!(fit_desktop([644., 494.], [1600., 920.]), [644., 494.]);
    assert_eq!(fit_desktop([100., 10.], [0., 0.]), MIN_WINDOW);
}

fn main() -> eframe::Result<()> {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("{info}");
        if let Some(dirs) = directories::ProjectDirs::from("com", "themoretheless", "SpaceScanner")
        {
            let log_path = dirs.cache_dir().join("panic.log");
            let _ = space_clean::write_atomic(&log_path, msg.as_bytes());
        }
        eprintln!("space-scanner panic: {msg}");
        default_hook(info);
    }));

    let settings = settings::AppSettings::load();
    #[cfg(target_os = "macos")]
    let _url_handler = links::mac::Handler::install();
    // Review tooling: `SPACE_UI_SIZE=760x560` renders the same build at another
    // width class without touching the persisted window size.
    let dev_shot = std::env::var_os("SPACE_UI_SHOT").is_some();
    let [window_width, window_height] =
        review_size().unwrap_or([settings.window_width, settings.window_height]);
    let graphics = std::sync::Arc::new(graphics::Recovery::default());
    let renderer = graphics::renderer(std::env::var("SPACE_RENDERER").ok().as_deref());
    let options = eframe::NativeOptions {
        // A review shot of a chosen size must not depend on the geometry the
        // last interactive run persisted.
        persist_window: !dev_shot,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([window_width, window_height])
            .with_min_inner_size(MIN_WINDOW)
            .with_title("Space Scanner")
            .with_drag_and_drop(true),
        // eframe applies its saved geometry after building the viewport.
        // Clamp once, never fight subsequent user or Stage Manager resizes.
        window_builder: Some(Box::new(move |builder| {
            if dev_shot {
                return builder
                    .with_maximized(false)
                    .with_fullscreen(false)
                    .with_inner_size([window_width, window_height]);
            }
            #[cfg(target_os = "macos")]
            if let Some(visible) = visible_desktop() {
                return builder
                    .with_inner_size(fit_desktop([window_width, window_height], visible));
            }
            builder
        })),
        renderer,
        wgpu_options: graphics.config(),
        ..Default::default()
    };

    let app = SpaceApp::prepare(
        settings,
        graphics.clone(),
        app::folder_arg(std::env::args()),
    );
    let result = eframe::run_native(
        "Space Scanner",
        options,
        Box::new(move |cc| Ok(Box::new(app.attach(cc)))),
    );
    graphics.finish(renderer, result)
}

#[test]
fn review_size_requires_two_positive_finite_dimensions() {
    assert_eq!(parse_review_size("760 x 560"), Some([760., 560.]));
    for bad in ["", "1", "1x", "NaNx720", "720xinf", "0x560", "720x-1"] {
        assert_eq!(parse_review_size(bad), None);
    }
}
