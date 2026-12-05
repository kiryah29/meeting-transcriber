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

#[cfg(test)]
mod buffer_tests {
    use super::*;

    fn loud(ms: u64) -> Vec<f32> { vec![0.2; (ms * 16) as usize] }
    fn quiet(ms: u64) -> Vec<f32> { vec![0.0; (ms * 16) as usize] }

    #[test]
    fn waits_until_enough_audio() {
        let mut b = LiveBuffer::new();
        assert!(b.push(0, &loud(500)).is_none());
        assert!(b.push(500, &loud(500)).is_none());
    }

    #[test]
    fn cuts_at_pause_after_one_second() {
        let mut b = LiveBuffer::new();
        b.push(0, &loud(500));
        b.push(500, &loud(500));
        let (start, clip) = b.push(1000, &quiet(500)).expect("clip at pause");
        assert_eq!(start, 0);
        assert_eq!(clip.len(), 16 * 1500);
        assert_eq!(b.buffered_ms(), 0);
    }

    #[test]
    fn cuts_at_five_seconds_without_pause() {
        let mut b = LiveBuffer::new();
        let mut got = None;
        for i in 0..10 {
            if let Some(c) = b.push(i * 500, &loud(500)) { got = Some((i, c)); break; }
        }
        let (i, (start, clip)) = got.unwrap();
        assert_eq!(i, 9);
        assert_eq!((start, clip.len()), (0, 16 * 5000));
    }

    #[test]
    fn pure_silence_is_dropped_not_returned() {
        let mut b = LiveBuffer::new();
        for i in 0..20 { assert!(b.push(i * 500, &quiet(500)).is_none()); }
        assert_eq!(b.buffered_ms(), 0);
    }

    #[test]
    fn next_clip_starts_where_previous_ended() {
        let mut b = LiveBuffer::new();
        b.push(0, &loud(1000));
        b.push(1000, &quiet(500));
        b.push(1500, &loud(1000));
        let (start, _) = b.push(2500, &quiet(500)).unwrap();
        assert_eq!(start, 1500);
    }
}

/// Silence level for live cutting (≈ −40 dBFS, same as the VAD threshold).
const SILENT_RMS: f32 = 0.01;
const CLIP_MIN_MS: u64 = 1_000;
const CLIP_MAX_MS: u64 = 5_000;
const PAUSE_MS: u64 = 500;

/// Collects 500 ms capture chunks of one track into clips for the live preview:
/// a clip is cut at a pause (≥ 1 s of audio, last 500 ms silent) or at 5 s.
/// Leading silence is dropped.
#[derive(Default)]
pub struct LiveBuffer {
    buf: Vec<f32>,
    start_ms: u64,
}

impl LiveBuffer {
    pub fn new() -> Self { Self::default() }

    pub fn buffered_ms(&self) -> u64 { self.buf.len() as u64 / 16 }

    /// Whatever is buffered (at Stop), leaving the buffer empty.
    pub fn take(&mut self) -> Option<(u64, Vec<f32>)> {
        (!self.buf.is_empty()).then(|| (self.start_ms, std::mem::take(&mut self.buf)))
    }

    /// Returns `(start_ms, clip)` when a clip is ready.
    pub fn push(&mut self, start_ms: u64, samples: &[f32]) -> Option<(u64, Vec<f32>)> {
        if self.buf.is_empty() {
            if crate::vad::rms(samples) < SILENT_RMS {
                return None;
            }
            self.start_ms = start_ms;
        }
        self.buf.extend_from_slice(samples);
        let len = self.buffered_ms();
        let tail = &self.buf[self.buf.len().saturating_sub((PAUSE_MS * 16) as usize)..];
        let paused = len >= CLIP_MIN_MS && crate::vad::rms(tail) < SILENT_RMS;
        (paused || len >= CLIP_MAX_MS).then(|| (self.start_ms, std::mem::take(&mut self.buf)))
    }
}

#[cfg(test)]
mod take_tests {
    use super::*;

    #[test]
    fn take_returns_rest_and_empties() {
        let mut b = LiveBuffer::new();
        assert!(b.push(2_000, &vec![0.2; 16 * 700]).is_none());
        let (start, clip) = b.take().unwrap();
        assert_eq!((start, clip.len()), (2_000, 16 * 700));
        assert!(b.take().is_none());
    }
}
