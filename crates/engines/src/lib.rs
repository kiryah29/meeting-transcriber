//! whisper.cpp behind mt-core's `Transcriber` trait, plus process helpers.
//! llama.cpp lives in the separate mt-llm-worker binary: both libraries bundle
//! their own ggml and cannot be linked into one executable.
mod whisper;

pub use whisper::WhisperTranscriber;

/// Inference threads: cores − 2 (room for the call app), at least 2.
pub fn default_threads() -> u32 {
    let cores = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(2);
    cores.saturating_sub(2).max(2)
}

/// Lower this process to below-normal priority so inference never starves the
/// call app. Audio capture threads raise themselves to time-critical, which still
/// outranks everything in a below-normal process. No-op off Windows.
pub fn lower_process_priority() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS};
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    }
}
