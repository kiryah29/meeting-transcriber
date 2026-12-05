//! Streaming conversion of any device format to 16 kHz mono f32.
use anyhow::Result;
use rubato::{FftFixedIn, Resampler};

const OUT_RATE: usize = 16_000;

pub struct Resampler16k {
    channels: usize,
    inner: Option<FftFixedIn<f32>>,
    pending: Vec<f32>,
    /// Output samples still to drop at the start (the resampler's delay).
    skip: usize,
    frames_in: u64,
    frames_out: u64,
    in_rate: usize,
}

impl Resampler16k {
    pub fn new(in_rate: u32, in_channels: u16) -> Result<Self> {
        let in_rate = in_rate as usize;
        let inner = if in_rate == OUT_RATE {
            None
        } else {
            Some(FftFixedIn::<f32>::new(in_rate, OUT_RATE, 1024, 2, 1)?)
        };
        let skip = inner.as_ref().map(|r| r.output_delay()).unwrap_or(0);
        Ok(Self { channels: in_channels.max(1) as usize, inner, pending: Vec::new(), skip,
                  frames_in: 0, frames_out: 0, in_rate })
    }

    fn emit(&mut self, mut out: Vec<f32>) -> Vec<f32> {
        let drop = self.skip.min(out.len());
        self.skip -= drop;
        out.drain(..drop);
        self.frames_out += out.len() as u64;
        out
    }

    /// Feed interleaved samples; returns whatever 16 kHz mono output is ready.
    pub fn process(&mut self, interleaved: &[f32]) -> Vec<f32> {
        let mono: Vec<f32> = interleaved
            .chunks_exact(self.channels)
            .map(|f| f.iter().sum::<f32>() / self.channels as f32)
            .collect();
        self.frames_in += mono.len() as u64;
        let Some(r) = self.inner.as_mut() else {
            self.frames_out += mono.len() as u64;
            return mono;
        };
        self.pending.extend(mono);
        let mut out = Vec::new();
        while self.pending.len() >= r.input_frames_next() {
            let n = r.input_frames_next();
            let chunk: Vec<f32> = self.pending.drain(..n).collect();
            if let Ok(mut o) = r.process(&[chunk], None) {
                out.append(&mut o[0]);
            }
        }
        self.emit(out)
    }

    /// Push out buffered audio at the end of a stream.
    pub fn flush(&mut self) -> Vec<f32> {
        let Some(r) = self.inner.as_mut() else { return Vec::new() };
        let expected = self.frames_in * OUT_RATE as u64 / self.in_rate as u64;
        let mut out = Vec::new();
        let rest = std::mem::take(&mut self.pending);
        if let Ok(mut o) = r.process_partial(Some(&[rest]), None) {
            out.append(&mut o[0]);
        }
        let mut out = self.emit(out);
        while self.frames_out < expected {
            let Ok(mut o) = self.inner.as_mut().unwrap().process_partial::<Vec<f32>>(None, None) else { break };
            if o[0].is_empty() { break; }
            let more = self.emit(std::mem::take(&mut o[0]));
            out.extend(more);
        }
        let excess = self.frames_out.saturating_sub(expected) as usize;
        out.truncate(out.len().saturating_sub(excess));
        self.frames_out -= excess as u64;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_48k_to_mono_16k_length() {
        let mut r = Resampler16k::new(48_000, 2).unwrap();
        let chunk: Vec<f32> = (0..480 * 2).map(|i| ((i / 2) as f32 * 0.01).sin() * 0.3).collect();
        let mut out = Vec::new();
        for _ in 0..100 {
            out.extend(r.process(&chunk));
        }
        out.extend(r.flush());
        assert!((out.len() as i64 - 16_000).abs() <= 32, "len {}", out.len());
    }

    #[test]
    fn downmix_averages_channels() {
        let mut r = Resampler16k::new(48_000, 2).unwrap();
        let chunk: Vec<f32> = (0..4800).map(|i| if i % 2 == 0 { 0.5 } else { -0.5 }).collect();
        let mut out = r.process(&chunk);
        out.extend(r.flush());
        assert!(out.iter().all(|s| s.abs() < 1e-3));
    }

    #[test]
    fn passthrough_16k_mono() {
        let mut r = Resampler16k::new(16_000, 1).unwrap();
        let input: Vec<f32> = (0..1000).map(|i| i as f32 / 1000.0).collect();
        let mut out = r.process(&input);
        out.extend(r.flush());
        assert_eq!(out, input);
    }
}
