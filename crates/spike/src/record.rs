//! `mt-spike record`: capture + live preview. Windows only.
//! With `--json` every line on stdout is an `Event`, and a `stop` line on stdin
//! (or stdin closing) ends the recording; Ctrl+C works in both modes.
//! NOTE: not yet compiled on Windows (see ledger).
use anyhow::Result;
use mt_capture::{start_capture, CaptureEvent, Source};
use mt_core::engine::Transcriber;
use mt_core::events::Event;
use mt_core::live::{LiveBuffer, LiveLevel, LiveScheduler};
use mt_core::meeting::MeetingDir;
use mt_core::transcript::cleanup::clean_text;
use mt_core::types::{Language, Segment, Track};
use mt_engines::WhisperTranscriber;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Live preview output: JSON events or readable lines.
struct Out {
    json: bool,
}

impl Out {
    fn live(&self, track: Track, start_ms: u64, text: &str) {
        if self.json {
            Event::Live { track: track.label().into(), start_ms, text: text.into() }.emit();
        } else {
            let t = start_ms / 1000;
            println!("[{:02}:{:02}] {}: {}", t / 60, t % 60, track.label(), text);
        }
    }
    fn level(&self, track: Track, rms: f32) {
        if self.json {
            Event::Level { track: track.label().into(), rms }.emit();
        }
    }
    fn device(&self, track: Track, lost: bool) {
        if self.json {
            Event::Device { track: track.label().into(), state: if lost { "lost" } else { "back" }.into() }.emit();
        } else {
            println!("! {} device {}", track.label(), if lost { "lost" } else { "back" });
        }
    }
    fn live_level(&self, level: LiveLevel, note: Option<&str>) {
        if self.json {
            Event::LiveLevel { level: format!("{level:?}"), note: note.map(str::to_string) }.emit();
        } else {
            println!("! live preview now {level:?}{}", note.map(|n| format!(" — {n}")).unwrap_or_default());
        }
    }
}

struct Live<'a> {
    small: &'a WhisperTranscriber,
    base: Option<&'a WhisperTranscriber>,
    lang: Language,
    dir: &'a MeetingDir,
    out: &'a Out,
}

impl Live<'_> {
    /// Transcribe one clip, print it and append it to live.jsonl. Returns the clip end.
    fn clip(&self, level: LiveLevel, track: Track, start_ms: u64, clip: &[f32]) -> u64 {
        let end_ms = start_ms + clip.len() as u64 / 16;
        let model: &dyn Transcriber = match (level, self.base) {
            (LiveLevel::Small, _) | (_, None) => self.small,
            (_, Some(b)) => b,
        };
        if let Ok(t) = model.transcribe(clip, self.lang) {
            let text = clean_text(&t.text());
            if !text.is_empty() {
                self.out.live(track, start_ms, &text);
                let seg = Segment { track, start_ms, end_ms, text, lang: t.lang, rms: mt_core::vad::rms(clip) };
                let _ = self.dir.append_live(&seg);
            }
        }
        end_ms
    }
}

pub fn run(root: &Path, title: &str, live_model: &Path, base_model: Option<&Path>, lang: Language, json: bool) -> Result<()> {
    mt_engines::lower_process_priority();
    let threads = (mt_engines::default_threads() / 2).max(1);
    let small = WhisperTranscriber::load(live_model, threads)?.with_short_clip_ctx();
    let base = base_model
        .map(|p| WhisperTranscriber::load(p, threads).map(|w| w.with_short_clip_ctx()))
        .transpose()?;

    std::fs::create_dir_all(root)?;
    let dir = MeetingDir::create(root, chrono::Local::now().naive_local(), title)?;
    let (tx, rx) = crossbeam_channel::unbounded();
    let t0 = Instant::now();
    let capture = start_capture(Source::Mic { device_id: None }, Source::Loopback { device_id: None },
                                &dir.mic_wav(), &dir.system_wav(), tx)?;
    let stop = Arc::new(AtomicBool::new(false));
    {
        let s = stop.clone();
        ctrlc::set_handler(move || s.store(true, Ordering::SeqCst))?;
    }
    if json {
        let s = stop.clone();
        std::thread::spawn(move || {
            mt_spike::stop_requested(std::io::stdin().lock());
            s.store(true, Ordering::SeqCst);
        });
        Event::Recording { dir: dir.path().display().to_string() }.emit();
    } else {
        println!("Recording to {} — press Ctrl+C to stop.", dir.path().display());
    }

    let live_dir = dir.clone();
    let live = std::thread::spawn(move || {
        let out = Out { json };
        let live = Live { small: &small, base: base.as_ref(), lang, dir: &live_dir, out: &out };
        let mut sched = LiveScheduler::new();
        let (mut mic_buf, mut sys_buf) = (LiveBuffer::new(), LiveBuffer::new());
        for ev in rx.iter() {
            let (track, start_ms, samples) = match ev {
                CaptureEvent::Chunk { track, start_ms, samples } => (track, start_ms, samples),
                CaptureEvent::Level { track, rms } => { out.level(track, rms); continue }
                CaptureEvent::DeviceLost { track } => { out.device(track, true); continue }
                CaptureEvent::Reattached { track } => { out.device(track, false); continue }
            };
            let buf = if track == Track::Mic { &mut mic_buf } else { &mut sys_buf };
            let Some((clip_start, clip)) = buf.push(start_ms, &samples) else { continue };
            let level = sched.level();
            if level == LiveLevel::Paused || (level == LiveLevel::BaseOthersOnly && track == Track::Mic) {
                continue;
            }
            let end_ms = live.clip(level, track, clip_start, &clip);
            let lag = (t0.elapsed().as_millis() as u64).saturating_sub(end_ms);
            let before = sched.level();
            if sched.report(lag) != before {
                out.live_level(sched.level(), sched.status_text());
            }
        }
        // Capture has stopped: transcribe what's left in each buffer.
        let level = sched.level();
        if level != LiveLevel::Paused {
            for (track, buf) in [(Track::Mic, &mut mic_buf), (Track::System, &mut sys_buf)] {
                if level == LiveLevel::BaseOthersOnly && track == Track::Mic {
                    continue;
                }
                if let Some((start, clip)) = buf.take() {
                    live.clip(level, track, start, &clip);
                }
            }
        }
    });

    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
    capture.stop()?;
    let _ = live.join();
    if json {
        Event::Saved { dir: dir.path().display().to_string() }.emit();
    } else {
        println!("Saved {}. Next: mt-spike finalize \"{}\" --stt-model … --llm-model …",
                 dir.path().display(), dir.path().display());
    }
    Ok(())
}
