//! Recreate a lost surface in place. For a failed adapter or device,
//! use a fresh event loop in a single OpenGL restart.
use eframe::{
    egui,
    egui_wgpu::{SurfaceErrorAction, WgpuConfiguration},
    wgpu, Renderer,
};
use std::{
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
};

#[derive(Default)]
pub struct Recovery {
    failed: AtomicBool,
    context: OnceLock<egui::Context>,
}

pub fn renderer(choice: Option<&str>) -> Renderer {
    match choice {
        Some("glow" | "recover") => Renderer::Glow,
        _ => Renderer::Wgpu,
    }
}

impl Recovery {
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    fn fault(&self, reason: impl std::fmt::Display) {
        if !self.failed.swap(true, Ordering::AcqRel) {
            eprintln!("Graphics failure: {reason}");
            if let Some(ctx) = self.context.get() {
                ctx.request_repaint();
            }
        }
    }

    fn surface(&self, error: wgpu::SurfaceError) -> SurfaceErrorAction {
        use wgpu::SurfaceError::*;
        match error {
            Lost | Outdated => SurfaceErrorAction::RecreateSurface,
            Timeout => SurfaceErrorAction::SkipFrame,
            OutOfMemory | Other => {
                self.fault(error);
                SurfaceErrorAction::SkipFrame
            }
        }
    }
    pub fn config(self: &Arc<Self>) -> WgpuConfiguration {
        let monitor = self.clone();
        WgpuConfiguration {
            on_surface_error: Arc::new(move |err| monitor.surface(err)),
            ..Default::default()
        }
    }
    pub fn attach(self: &Arc<Self>, cc: &eframe::CreationContext<'_>) {
        let Some(state) = &cc.wgpu_render_state else {
            return;
        };
        let _ = self.context.set(cc.egui_ctx.clone());
        let weak = Arc::downgrade(self);
        state
            .device
            .set_device_lost_callback(move |reason, message| {
                if reason != wgpu::DeviceLostReason::Destroyed {
                    if let Some(monitor) = weak.upgrade() {
                        monitor.fault(message);
                    }
                }
            });
        let weak = Arc::downgrade(self);
        state.device.on_uncaptured_error(Box::new(move |err| {
            if let Some(monitor) = weak.upgrade() {
                monitor.fault(err);
            }
        }));
    }
    fn retry(&self, renderer: Renderer, result: &eframe::Result<()>) -> bool {
        renderer == Renderer::Wgpu
            && match result {
                Err(eframe::Error::Wgpu(_)) => true,
                Ok(()) => self.failed(),
                Err(_) => false,
            }
    }
    pub fn finish(&self, renderer: Renderer, result: eframe::Result<()>) -> eframe::Result<()> {
        if !self.retry(renderer, &result) {
            return result;
        }
        if let Err(error) = result {
            eprintln!("wgpu: {error}");
        }
        eprintln!("Restarting Space Scanner once with OpenGL");
        let mut cmd = Command::new(
            std::env::current_exe().map_err(|err| eframe::Error::AppCreation(Box::new(err)))?,
        );
        cmd.env("SPACE_RENDERER", "recover");
        // Forward the requested folder only if initialization did not complete.
        if self.context.get().is_none() {
            cmd.args(std::env::args_os().skip(1));
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            Err(eframe::Error::AppCreation(Box::new(cmd.exec())))
        }
        #[cfg(not(unix))]
        {
            let status = cmd
                .status()
                .map_err(|err| eframe::Error::AppCreation(Box::new(err)))?;
            if status.success() {
                Ok(())
            } else {
                Err(eframe::Error::AppCreation(
                    format!("OpenGL restart failed ({status})").into(),
                ))
            }
        }
    }
}

#[test]
fn graphics_only_restarts_after_fatal_gpu_error_once() {
    use wgpu::SurfaceError::*;
    let monitor = Recovery::default();
    assert!(matches!(
        monitor.surface(Timeout),
        SurfaceErrorAction::SkipFrame
    ));
    for error in [Lost, Outdated] {
        assert!(matches!(
            monitor.surface(error),
            SurfaceErrorAction::RecreateSurface
        ));
    }
    let initial = renderer(None);
    assert!(!monitor.retry(initial, &Ok(())));
    let no_adapter = Err(eframe::Error::Wgpu(
        eframe::egui_wgpu::WgpuError::NoSurfaceFormatsAvailable,
    ));
    assert!(monitor.retry(initial, &no_adapter));
    monitor.surface(OutOfMemory);
    assert!(monitor.retry(initial, &Ok(())));
    assert!(!monitor.retry(
        initial,
        &Err(eframe::Error::AppCreation("application error".into()))
    ));
    for choice in ["recover", "glow"] {
        assert!(!monitor.retry(renderer(Some(choice)), &no_adapter));
        assert!(!monitor.retry(renderer(Some(choice)), &Ok(())));
    }
}
