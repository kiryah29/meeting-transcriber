//! Real-model tests. Run with models present:
//! MT_WHISPER_MODEL=... cargo test -p mt-engines -- --ignored
use mt_core::engine::Transcriber;
use mt_core::types::Language;
use mt_engines::WhisperTranscriber;

#[test]
fn default_threads_leaves_room() {
    let t = mt_engines::default_threads();
    assert!(t >= 2);
    let cores = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(2);
    assert!(t <= cores.max(2));
}

#[test]
#[ignore]
fn whisper_transcribes_fixture() {
    let model = std::env::var("MT_WHISPER_MODEL").expect("MT_WHISPER_MODEL");
    let stt = WhisperTranscriber::load(model.as_ref(), mt_engines::default_threads()).unwrap();
    let wav = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/nl_hallo.wav");
    let samples = mt_core::audio::wav::read_wav_16k(wav.as_ref()).unwrap();
    let t = stt.transcribe(&samples, Language::Auto).unwrap();
    assert!(!t.text().is_empty());
    assert!(t.parts.iter().all(|p| p.end_ms >= p.start_ms && p.end_ms <= 5_500));
    assert_eq!(t.lang.as_deref(), Some("nl"));
}

