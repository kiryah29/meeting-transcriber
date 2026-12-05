//! Crash-safe 16 kHz mono 16-bit PCM WAV writing and recovery.
use anyhow::{bail, Context, Result};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

pub const SAMPLE_RATE: u32 = 16_000;
const HEADER_LEN: u64 = 44;
/// Rewrite header sizes every 2 s of audio.
const HEADER_EVERY: u64 = 2 * SAMPLE_RATE as u64;

pub struct CrashSafeWavWriter {
    out: BufWriter<File>,
    samples: u64,
    since_header: u64,
}

fn header(data_bytes: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    let byte_rate = SAMPLE_RATE * 2;
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
    h[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    h[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes()); // block align
    h[34..36].copy_from_slice(&16u16.to_le_bytes()); // bits
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    h
}

fn write_header(f: &mut File, data_bytes: u64) -> Result<()> {
    let pos = f.stream_position()?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&header(data_bytes.min(u32::MAX as u64 - 36) as u32))?;
    f.seek(SeekFrom::Start(pos))?;
    f.flush()?;
    Ok(())
}

impl CrashSafeWavWriter {
    pub fn create(path: &Path) -> Result<Self> {
        let mut f = File::create(path).with_context(|| format!("create {}", path.display()))?;
        f.write_all(&header(0))?;
        f.flush()?;
        Ok(Self { out: BufWriter::new(f), samples: 0, since_header: 0 })
    }

    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        for &s in samples {
            let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            self.out.write_all(&v.to_le_bytes())?;
        }
        self.samples += samples.len() as u64;
        self.since_header += samples.len() as u64;
        if self.since_header >= HEADER_EVERY {
            self.sync_header()?;
        }
        Ok(())
    }

    fn sync_header(&mut self) -> Result<()> {
        self.out.flush()?;
        write_header(self.out.get_mut(), self.samples * 2)?;
        self.since_header = 0;
        Ok(())
    }

    pub fn samples_written(&self) -> u64 {
        self.samples
    }

    pub fn finish(mut self) -> Result<()> {
        self.sync_header()?;
        self.out.get_ref().sync_all()?;
        Ok(())
    }
}

/// Fix RIFF/data sizes from the file length. Returns the number of samples.
pub fn repair_wav(path: &Path) -> Result<u64> {
    let mut f = OpenOptions::new().read(true).write(true).open(path)
        .with_context(|| format!("open {}", path.display()))?;
    let len = f.metadata()?.len();
    if len < HEADER_LEN {
        bail!("{} too short to be a WAV file", path.display());
    }
    let data = (len - HEADER_LEN) / 2 * 2;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&header(data.min(u32::MAX as u64 - 36) as u32))?;
    f.sync_all()?;
    Ok(data / 2)
}

/// Read a 16 kHz mono WAV into f32 samples in [-1, 1].
pub fn read_wav_16k(path: &Path) -> Result<Vec<f32>> {
    let mut r = hound::WavReader::open(path).with_context(|| format!("read {}", path.display()))?;
    let spec = r.spec();
    if spec.sample_rate != SAMPLE_RATE || spec.channels != 1 || spec.bits_per_sample != 16 {
        bail!("{}: expected 16 kHz mono 16-bit, got {:?}", path.display(), spec);
    }
    r.samples::<i16>()
        .map(|s| Ok(s? as f32 / i16::MAX as f32))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};

    fn sine(secs: f32) -> Vec<f32> {
        let n = (16_000.0 * secs) as usize;
        (0..n)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin())
            .collect()
    }

    #[test]
    fn roundtrip_writes_and_reads() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.wav");
        let input = sine(1.0);
        let mut w = CrashSafeWavWriter::create(&p).unwrap();
        w.write(&input).unwrap();
        w.finish().unwrap();
        let out = read_wav_16k(&p).unwrap();
        assert_eq!(out.len(), 16_000);
        let max = input.iter().zip(&out).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(max < 1e-3, "max diff {max}");
    }

    #[test]
    fn repair_after_kill() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("b.wav");
        let mut w = CrashSafeWavWriter::create(&p).unwrap();
        w.write(&sine(3.0)).unwrap();
        std::mem::forget(w);
        let mut f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.seek(SeekFrom::Start(4)).unwrap();
        f.write_all(&[0; 4]).unwrap();
        f.seek(SeekFrom::Start(40)).unwrap();
        f.write_all(&[0; 4]).unwrap();
        drop(f);
        assert_eq!(repair_wav(&p).unwrap(), 48_000);
        assert_eq!(read_wav_16k(&p).unwrap().len(), 48_000);
    }

    #[test]
    fn clamps_out_of_range() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.wav");
        let mut w = CrashSafeWavWriter::create(&p).unwrap();
        w.write(&[2.0, -2.0]).unwrap();
        w.finish().unwrap();
        let out = read_wav_16k(&p).unwrap();
        assert!((out[0] - 1.0).abs() < 1e-3 && (out[1] + 1.0).abs() < 1e-3, "{out:?}");
    }
}
