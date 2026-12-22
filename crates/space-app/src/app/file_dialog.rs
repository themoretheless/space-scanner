//! A native sheet must not run a nested AppKit event loop during winit's
//! window callback. Keep one async operation alive and wake egui on completion.

use super::SpaceApp;
use eframe::egui;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

pub(super) enum FileAction {
    #[cfg(target_os = "macos")]
    RememberFolder,
    ImportSettings,
    ExportSettings(Vec<u8>),
    Scan,
    Json {
        tree: Arc<space_core::SpaceTree>,
        scope: space_core::export::JsonScope,
        gzip: bool,
    },
    Export {
        name: String,
        bytes: Vec<u8>,
    },
    Screenshot,
}

type DialogFuture = Pin<Box<dyn Future<Output = Option<PathBuf>>>>;

pub(super) struct FileDialog {
    action: FileAction,
    future: Option<DialogFuture>,
}

struct Repaint(egui::Context);
impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

impl FileDialog {
    #[cfg(test)]
    pub(super) fn pending_export(&self) -> Option<(&str, &[u8])> {
        match &self.action {
            FileAction::Export { name, bytes } => Some((name, bytes)),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn is_scan_request(&self) -> bool {
        matches!(self.action, FileAction::Scan) && self.future.is_none()
    }

    fn start(&self, parent: &eframe::Frame) -> DialogFuture {
        let dialog = rfd::AsyncFileDialog::new().set_parent(parent);
        let name = match &self.action {
            FileAction::ImportSettings => {
                return Box::pin(async move {
                    dialog
                        .add_filter("JSON", &["json"])
                        .pick_file()
                        .await
                        .map(|file| file.path().to_owned())
                })
            }
            FileAction::Scan => None,
            #[cfg(target_os = "macos")]
            FileAction::RememberFolder => None,
            FileAction::ExportSettings(_) => Some("space-preferences.json".into()),
            FileAction::Json { scope, gzip, .. } => {
                let name = match scope {
                    space_core::export::JsonScope::Full => "space-tree.json",
                    space_core::export::JsonScope::Summary { .. } => "folder-summary.json",
                };
                Some(if *gzip {
                    format!("{name}.gz")
                } else {
                    name.to_owned()
                })
            }

            FileAction::Screenshot => Some("space-map.png".to_owned()),
            FileAction::Export { name, .. } => Some(name.clone()),
        };
        Box::pin(async move {
            let selected = match name {
                Some(name) => dialog.set_file_name(name).save_file().await,
                None => dialog.pick_folder().await,
            };
            selected.map(|file| file.path().to_owned())
        })
    }
}

impl SpaceApp {
    pub(super) fn request_file_dialog(&mut self, action: FileAction) {
        if self.file_dialog.is_none() {
            self.file_dialog = Some(FileDialog {
                action,
                future: None,
            });
        }
    }

    pub(super) fn poll_file_dialog(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if let Some(job) = &self.json_writer {
            if job.is_finished() {
                self.finish_json_export();
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        let Some(mut dialog) = self.file_dialog.take() else {
            return;
        };
        let mut future = dialog.future.take().unwrap_or_else(|| dialog.start(frame));
        let waker = Waker::from(Arc::new(Repaint(ctx.clone())));
        match future.as_mut().poll(&mut Context::from_waker(&waker)) {
            Poll::Pending => {
                dialog.future = Some(future);
                self.file_dialog = Some(dialog);
            }
            Poll::Ready(None) => {}
            Poll::Ready(Some(path)) => self.complete_file_dialog(ctx, dialog.action, path),
        }
    }

    pub(super) fn finish_json_export(&mut self) {
        let Some(job) = self.json_writer.take() else {
            return;
        };
        match job
            .join()
            .unwrap_or_else(|_| Err(std::io::Error::other("JSON writer stopped")))
        {
            Ok(path) => {
                self.status = crate::tr!("Saved {}", path.display());
                self.last_exported_file = super::shared_file::SharedFile::capture(path);
            }
            Err(err) => self.show_error(crate::tr!("Export failed: {}", err)),
        }
    }

    #[cfg(test)]
    pub(super) fn choose_test_destination(&mut self, ctx: &egui::Context, path: PathBuf) {
        let dialog = self.file_dialog.take().unwrap();
        self.complete_file_dialog(ctx, dialog.action, path);
    }

    fn complete_file_dialog(&mut self, ctx: &egui::Context, action: FileAction, path: PathBuf) {
        match action {
            FileAction::ImportSettings => self.preview_preferences(&path),
            FileAction::ExportSettings(bytes) => match space_clean::write_atomic(&path, &bytes) {
                Ok(()) => self.status = crate::tr!("Saved {}", path.display()),
                Err(err) => self.show_error(crate::tr!("Export failed: {}", err)),
            },
            FileAction::Scan => self.start_scan(path, false),
            #[cfg(target_os = "macos")]
            FileAction::RememberFolder => self.remember_access(&path),
            FileAction::Json { tree, scope, gzip } => {
                let result =
                    std::thread::Builder::new()
                        .name("space-json".into())
                        .spawn(move || {
                            scope.save(&tree, gzip, &path)?;
                            Ok(path)
                        });
                match result {
                    Ok(job) => {
                        self.json_writer = Some(job);
                        self.status = crate::i18n::t("Saving JSON…").into();
                    }
                    Err(err) => self.show_error(crate::tr!("Export failed: {}", err)),
                }
            }

            FileAction::Screenshot => {
                self.pending_screenshot = Some(path);
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            FileAction::Export { bytes, .. } => match std::fs::write(&path, bytes) {
                Ok(()) => {
                    self.status = crate::tr!("Saved {}", path.display());
                    self.last_exported_file = crate::app::shared_file::SharedFile::capture(path);
                }
                Err(e) => self.show_error(crate::tr!("Export failed: {}", e)),
            },
        }
        ctx.request_repaint();
    }
}
