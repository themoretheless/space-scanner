//! One native FSEvents stream for the active root. A single pending
//! change burst is retained even while a scan or confirmation is open.
use super::{Mode, SpaceApp};
use eframe::egui;
use notify::{Event, EventKind, FsEventWatcher, RecursiveMode, Watcher};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const QUIET: Duration = Duration::from_millis(650);
const MAX_DELAY: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Pending {
    range: Option<(Instant, Instant)>,
    error: Option<String>,
}
impl Pending {
    fn changed(&mut self, now: Instant) {
        self.range.get_or_insert((now, now)).1 = now;
    }
    fn next(&mut self, now: Instant, ready: bool) -> Option<Duration> {
        let (first, last) = self.range?;
        if !ready {
            return Some(QUIET);
        }
        let left = (last + QUIET)
            .min(first + MAX_DELAY)
            .saturating_duration_since(now);
        if left.is_zero() {
            self.range = None;
        }
        Some(left)
    }
}

pub(super) struct FolderWatch {
    _stream: FsEventWatcher,
    root: PathBuf,
    pending: Arc<Mutex<Pending>>,
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}
fn relevant(event: &Event, ignored: &[PathBuf]) -> bool {
    event.need_rescan()
        || (!matches!(event.kind, EventKind::Access(_))
            && event
                .paths
                .iter()
                .any(|p| !ignored.iter().any(|prefix| p.starts_with(prefix))))
}

impl FolderWatch {
    fn start(ctx: &egui::Context, root: PathBuf, cache: Option<&Path>) -> notify::Result<Self> {
        let mut ignored = cache.map(canonical).into_iter().collect::<Vec<_>>();
        if let Some(base) = directories::ProjectDirs::from("com", "themoretheless", "SpaceScanner")
        {
            ignored.extend([canonical(base.cache_dir()), canonical(base.config_dir())]);
        }
        let pending = Arc::<Mutex<Pending>>::default();
        let queue = pending.clone();
        let repaint = ctx.clone();
        let mut stream = FsEventWatcher::new(
            move |event: notify::Result<Event>| {
                let mut state = queue.lock().unwrap();
                match event {
                    Ok(e) if relevant(&e, &ignored) => state.changed(Instant::now()),
                    Err(e) => state.error = Some(e.to_string()),
                    _ => return,
                }
                drop(state);
                repaint.request_repaint_after(QUIET);
            },
            notify::Config::default(),
        )?;
        stream.watch(&canonical(&root), RecursiveMode::Recursive)?;
        Ok(Self {
            root,
            _stream: stream,
            pending,
        })
    }
}

impl SpaceApp {
    fn stop_watching(&mut self, reason: String) {
        self.watch = None;
        self.settings.watch_folder = false;
        self.show_error(crate::tr!("Folder monitoring stopped · {}", reason));
    }

    pub(super) fn poll_folder_watch(&mut self, ctx: &egui::Context) {
        let Some(tree) = self.tree.as_ref().filter(|tree| {
            self.settings.watch_folder && !self.cache_offline && tree.node(tree.root).is_dir
        }) else {
            self.watch = None;
            return;
        };
        let root = tree.root_fs_path();
        if self.watch.as_ref().is_none_or(|watch| watch.root != root) {
            self.watch = None;
            match FolderWatch::start(ctx, root, self.cache.as_ref().map(|c| c.dir())) {
                Ok(stream) => self.watch = Some(stream),
                Err(e) => self.stop_watching(e.to_string()),
            }
            return;
        }
        let ready = self.mode == Mode::Explore
            && !self.choosing_target
            && self.scan.is_none()
            && !self.busy
            && !self.any_modal_open();
        let watch = self.watch.as_ref().unwrap();
        let (error, delay) = {
            let mut pending = watch.pending.lock().unwrap();
            (pending.error.take(), pending.next(Instant::now(), ready))
        };
        if let Some(reason) = error {
            self.stop_watching(reason);
        } else if let Some(delay) = delay {
            if delay.is_zero() {
                self.incremental_rescan_dir(tree.root);
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(delay);
            }
        }
    }
}

#[test]
fn watcher_coalesces_bursts_and_ignores_own_writes() {
    let event = Event::new(EventKind::Any).add_path("/test/index/a".into());
    assert!(!relevant(&event, &["/test/index".into()]));
    assert!(relevant(&event, &["/test/other".into()]));
    let mut p = Pending::default();
    let now = Instant::now();
    for n in 0..100 {
        p.changed(now + Duration::from_millis(n * 50));
    }
    assert_eq!(p.next(now + MAX_DELAY, false), Some(QUIET));
    assert_eq!(p.next(now + MAX_DELAY, true), Some(Duration::ZERO));
    assert_eq!(p.next(now + MAX_DELAY, true), None);
}
