//! Windows glue: WASAPI shared-mode capture of a microphone and of the default
//! output device in loopback mode, one time-critical thread per source.
//! NOTE: written against wasapi 0.19 but not yet compiled on Windows (see ledger).
use crate::track::TrackWriter;
use crate::CaptureEvent;
use anyhow::{anyhow, Context, Result};
use crossbeam_channel::Sender;
use mt_core::types::Track;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wasapi::{AudioCaptureClient, AudioClient, Device, DeviceCollection, Direction, SampleType, StreamMode, WaveFormat};

/// Windows converts every device to this format for us (autoconvert).
const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
/// 2 s device buffer: a disk or antivirus stall on the capture thread shorter than
/// this loses nothing (polling mode, so no latency cost).
const BUFFER_HNS: i64 = 20_000_000;
const BYTES_PER_FRAME: usize = 4 * CHANNELS as usize;
const POLL: Duration = Duration::from_millis(10);
const REATTACH_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub enum Source {
    Mic { device_id: Option<String> },
    Loopback { device_id: Option<String> },
}

impl Source {
    fn direction(&self) -> Direction {
        match self { Source::Mic { .. } => Direction::Capture, Source::Loopback { .. } => Direction::Render }
    }
    fn device_id(&self) -> Option<&str> {
        match self { Source::Mic { device_id } | Source::Loopback { device_id } => device_id.as_deref() }
    }
}

pub struct CaptureHandle {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<Result<()>>>,
}

impl CaptureHandle {
    pub fn stop(self) -> Result<()> {
        self.stop.store(true, Ordering::SeqCst);
        // Join every thread before reporting, so one failed track never leaves
        // the other one unfinished.
        let mut first_err = None;
        for t in self.threads {
            let r = t.join().map_err(|_| anyhow!("capture thread panicked")).and_then(|r| r);
            if let Err(e) = r {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }
}

pub fn start_capture(mic: Source, system: Source, mic_wav: &Path, system_wav: &Path,
                     events: Sender<CaptureEvent>) -> Result<CaptureHandle> {
    let stop = Arc::new(AtomicBool::new(false));
    let t0 = Instant::now();
    let mut threads = Vec::new();
    for (track, src, path) in [(Track::Mic, mic, mic_wav.to_path_buf()), (Track::System, system, system_wav.to_path_buf())] {
        let (stop, events) = (stop.clone(), events.clone());
        threads.push(std::thread::Builder::new()
            .name(format!("capture-{}", track.label()))
            .spawn(move || run(track, src, path, events, stop, t0))?);
    }
    Ok(CaptureHandle { stop, threads })
}

fn raise_thread_priority() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
}

/// The requested device, or the current default if it is gone or none was chosen.
fn find_device(src: &Source) -> Result<Device> {
    let dir = src.direction();
    if let Some(id) = src.device_id() {
        let all = DeviceCollection::new(&dir)?;
        for i in 0..all.get_nbr_devices()? {
            let d = all.get_device_at_index(i)?;
            if d.get_id().ok().as_deref() == Some(id) {
                return Ok(d);
            }
        }
    }
    Ok(wasapi::get_default_device(&dir)?)
}

fn open(src: &Source) -> Result<(AudioClient, AudioCaptureClient)> {
    let device = find_device(src)?;
    let mut client = device.get_iaudioclient()?;
    let fmt = WaveFormat::new(32, 32, &SampleType::Float, RATE as usize, CHANNELS as usize, None);
    // Capture direction on a render device = loopback.
    client.initialize_client(&fmt, &Direction::Capture,
                             &StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: BUFFER_HNS })?;
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;
    Ok((client, capture))
}

/// Read everything the device has buffered. Err = device lost.
/// Uses `read_from_device` (errors propagate) rather than `read_from_device_to_deque`,
/// which unwraps ReleaseBuffer and panics when a device disappears mid-read.
fn drain(capture: &AudioCaptureClient, bytes: &mut Vec<u8>, out: &mut Vec<f32>) -> Result<()> {
    out.clear();
    while let Some(frames) = capture.get_next_packet_size()? {
        if frames == 0 {
            break;
        }
        bytes.resize(frames as usize * BYTES_PER_FRAME, 0);
        let (read, _info) = capture.read_from_device(bytes)?;
        let n = read as usize * BYTES_PER_FRAME;
        out.extend(bytes[..n].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
    }
    Ok(())
}

fn run(track: Track, src: Source, path: PathBuf, events: Sender<CaptureEvent>,
       stop: Arc<AtomicBool>, t0: Instant) -> Result<()> {
    let _ = wasapi::initialize_mta();
    raise_thread_priority();
    let mut writer = TrackWriter::new(track, &path, RATE, CHANNELS, events.clone())
        .with_context(|| format!("open {}", path.display()))?;
    let mut bytes = Vec::new();
    let mut samples = Vec::new();
    let mut lost = false;
    let mut last_try = Instant::now() - REATTACH_EVERY;

    while !stop.load(Ordering::SeqCst) {
        // (Re)connect.
        let (client, capture) = match open(&src) {
            Ok(c) => c,
            Err(_) => {
                if !lost {
                    lost = true;
                    let _ = events.send(CaptureEvent::DeviceLost { track });
                }
                while !stop.load(Ordering::SeqCst) && last_try.elapsed() < REATTACH_EVERY {
                    writer.align_to(t0.elapsed().as_millis() as u64);
                    std::thread::sleep(Duration::from_millis(100));
                }
                last_try = Instant::now();
                continue;
            }
        };
        if lost {
            lost = false;
            let _ = events.send(CaptureEvent::Reattached { track });
        }
        // Capture until stopped or the device disappears.
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(POLL);
            if drain(&capture, &mut bytes, &mut samples).is_err() {
                bytes.clear();
                lost = true;
                let _ = events.send(CaptureEvent::DeviceLost { track });
                break;
            }
            writer.push(&samples);
            writer.align_to(t0.elapsed().as_millis() as u64);
        }
        let _ = client.stop_stream();
    }
    writer.finish()
}
