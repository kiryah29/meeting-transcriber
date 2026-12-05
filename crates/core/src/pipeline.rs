//! After Stop: final transcription of both tracks, merge, cleanup, summary, meeting.md.
use crate::audio::wav::{read_wav_16k, repair_wav};
use crate::engine::{Llm, Transcriber};
use crate::markdown::{render_meeting_md, MeetingMeta, SummaryState};
use crate::meeting::MeetingDir;
use crate::summary::summarize;
use crate::transcript::{cleanup::clean_text, merge::merge_tracks, render::render_transcript_lines};
use crate::types::{Language, Progress, Segment, SpeechSpan, Track};
use crate::vad::{detect_speech, pack_spans, rms, VadConfig};
use anyhow::{Context, Result};
use chrono::NaiveDateTime;
use std::collections::HashMap;
use std::path::Path;

/// Meetings with less speech than this get "No speech detected." and no LLM call.
const MIN_SPEECH_MS: u64 = 5_000;
/// A second language at or above this share of speech makes the meeting "mixed".
const MIXED_SHARE: f64 = 0.25;

pub struct FinalizeConfig {
    pub language: Language,
    pub vad: VadConfig,
    pub title: String,
    pub started: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinalizeOutcome {
    Complete,
    SummaryFailed,
    NoSpeech,
    DraftOnly,
}

fn load_track(path: &Path) -> Result<Vec<f32>> {
    // Missing, or killed before the header was written: an empty track.
    match std::fs::metadata(path) {
        Ok(m) if m.len() > 44 => {}
        _ => return Ok(Vec::new()),
    }
    repair_wav(path)?;
    read_wav_16k(path)
}

/// Language by total speech duration: "nl", "en" or "mixed". Empty input → "en".
pub fn dominant_language(durations: &[(&str, u64)]) -> String {
    let mut by: HashMap<&str, u64> = HashMap::new();
    for (l, d) in durations {
        *by.entry(l).or_default() += d;
    }
    let total: u64 = by.values().sum();
    let mut sorted: Vec<(&str, u64)> = by.into_iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1));
    match sorted.as_slice() {
        [] => "en".into(),
        [(l, _)] => l.to_string(),
        [(l, _), (_, second), ..] => {
            if *second as f64 / total as f64 >= MIXED_SHARE { "mixed".into() } else { l.to_string() }
        }
    }
}

/// Speech model window (whisper's 30 s minus margin).
const WINDOW_MS: u64 = 28_000;

struct TrackPass {
    segments: Vec<Segment>,
    windows: usize,
    failed: usize,
}

fn transcribe_track(track: Track, samples: &[f32], windows: &[SpeechSpan], cfg: &FinalizeConfig,
                    stt: &dyn Transcriber, done: &mut usize, total: usize,
                    progress: &dyn Fn(Progress)) -> TrackPass {
    let mut pass = TrackPass { segments: Vec::new(), windows: windows.len(), failed: 0 };
    for w in windows {
        let clip = &samples[(w.start_ms * 16) as usize..((w.end_ms * 16) as usize).min(samples.len())];
        match stt.transcribe(clip, cfg.language) {
            Ok(t) => {
                for p in t.parts.into_iter().filter(|p| !p.text.trim().is_empty()) {
                    let (a, b) = ((p.start_ms * 16) as usize, ((p.end_ms * 16) as usize).min(clip.len()));
                    pass.segments.push(Segment {
                        track,
                        start_ms: w.start_ms + p.start_ms,
                        end_ms: w.start_ms + p.end_ms,
                        text: p.text,
                        lang: t.lang.clone(),
                        rms: rms(clip.get(a..b.max(a)).unwrap_or(&[])),
                    });
                }
            }
            Err(e) => {
                eprintln!("final pass: {} window at {} ms failed: {e:#}", track.label(), w.start_ms);
                pass.failed += 1;
            }
        }
        *done += 1;
        progress(Progress::Transcribing { pct: (*done * 100 / total.max(1)) as u8 });
    }
    pass
}

fn split_by_track(segs: Vec<Segment>) -> (Vec<Segment>, Vec<Segment>) {
    segs.into_iter().partition(|s| s.track == Track::Mic)
}

fn write_atomic(dir: &MeetingDir, content: &str) -> Result<()> {
    let tmp = dir.path().join("meeting.md.tmp");
    std::fs::write(&tmp, content).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, dir.md())?;
    Ok(())
}

