//! macOS thermal backoff local to each scan worker. No changes to OS policy.
//! Sample at most once a second per worker, including during wide directories.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Pressure {
    Normal,
    Serious,
    Critical,
}

fn read_pressure() -> Pressure {
    use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState as State};
    match NSProcessInfo::processInfo().thermalState() {
        State::Serious => Pressure::Serious,
        State::Critical => Pressure::Critical,
        _ => Pressure::Normal,
    }
}

const QUANTUM: Duration = Duration::from_millis(12);
pub(super) struct Pacer {
    sampled: Option<Instant>,
    work_started: Instant,
    pressure: Pressure,
    budget: u8,
    entries: u8,
}

impl Pacer {
    pub fn new() -> Self {
        Self {
            sampled: None,
            work_started: Instant::now(),
            pressure: Pressure::Normal,
            budget: 0,
            entries: 0,
        }
    }

    fn delay(&mut self, now: Instant, sample: impl FnOnce() -> Pressure) -> Duration {
        if self
            .sampled
            .is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(1))
        {
            self.sampled = Some(now);
            self.pressure = sample();
        }
        if self.pressure == Pressure::Normal {
            self.work_started = now;
            return Duration::ZERO;
        }
        if now.saturating_duration_since(self.work_started) < QUANTUM {
            return Duration::ZERO;
        }
        // Give the OS regular idle intervals while keeping cancellation responsive.
        let delay = if self.pressure == Pressure::Critical {
            4 * QUANTUM
        } else {
            QUANTUM
        };
        self.work_started = now + delay;
        delay
    }

    #[inline]
    pub fn entry(&mut self) {
        self.entries = self.entries.wrapping_add(1);
        if self.entries == 0 {
            self.boundary();
        }
    }
    #[inline]
    pub fn boundary(&mut self) {
        if self.budget > 0 {
            self.budget -= 1;
            return;
        }
        let delay = self.delay(Instant::now(), read_pressure);
        if self.pressure == Pressure::Normal {
            self.budget = 7;
        }
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_samples_sparingly_and_recovers_after_cooling() {
        let mut pacer = Pacer::new();
        let t = pacer.work_started;
        assert_eq!(pacer.delay(t, || Pressure::Serious), Duration::ZERO);
        assert_eq!(
            pacer.delay(t + QUANTUM, || panic!("duplicate query")),
            QUANTUM
        );
        assert_eq!(
            pacer.delay(t + 2 * QUANTUM, || unreachable!()),
            Duration::ZERO
        );
        assert_eq!(
            pacer.delay(t + Duration::from_secs(1), || Pressure::Critical),
            4 * QUANTUM
        );
        assert_eq!(
            pacer.delay(t + Duration::from_secs(2), || Pressure::Normal),
            Duration::ZERO
        );
        assert_eq!(
            pacer.delay(t + Duration::from_millis(2900), || unreachable!()),
            Duration::ZERO
        );
        assert_eq!(
            pacer.delay(t + Duration::from_secs(3), || Pressure::Serious),
            QUANTUM
        );
    }

    #[test]
    fn system_reports_a_live_thermal_state() {
        eprintln!("macOS thermal pressure {:?}", read_pressure());
        let mut pacer = Pacer::new();
        pacer.boundary();
        assert!(pacer.sampled.is_some());
    }
}
