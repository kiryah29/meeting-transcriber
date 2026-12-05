//! `mt-spike record`: capture + live preview. Windows only.
//! NOTE: not yet compiled on Windows (see ledger).
use anyhow::Result;
use mt_capture::{start_capture, CaptureEvent, Source};
use mt_core::engine::Transcriber;
use mt_core::live::{LiveBuffer, LiveLevel, LiveScheduler};
use mt_core::meeting::MeetingDir;
use mt_core::transcript::cleanup::clean_text;
use mt_core::types::{Language, Segment, Track};
use mt_engines::WhisperTranscriber;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn run(root: &Path, title: &str, live_model: &Path, base_model: Option<&Path>, lang: Language) -> Result<()> {
    mt_engines::lower_process_priority();
    let threads = (mt_engines::default_threads() / 2).max(1);
    let small = WhisperTranscriber::load(live_model, threads)?.with_short_clip_ctx();
    let base = base_model.map(|p| WhisperTranscriber::load(p, threads).map(|w| w.with_short_clip_ctx())).transpose()?;

    std::fs::create_dir_all(root)?;
    let dir = MeetingDir::create(root, chrono::Local::now().naive_local(), title)?;
    let (tx, rx) = crossbeam_channel::unbounded();
    let t0 = Instant::now();
    let capture = start_capture(Source::Mic { device_id: None }, Source::Loopback { device_id: None },
                                &dir.mic_wav(), &dir.system_wav(), tx)?;
    let stop = Arc::new(AtomicBool::new(false));
    { let s = stop.clone(); ctrlc::set_handler(move || s.store(true, Ordering::SeqCst))?; }
    println!("Recording to {} — press Ctrl+C to stop.", dir.path().display());

    let live_dir = dir.clone();
    let live = std::thread::spawn(move || {
        let mut sched = LiveScheduler::new();
        let (mut mic_buf, mut sys_buf) = (LiveBuffer::new(), LiveBuffer::new());
        for ev in rx.iter() {
            let (track, start_ms, samples) = match ev {
                CaptureEvent::Chunk { track, start_ms, samples } => (track, start_ms, samples),
                CaptureEvent::DeviceLost { track } => { println!("! {} device lost", track.label()); continue }
                CaptureEvent::Reattached { track } => { println!("! {} device back", track.label()); continue }
                CaptureEvent::Level { .. } => continue,
            };
            let buf = if track == Track::Mic { &mut mic_buf } else { &mut sys_buf };
            let Some((clip_start, clip)) = buf.push(start_ms, &samples) else { continue };
            let level = sched.level();
            let skip = level == LiveLevel::Paused || (level == LiveLevel::BaseOthersOnly && track == Track::Mic);
            if skip { continue }
            let model: &dyn Transcriber = match (&level, &base) {
                (LiveLevel::Small, _) | (_, None) => &small,
                (_, Some(b)) => b,
            };
            let end_ms = clip_start + clip.len() as u64 / 16;
            if let Ok(t) = model.transcribe(&clip, lang) {
                let (text, lang_code) = (clean_text(&t.text()), t.lang);
                if !text.is_empty() {
                    let t = clip_start / 1000;
                    println!("[{:02}:{:02}] {}: {}", t / 60, t % 60, track.label(), text);
                    let seg = Segment { track, start_ms: clip_start, end_ms, text, lang: lang_code,
                                        rms: mt_core::vad::rms(&clip) };
                    let _ = live_dir.append_live(&seg);
                }
            }
            let lag = (t0.elapsed().as_millis() as u64).saturating_sub(end_ms);
            let before = sched.level();
            if sched.report(lag) != before {
                println!("! live preview now {:?}{}", sched.level(),
                         sched.status_text().map(|s| format!(" — {s}")).unwrap_or_default());
            }
        }
    });

    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
    capture.stop()?;
    let _ = live.join();
    println!("Saved {}. Next: mt-spike finalize \"{}\" --stt-model … --llm-model …",
             dir.path().display(), dir.path().display());
    Ok(())
}