pub fn finalize_meeting(dir: &MeetingDir, cfg: &FinalizeConfig, stt: &dyn Transcriber,
                        llm: &dyn Llm, progress: &dyn Fn(Progress)) -> Result<FinalizeOutcome> {
    if !dir.mic_wav().exists() && !dir.system_wav().exists() {
        // Audio was deleted after an earlier summary: never overwrite that summary.
        anyhow::bail!("no audio in {} (mic.wav and system.wav are missing)", dir.path().display());
    }
    let mic = load_track(&dir.mic_wav())?;
    let sys = load_track(&dir.system_wav())?;
    let duration_s = (mic.len().max(sys.len()) / 16_000) as u64;
    let mic_spans = detect_speech(&mic, &cfg.vad);
    let sys_spans = detect_speech(&sys, &cfg.vad);
    let speech_ms: u64 = mic_spans.iter().chain(&sys_spans).map(|s| s.end_ms - s.start_ms).sum();
    let mic_win = pack_spans(&mic_spans, WINDOW_MS);
    let sys_win = pack_spans(&sys_spans, WINDOW_MS);
    let total = mic_win.len() + sys_win.len();

    let mut done = 0;
    let m = transcribe_track(Track::Mic, &mic, &mic_win, cfg, stt, &mut done, total, progress);
    let s = transcribe_track(Track::System, &sys, &sys_win, cfg, stt, &mut done, total, progress);
    let all_failed = m.windows + s.windows > 0 && m.failed + s.failed == m.windows + s.windows;
    let (mut segs, draft) = if all_failed {
        let live = dir.read_live()?;
        if live.is_empty() {
            anyhow::bail!("final transcription failed and there is no live draft");
        }
        let (lm, ls) = split_by_track(live);
        (merge_tracks(lm, ls), true)
    } else {
        (merge_tracks(m.segments, s.segments), false)
    };
    for s in &mut segs {
        s.text = clean_text(&s.text);
    }

    let language = match cfg.language {
        Language::Nl => "nl".to_string(),
        Language::En => "en".to_string(),
        Language::Auto => {
            let d: Vec<(&str, u64)> = segs.iter()
                .filter_map(|s| s.lang.as_deref().map(|l| (l, s.end_ms - s.start_ms)))
                .collect();
            dominant_language(&d)
        }
    };
    let lines = render_transcript_lines(&segs);
    let meta = MeetingMeta { title: cfg.title.clone(), started: cfg.started, duration_s, language: language.clone(), draft };

    let (state, outcome) = if !draft && (speech_ms < MIN_SPEECH_MS || segs.is_empty()) {
        (SummaryState::NoSpeech, FinalizeOutcome::NoSpeech)
    } else {
        progress(Progress::Summarizing { pct: 0 });
        match summarize(llm, &lines, &language, &|pct| progress(Progress::Summarizing { pct })) {
            Ok(s) => (SummaryState::Ok(s), if draft { FinalizeOutcome::DraftOnly } else { FinalizeOutcome::Complete }),
            Err(_) => (SummaryState::Failed, if draft { FinalizeOutcome::DraftOnly } else { FinalizeOutcome::SummaryFailed }),
        }
    };
    progress(Progress::Writing);
    write_atomic(dir, &render_meeting_md(&meta, state, &lines))?;
    progress(Progress::Done);
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::wav::CrashSafeWavWriter;
    use crate::engine::{Llm, Transcriber};
    use crate::types::{Language, Segment, Track};
    use std::sync::Mutex;

    use crate::engine::{TimedText, Transcription};

    /// Returns one "hallo" part covering the clip, or the configured parts.
    /// `fail_calls`: call numbers (0-based) that fail; `fail` fails all.
    struct FakeStt { fail: bool, fail_calls: Vec<usize>, parts: Vec<(u64, u64, &'static str)>, calls: Mutex<usize> }
    impl FakeStt {
        fn ok() -> Self { Self { fail: false, fail_calls: vec![], parts: vec![], calls: Mutex::new(0) } }
        fn failing() -> Self { Self { fail: true, ..Self::ok() } }
        fn calls(&self) -> usize { *self.calls.lock().unwrap() }
    }
    impl Transcriber for FakeStt {
        fn transcribe(&self, s: &[f32], _l: Language) -> anyhow::Result<Transcription> {
            let mut c = self.calls.lock().unwrap();
            let n = *c;
            *c += 1;
            if self.fail || self.fail_calls.contains(&n) { anyhow::bail!("boom") }
            let parts = if self.parts.is_empty() {
                vec![TimedText { start_ms: 0, end_ms: s.len() as u64 / 16, text: "hallo".into() }]
            } else {
                self.parts.iter().map(|(a, b, t)| TimedText { start_ms: *a, end_ms: *b, text: t.to_string() }).collect()
            };
            Ok(Transcription { parts, lang: Some("nl".into()) })
        }
    }
    struct FakeLlm { reply: &'static str, calls: Mutex<u32> }
    impl Llm for FakeLlm {
        fn complete(&self, _p: &str, _m: u32) -> anyhow::Result<String> {
            *self.calls.lock().unwrap() += 1;
            Ok(self.reply.into())
        }
        fn context_tokens(&self) -> u32 { 8192 }
    }
    const OK: &str = r#"{"language":"nl","topics":[{"title":"Budget","points":["p"],"decisions":[]}],"action_items":[{"owner":null,"task":"t","due":null}]}"#;

    fn llm(reply: &'static str) -> FakeLlm { FakeLlm { reply, calls: Mutex::new(0) } }

    fn audio(bursts_at_s: &[f32], total_s: f32) -> Vec<f32> {
        (0..(16_000.0 * total_s) as usize).map(|i| {
            let t = i as f32 / 16_000.0;
            if bursts_at_s.iter().any(|b| t >= *b && t < b + 3.0) {
                0.2 * (2.0 * std::f32::consts::PI * 300.0 * t).sin()
            } else { 0.0 }
        }).collect()
    }
    fn write_wav(p: &std::path::Path, s: &[f32]) {
        let mut w = CrashSafeWavWriter::create(p).unwrap();
        w.write(s).unwrap();
        w.finish().unwrap();
    }
    fn setup(mic: Option<Vec<f32>>, sys: Option<Vec<f32>>) -> (tempfile::TempDir, MeetingDir, FinalizeConfig) {
        let root = tempfile::tempdir().unwrap();
        let started = chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap().and_hms_opt(9, 0, 0).unwrap();
        let d = MeetingDir::create(root.path(), started, "Test").unwrap();
        if let Some(m) = mic { write_wav(&d.mic_wav(), &m) }
        if let Some(s) = sys { write_wav(&d.system_wav(), &s) }
        let cfg = FinalizeConfig { language: Language::Auto, vad: Default::default(), title: "Test".into(), started };
        (root, d, cfg)
    }
    fn md(d: &MeetingDir) -> String { std::fs::read_to_string(d.md()).unwrap() }

    #[test]
    fn happy_path_writes_md() {
        let (_r, d, cfg) = setup(Some(audio(&[1.0], 12.0)), Some(audio(&[6.0], 12.0)));
        let seen = Mutex::new(Vec::new());
        let out = finalize_meeting(&d, &cfg, &FakeStt::ok(), &llm(OK), &|p| seen.lock().unwrap().push(p)).unwrap();
        assert_eq!(out, FinalizeOutcome::Complete);
        let m = md(&d);
        for s in ["## Summary", "## Action items", "You: Hallo", "Others: Hallo", "Language: nl"] {
            assert!(m.contains(s), "missing {s} in {m}");
        }
        assert_eq!(seen.lock().unwrap().last(), Some(&Progress::Done));
        assert!(!d.path().join("meeting.md.tmp").exists());
    }

    #[test]
    fn silence_skips_llm() {
        let (_r, d, cfg) = setup(Some(audio(&[], 10.0)), Some(audio(&[], 10.0)));
        let l = llm(OK);
        let out = finalize_meeting(&d, &cfg, &FakeStt::ok(), &l, &|_| {}).unwrap();
        assert_eq!(out, FinalizeOutcome::NoSpeech);
        assert_eq!(*l.calls.lock().unwrap(), 0);
        assert!(md(&d).contains("_No speech detected._"));
    }

    #[test]
    fn llm_failure_still_saves_transcript() {
        let (_r, d, cfg) = setup(Some(audio(&[1.0, 5.0], 12.0)), None);
        let out = finalize_meeting(&d, &cfg, &FakeStt::ok(), &llm("{broken"), &|_| {}).unwrap();
        assert_eq!(out, FinalizeOutcome::SummaryFailed);
        let m = md(&d);
        assert!(m.contains("You: Hallo") && m.contains("Summary failed"), "{m}");
    }

    #[test]
    fn stt_failure_uses_live_draft() {
        let (_r, d, cfg) = setup(Some(audio(&[1.0, 5.0], 12.0)), None);
        for (i, t) in [(0u64, "eerste regel"), (1, "tweede regel")] {
            d.append_live(&Segment { track: if i == 0 { Track::Mic } else { Track::System },
                start_ms: i * 1000, end_ms: i * 1000 + 500, text: t.into(), lang: Some("nl".into()), rms: 0.1 }).unwrap();
        }
        let out = finalize_meeting(&d, &cfg, &FakeStt::failing(), &llm(OK), &|_| {}).unwrap();
        assert_eq!(out, FinalizeOutcome::DraftOnly);
        let m = md(&d);
        assert!(m.contains("> Draft transcript") && m.contains("You: Eerste regel") && m.contains("Others: Tweede regel"), "{m}");
    }

    #[test]
    fn stt_failure_without_draft_is_error_and_leaves_no_md() {
        let (_r, d, cfg) = setup(Some(audio(&[1.0], 6.0)), None);
        assert!(finalize_meeting(&d, &cfg, &FakeStt::failing(), &llm(OK), &|_| {}).is_err());
        assert!(!d.md().exists());
    }

    #[test]
    fn missing_system_track_ok() {
        let (_r, d, cfg) = setup(Some(audio(&[1.0, 5.0], 12.0)), None);
        let out = finalize_meeting(&d, &cfg, &FakeStt::ok(), &llm(OK), &|_| {}).unwrap();
        assert_eq!(out, FinalizeOutcome::Complete);
        assert!(!md(&d).contains("Others:"));
    }

    #[test]
    fn unrepaired_header_is_repaired() {
        use std::io::{Seek, SeekFrom, Write};
        let (_r, d, cfg) = setup(Some(audio(&[1.0, 5.0], 12.0)), None);
        let mut f = std::fs::OpenOptions::new().write(true).open(d.mic_wav()).unwrap();
        f.seek(SeekFrom::Start(40)).unwrap();
        f.write_all(&[0; 4]).unwrap();
        drop(f);
        let out = finalize_meeting(&d, &cfg, &FakeStt::ok(), &llm(OK), &|_| {}).unwrap();
        assert_eq!(out, FinalizeOutcome::Complete);
    }

    #[test]
    fn final_pass_runs_once_per_window() {
        let (_r, d, cfg) = setup(Some(audio(&[1.0, 5.0], 12.0)), None);
        let stt = FakeStt::ok();
        finalize_meeting(&d, &cfg, &stt, &llm(OK), &|_| {}).unwrap();
        assert_eq!(stt.calls(), 1);
    }

    #[test]
    fn parts_get_absolute_times() {
        let (_r, d, cfg) = setup(Some(audio(&[6.0], 12.0)), None);
        let stt = FakeStt { parts: vec![(0, 1_000, "een"), (2_000, 3_000, "twee")], ..FakeStt::ok() };
        finalize_meeting(&d, &cfg, &stt, &llm(OK), &|_| {}).unwrap();
        let m = md(&d);
        assert!(m.contains("[00:00:05] You: Een\n[00:00:07] You: Twee"), "{m}");
    }

    #[test]
    fn one_failed_window_keeps_rest() {
        let (_r, d, cfg) = setup(Some(audio(&[1.0, 40.0], 45.0)), None);
        let stt = FakeStt { fail_calls: vec![0], ..FakeStt::ok() };
        let out = finalize_meeting(&d, &cfg, &stt, &llm(OK), &|_| {}).unwrap();
        assert_eq!(out, FinalizeOutcome::Complete);
        let m = md(&d);
        assert_eq!(m.matches("You: Hallo").count(), 1, "{m}");
        assert!(!m.contains("Draft"));
    }

    #[test]
    fn draft_is_sorted_and_deduped() {
        let (_r, d, cfg) = setup(Some(audio(&[1.0], 6.0)), None);
        let seg = |track, s: u64, text: &str, rms| Segment { track, start_ms: s, end_ms: s + 1_000, text: text.into(), lang: Some("nl".into()), rms };
        d.append_live(&seg(Track::System, 2_000, "budget is klaar", 0.3)).unwrap();
        d.append_live(&seg(Track::Mic, 0, "goedemorgen", 0.2)).unwrap();
        d.append_live(&seg(Track::Mic, 2_000, "budget is klaar", 0.05)).unwrap();
        finalize_meeting(&d, &cfg, &FakeStt::failing(), &llm(OK), &|_| {}).unwrap();
        let m = md(&d);
        assert!(m.contains("[00:00:00] You: Goedemorgen\n[00:00:02] Others: Budget is klaar\n"), "{m}");
        assert_eq!(m.matches("Budget is klaar").count(), 1);
    }

    #[test]
    fn tiny_wav_is_empty_track() {
        let (_r, d, cfg) = setup(Some(audio(&[1.0, 5.0], 12.0)), None);
        std::fs::write(d.system_wav(), b"RIFF").unwrap();
        assert_eq!(finalize_meeting(&d, &cfg, &FakeStt::ok(), &llm(OK), &|_| {}).unwrap(), FinalizeOutcome::Complete);
    }

    #[test]
    fn no_audio_files_is_error_and_keeps_md() {
        let (_r, d, cfg) = setup(None, None);
        std::fs::write(d.md(), "# Old summary").unwrap();
        assert!(finalize_meeting(&d, &cfg, &FakeStt::ok(), &llm(OK), &|_| {}).is_err());
        assert_eq!(std::fs::read_to_string(d.md()).unwrap(), "# Old summary");
    }

    #[test]
    fn dominant_language_and_mixed() {
        assert_eq!(dominant_language(&[("nl", 9_000), ("en", 1_000)]), "nl");
        assert_eq!(dominant_language(&[("nl", 6_000), ("en", 4_000)]), "mixed");
        assert_eq!(dominant_language(&[]), "en");
    }
}
