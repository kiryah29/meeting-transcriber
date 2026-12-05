//! Drives the real worker binary in --fake-reply / --fake-error mode (no model needed).
use mt_core::engine::Llm;
use mt_core::worker_llm::WorkerLlm;
use std::path::Path;

fn exe() -> &'static Path { Path::new(env!("CARGO_BIN_EXE_mt-llm-worker")) }

#[test]
fn roundtrip_with_fake_reply() {
    let llm = WorkerLlm::spawn(exe(), &["--fake-reply".into(), "{\"a\":1}".into(), "--ctx".into(), "4096".into()]).unwrap();
    assert_eq!(llm.context_tokens(), 4096);
    assert_eq!(llm.complete("prompt 1", 10).unwrap(), "{\"a\":1}");
    assert_eq!(llm.complete("prompt\nwith newline", 10).unwrap(), "{\"a\":1}");
}

#[test]
fn worker_error_is_returned() {
    let llm = WorkerLlm::spawn(exe(), &["--fake-error".into(), "context full".into()]).unwrap();
    assert!(llm.complete("p", 10).unwrap_err().to_string().contains("context full"));
}

#[test]
fn load_failure_reported_at_spawn() {
    let e = WorkerLlm::spawn(exe(), &["--model".into(), "/nonexistent.gguf".into()]).err().unwrap();
    assert!(e.to_string().contains("nonexistent.gguf"), "{e}");
}

#[test]
#[ignore]
fn llama_returns_json() {
    let model = std::env::var("MT_LLM_MODEL").expect("MT_LLM_MODEL");
    let llm = WorkerLlm::spawn(exe(), &["--model".into(), model, "--ctx".into(), "8192".into()]).unwrap();
    let transcript = (0..10)
        .map(|i| format!("[00:00:{i:02}] Others: Jan, kun jij voor vrijdag het budget sturen? Ja, doe ik."))
        .collect::<Vec<_>>()
        .join("\n");
    let raw = llm.complete(&mt_core::summary::prompt::chunk_prompt(&transcript, "nl"), 1500).unwrap();
    let json = &raw[raw.find('{').unwrap()..=raw.rfind('}').unwrap()];
    let s: mt_core::summary::Summary = serde_json::from_str(json).unwrap();
    assert!(!s.topics.is_empty());
}

#[test]
fn counts_tokens() {
    let llm = WorkerLlm::spawn(exe(), &["--fake-reply".into(), "x".into()]).unwrap();
    assert_eq!(llm.count_tokens(&"a".repeat(400)).unwrap(), 100);
    assert_eq!(llm.complete("p", 10).unwrap(), "x");
}
