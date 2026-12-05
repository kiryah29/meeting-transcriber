//! Mic + system-audio (loopback) capture to crash-safe WAV files.
//! `track` is platform independent and unit-tested; `wasapi_capture` is the
//! Windows glue around it.
pub mod track;

#[cfg(windows)]
mod wasapi_capture;
#[cfg(windows)]
pub use wasapi_capture::{start_capture, CaptureHandle, Source};

use mt_core::types::Track;

#[derive(Debug, Clone, PartialEq)]
pub enum CaptureEvent {
    Level { track: Track, rms: f32 },
    Chunk { track: Track, start_ms: u64, samples: Vec<f32> },
    DeviceLost { track: Track },
    Reattached { track: Track },
}
