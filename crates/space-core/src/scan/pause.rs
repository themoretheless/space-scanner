//! Pauses hold the traversal queues in place. No polling when suspended
//! and no mutex acquisition in the running directory-entry loop.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Condvar, Mutex,
};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Clock {
    since: Option<Instant>,
    total: Duration,
}

#[derive(Default)]
pub(super) struct Pause {
    requested: AtomicBool,
    clock: Mutex<Clock>,
    wake: Condvar,
}

impl Pause {
    pub(super) fn set(&self, paused: bool) {
        let mut clock = self.clock.lock().unwrap();
        if paused {
            clock.since.get_or_insert_with(Instant::now);
        } else if let Some(start) = clock.since.take() {
            clock.total += start.elapsed();
        }
        self.requested.store(paused, Ordering::Release);
        if !paused {
            self.wake.notify_all()
        }
    }
    #[inline]
    pub(super) fn active(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }
    #[cold]
    pub(super) fn wait(&self, cancel: &AtomicBool, abort: &AtomicBool) {
        let guard = self.clock.lock().unwrap();
        drop(
            self.wake
                .wait_while(guard, |_| {
                    self.active()
                        && !cancel.load(Ordering::Relaxed)
                        && !abort.load(Ordering::Acquire)
                })
                .unwrap(),
        );
    }
    pub(super) fn elapsed(&self, start: Instant) -> Duration {
        let clock = self.clock.lock().unwrap();
        let last = clock.since.unwrap_or_else(Instant::now);
        last.saturating_duration_since(start)
            .saturating_sub(clock.total)
    }
}
