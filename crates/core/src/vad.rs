//! Energy-based voice activity detection on 16 kHz mono audio.
use crate::types::SpeechSpan;

const RATE_PER_MS: u64 = 16;

#[derive(Debug, Clone, PartialEq)]
pub struct VadConfig {
    pub frame_ms: u64,
    pub threshold_db: f32,
    pub min_speech_ms: u64,
    pub hangover_ms: u64,
    pub pad_ms: u64,
    pub max_span_ms: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self { frame_ms: 30, threshold_db: -40.0, min_speech_ms: 250, hangover_ms: 300,
               pad_ms: 200, max_span_ms: 28_000 }
    }
}

/// Root mean square of the samples (0.0 for empty input).
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

pub fn detect_speech(samples: &[f32], cfg: &VadConfig) -> Vec<SpeechSpan> {
    let total_ms = samples.len() as u64 / RATE_PER_MS;
    let frame = (cfg.frame_ms * RATE_PER_MS) as usize;
    // 1. Runs of loud frames, in ms.
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for (i, f) in samples.chunks(frame).enumerate() {
        let db = 20.0 * rms(f).max(1e-9).log10();
        if db > cfg.threshold_db {
            let start = i as u64 * cfg.frame_ms;
            let end = (start + cfg.frame_ms).min(total_ms);
            match runs.last_mut() {
                Some(last) if start.saturating_sub(last.1) < cfg.hangover_ms => last.1 = end,
                _ => runs.push((start, end)),
            }
        }
    }
    // 2. Drop clicks, pad, merge overlaps.
    let mut padded: Vec<(u64, u64)> = Vec::new();
    for (s, e) in runs.into_iter().filter(|(s, e)| e - s >= cfg.min_speech_ms) {
        let (s, e) = (s.saturating_sub(cfg.pad_ms), (e + cfg.pad_ms).min(total_ms));
        match padded.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => padded.push((s, e)),
        }
    }
    // 3. Split spans longer than whisper's window.
    let mut out = Vec::new();
    for (mut s, e) in padded {
        while e - s > cfg.max_span_ms {
            out.push(SpeechSpan { start_ms: s, end_ms: s + cfg.max_span_ms });
            s += cfg.max_span_ms;
        }
        out.push(SpeechSpan { start_ms: s, end_ms: e });
    }
    out
}

/// Pack neighbouring speech spans into windows of at most `max_ms` (the gaps
/// between them included), so the speech model runs once per window instead of
/// once per span. whisper.cpp encodes a full 30 s window whatever the clip length.
pub fn pack_spans(spans: &[SpeechSpan], max_ms: u64) -> Vec<SpeechSpan> {
    let mut out: Vec<SpeechSpan> = Vec::new();
    for s in spans {
        match out.last_mut() {
            Some(w) if s.end_ms - w.start_ms <= max_ms => w.end_ms = s.end_ms,
            _ => out.push(*s),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silence(secs: f32) -> Vec<f32> {
        // deterministic noise at about -60 dBFS
        (0..(16_000.0 * secs) as usize)
            .map(|i| if i % 2 == 0 { 0.001 } else { -0.001 })
            .collect()
    }
    fn tone(secs: f32) -> Vec<f32> {
        (0..(16_000.0 * secs) as usize)
            .map(|i| 0.14 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin())
            .collect()
    }
    fn cat(parts: &[Vec<f32>]) -> Vec<f32> {
        parts.concat()
    }

    #[test]
    fn finds_single_burst() {
        let s = cat(&[silence(2.0), tone(1.0), silence(2.0)]);
        let spans = detect_speech(&s, &VadConfig::default());
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert!(spans[0].start_ms >= 1770 && spans[0].start_ms <= 2000, "{spans:?}");
        assert!(spans[0].end_ms >= 3000 && spans[0].end_ms <= 3200, "{spans:?}");
    }

    #[test]
    fn merges_short_gap() {
        let s = cat(&[silence(1.0), tone(1.0), silence(0.2), tone(1.0), silence(1.0)]);
        assert_eq!(detect_speech(&s, &VadConfig::default()).len(), 1);
    }

    #[test]
    fn drops_click() {
        let s = cat(&[silence(1.0), tone(0.1), silence(1.0)]);
        assert!(detect_speech(&s, &VadConfig::default()).is_empty());
    }

    #[test]
    fn splits_long_speech() {
        let spans = detect_speech(&tone(70.0), &VadConfig::default());
        assert_eq!(spans.len(), 3, "{spans:?}");
        for w in spans.windows(2) {
            assert_eq!(w[0].end_ms, w[1].start_ms);
        }
        assert!(spans.iter().all(|s| s.end_ms - s.start_ms <= 28_000));
    }

    #[test]
    fn all_silence_empty() {
        assert!(detect_speech(&silence(10.0), &VadConfig::default()).is_empty());
    }

    #[test]
    fn pack_spans_merges_up_to_max() {
        let sp = |a, b| SpeechSpan { start_ms: a, end_ms: b };
        let packed = pack_spans(&[sp(0, 3_000), sp(5_000, 9_000), sp(20_000, 27_000), sp(29_000, 31_000)], 28_000);
        assert_eq!(packed, vec![sp(0, 27_000), sp(29_000, 31_000)]);
    }

    #[test]
    fn pack_spans_keeps_long_span_alone() {
        let sp = |a, b| SpeechSpan { start_ms: a, end_ms: b };
        assert_eq!(pack_spans(&[sp(0, 28_000), sp(28_000, 30_000)], 28_000), vec![sp(0, 28_000), sp(28_000, 30_000)]);
        assert!(pack_spans(&[], 28_000).is_empty());
    }

    #[test]
    fn rms_of_constant() {
        assert!((rms(&[0.5, -0.5, 0.5]) - 0.5).abs() < 1e-6);
        assert_eq!(rms(&[]), 0.0);
    }
}
