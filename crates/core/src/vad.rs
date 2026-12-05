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
    fn rms_of_constant() {
        assert!((rms(&[0.5, -0.5, 0.5]) - 0.5).abs() < 1e-6);
        assert_eq!(rms(&[]), 0.0);
    }
}
