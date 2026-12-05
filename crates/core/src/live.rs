//! Live preview degrade logic. The call and the recording come first; the live
//! preview steps down when transcription falls behind, and never steps back up
//! during a meeting.

/// Lag (audio not yet transcribed) that counts as "falling behind".
const LAG_LIMIT_MS: u64 = 10_000;
/// Consecutive slow reports before stepping down.
const SLOW_REPORTS: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveLevel {
    /// `small` model on both tracks.
    Small,
    /// `base` model on both tracks.
    Base,
    /// `base` model on the "Others" track only.
    BaseOthersOnly,
    Paused,
}

pub struct LiveScheduler {
    level: LiveLevel,
    slow: u32,
}

impl Default for LiveScheduler {
    fn default() -> Self { Self::new() }
}

impl LiveScheduler {
    pub fn new() -> Self {
        Self { level: LiveLevel::Small, slow: 0 }
    }

    pub fn level(&self) -> LiveLevel { self.level }

    /// Call after each processed chunk with the current lag.
    pub fn report(&mut self, lag_ms: u64) -> LiveLevel {
        if lag_ms > LAG_LIMIT_MS {
            self.slow += 1;
            if self.slow >= SLOW_REPORTS {
                self.slow = 0;
                self.level = match self.level {
                    LiveLevel::Small => LiveLevel::Base,
                    LiveLevel::Base => LiveLevel::BaseOthersOnly,
                    LiveLevel::BaseOthersOnly | LiveLevel::Paused => LiveLevel::Paused,
                };
            }
        } else {
            self.slow = 0;
        }
        self.level
    }

    pub fn status_text(&self) -> Option<&'static str> {
        (self.level == LiveLevel::Paused).then_some("Live preview paused, full transcript after Stop")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_small_when_keeping_up() {
        let mut s = LiveScheduler::new();
        for _ in 0..100 { assert_eq!(s.report(3_000), LiveLevel::Small); }
        assert_eq!(s.status_text(), None);
    }
    #[test]
    fn single_spike_does_not_degrade() {
        let mut s = LiveScheduler::new();
        s.report(12_000);
        assert_eq!(s.report(2_000), LiveLevel::Small);
        assert_eq!(s.report(12_000), LiveLevel::Small);
    }
    #[test]
    fn two_slow_reports_step_down() {
        let mut s = LiveScheduler::new();
        s.report(12_000);
        assert_eq!(s.report(12_000), LiveLevel::Base);
    }
    #[test]
    fn keeps_degrading_to_paused_and_stays() {
        let mut s = LiveScheduler::new();
        for _ in 0..6 { s.report(12_000); }
        assert_eq!(s.level(), LiveLevel::Paused);
        assert_eq!(s.report(0), LiveLevel::Paused);
        assert_eq!(s.status_text(), Some("Live preview paused, full transcript after Stop"));
    }
}
