use std::time::Duration;

#[derive(Debug, Clone)]
pub struct ScanProgress {
    pub resumed_dirs: u64,
    pub elapsed: Duration,
    pub expected_items: Option<u64>,
    pub files_seen: u64,
    pub bytes_seen: u64,
    pub current_path: String,
    pub skipped_errors: u64,
}

impl ScanProgress {
    fn per_second(&self, total: u64) -> Option<f64> {
        if self.elapsed < Duration::from_millis(100) {
            return None;
        }
        Some(total as f64 / self.elapsed.as_secs_f64())
    }

    pub fn files_per_second(&self) -> Option<f64> {
        self.per_second(self.files_seen)
    }

    /// Allocated sizes visited, not bytes read from storage or reclaimable space.
    pub fn indexed_mb_per_second(&self) -> Option<f64> {
        self.per_second(self.bytes_seen)
            .map(|bytes| bytes / 1_000_000.0)
    }

    pub fn estimated_fraction(&self) -> Option<f32> {
        let expected = self.expected_items.filter(|n| *n > self.files_seen)?;
        Some((self.files_seen as f64 / expected as f64) as f32)
    }

    /// The previous count is a hint. Never report completion before traversal finishes.
    pub fn eta(&self) -> Option<Duration> {
        let remaining = self.expected_items?.checked_sub(self.files_seen)?;
        if remaining == 0 || self.files_seen == 0 || self.elapsed < Duration::from_millis(250) {
            return None;
        }
        let secs = self.elapsed.as_secs_f64() * remaining as f64 / self.files_seen as f64;
        Duration::try_from_secs_f64(secs.ceil()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_follow_elapsed_time() {
        let mut p = ScanProgress {
            files_seen: 25,
            expected_items: None,
            elapsed: Duration::ZERO,
            bytes_seen: 5_000_000,
            current_path: String::new(),
            skipped_errors: 0,
            resumed_dirs: 0,
        };
        assert_eq!(p.files_per_second(), None);
        assert_eq!(p.indexed_mb_per_second(), None);
        p.elapsed = Duration::from_secs(2);
        assert_eq!(p.files_per_second(), Some(12.5));
        assert_eq!(p.indexed_mb_per_second(), Some(2.5));
    }

    #[test]
    fn eta_never_promises_completion_or_uses_an_unknown_baseline() {
        let mut p = ScanProgress {
            elapsed: Duration::from_secs(4),
            files_seen: 20,
            expected_items: Some(100),
            bytes_seen: 0,
            skipped_errors: 0,
            resumed_dirs: 0,
            current_path: String::new(),
        };
        assert_eq!(p.eta(), Some(Duration::from_secs(16)));
        assert_eq!(p.estimated_fraction(), Some(0.2));
        for n in [None, Some(0), Some(10), Some(20)] {
            p.expected_items = n;
            assert_eq!(p.estimated_fraction(), None);
            assert_eq!(p.eta(), None);
        }
        p.expected_items = Some(100);
        p.elapsed = Duration::from_millis(30);
        assert_eq!(p.eta(), None);
        p.files_seen = 0;
        p.elapsed = Duration::from_secs(3);
        assert_eq!(p.eta(), None);
    }
}
