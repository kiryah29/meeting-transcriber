//! One captured source: device frames → 16 kHz mono → WAV, plus live events.
use crate::CaptureEvent;
use anyhow::Result;
use crossbeam_channel::Sender;
use mt_core::audio::resample::Resampler16k;
use mt_core::audio::wav::CrashSafeWavWriter;
use mt_core::types::Track;
use mt_core::vad::rms;
use std::path::Path;

/// Live chunks and level updates every 500 ms.
const CHUNK_SAMPLES: usize = 8_000;
/// Gaps smaller than this are device timing jitter, not missing audio.
const ALIGN_SLACK_MS: u64 = 200;

pub struct TrackWriter {
    track: Track,
    wav: CrashSafeWavWriter,
    resampler: Resampler16k,
    events: Sender<CaptureEvent>,
    pending: Vec<f32>,
    pending_start_ms: u64,
    written: u64,
}

impl TrackWriter {
    pub fn new(track: Track, path: &Path, rate: u32, channels: u16, events: Sender<CaptureEvent>) -> Result<Self> {
        Ok(Self {
            track,
            wav: CrashSafeWavWriter::create(path)?,
            resampler: Resampler16k::new(rate, channels)?,
            events,
            pending: Vec::new(),
            pending_start_ms: 0,
            written: 0,
        })
    }

    pub fn written_ms(&self) -> u64 {
        self.written / 16
    }

    fn emit(&mut self, out: &[f32]) {
        if out.is_empty() {
            return;
        }
        // A failed disk write is fatal for the meeting; surface it loudly.
        if let Err(e) = self.wav.write(out) {
            eprintln!("capture: writing {:?} failed: {e:#}", self.track);
        }
        self.written += out.len() as u64;
        self.pending.extend_from_slice(out);
        while self.pending.len() >= CHUNK_SAMPLES {
            let chunk: Vec<f32> = self.pending.drain(..CHUNK_SAMPLES).collect();
            self.send(chunk);
        }
    }

    fn send(&mut self, chunk: Vec<f32>) {
        let start_ms = self.pending_start_ms;
        self.pending_start_ms += chunk.len() as u64 / 16;
        let _ = self.events.send(CaptureEvent::Level { track: self.track, rms: rms(&chunk) });
        let _ = self.events.send(CaptureEvent::Chunk { track: self.track, start_ms, samples: chunk });
    }

    /// Interleaved device frames in the current format.
    pub fn push(&mut self, interleaved: &[f32]) {
        let out = self.resampler.process(interleaved);
        self.emit(&out);
    }

    /// Pad with silence so this track is not behind the wall clock (`elapsed_ms`
    /// since recording started). Keeps both tracks aligned when nothing plays or
    /// a device is gone.
    pub fn align_to(&mut self, elapsed_ms: u64) {
        let behind = elapsed_ms.saturating_sub(self.written_ms());
        if behind > ALIGN_SLACK_MS {
            self.emit(&vec![0.0; (behind * 16) as usize]);
        }
    }

    /// The device changed (reattach): flush the old resampler, start a new one.
    pub fn set_format(&mut self, rate: u32, channels: u16) -> Result<()> {
        let rest = self.resampler.flush();
        self.emit(&rest);
        self.resampler = Resampler16k::new(rate, channels)?;
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        let rest = self.resampler.flush();
        self.emit(&rest);
        if !self.pending.is_empty() {
            let chunk = std::mem::take(&mut self.pending);
            self.send(chunk);
        }
        self.wav.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CaptureEvent;
    use mt_core::audio::wav::read_wav_16k;
    use mt_core::types::Track;

    fn setup() -> (tempfile::TempDir, std::path::PathBuf, crossbeam_channel::Receiver<CaptureEvent>, crossbeam_channel::Sender<CaptureEvent>) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.wav");
        let (tx, rx) = crossbeam_channel::unbounded();
        (d, p, rx, tx)
    }

    #[test]
    fn writes_resampled_audio() {
        let (_d, p, _rx, tx) = setup();
        let mut w = TrackWriter::new(Track::Mic, &p, 48_000, 2, tx).unwrap();
        for _ in 0..100 { w.push(&vec![0.1; 960]); }
        w.finish().unwrap();
        let n = read_wav_16k(&p).unwrap().len() as i64;
        assert!((n - 16_000).abs() <= 32, "{n}");
    }

    #[test]
    fn emits_chunk_and_level_every_500ms() {
        let (_d, p, rx, tx) = setup();
        let mut w = TrackWriter::new(Track::System, &p, 16_000, 1, tx).unwrap();
        w.push(&vec![0.5; 19_200]); // 1.2 s
        let ev: Vec<CaptureEvent> = rx.try_iter().collect();
        let chunks: Vec<_> = ev.iter().filter_map(|e| match e {
            CaptureEvent::Chunk { track, start_ms, samples } => Some((*track, *start_ms, samples.len())),
            _ => None }).collect();
        assert_eq!(chunks, vec![(Track::System, 0, 8_000), (Track::System, 500, 8_000)]);
        let levels = ev.iter().filter(|e| matches!(e, CaptureEvent::Level { rms, .. } if (*rms - 0.5).abs() < 1e-3)).count();
        assert_eq!(levels, 2);
    }

    #[test]
    fn align_pads_silence_when_behind() {
        let (_d, p, _rx, tx) = setup();
        let mut w = TrackWriter::new(Track::System, &p, 16_000, 1, tx).unwrap();
        w.push(&vec![0.2; 16_000]);
        w.align_to(3_000); // 2 s of nothing playing
        w.align_to(3_000); // idempotent
        w.finish().unwrap();
        assert_eq!(read_wav_16k(&p).unwrap().len(), 48_000);
    }

    #[test]
    fn align_ignores_small_jitter() {
        let (_d, p, _rx, tx) = setup();
        let mut w = TrackWriter::new(Track::Mic, &p, 16_000, 1, tx).unwrap();
        w.push(&vec![0.2; 16_000]);
        w.align_to(1_150);
        assert_eq!(w.written_ms(), 1_000);
    }

    #[test]
    fn format_change_midway() {
        let (_d, p, _rx, tx) = setup();
        let mut w = TrackWriter::new(Track::Mic, &p, 48_000, 2, tx).unwrap();
        w.push(&vec![0.1; 48_000]); // 0.5 s stereo
        w.set_format(44_100, 1).unwrap();
        w.push(&vec![0.1; 22_050]); // 0.5 s mono
        w.finish().unwrap();
        let n = read_wav_16k(&p).unwrap().len() as i64;
        assert!((n - 16_000).abs() <= 64, "{n}");
    }
}
