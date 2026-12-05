//! Smoke tests that need no models.
use std::process::Command;

fn spike() -> Command { Command::new(env!("CARGO_BIN_EXE_mt-spike")) }

#[test]
fn resume_with_nothing_to_do() {
    let root = tempfile::tempdir().unwrap();
    let out = spike().args(["resume", "--root"]).arg(root.path())
        .args(["--stt-model", "x.bin", "--llm-model", "y.gguf"]).output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("nothing to finish"));
}

#[test]
fn finalize_reports_missing_model() {
    let dir = tempfile::tempdir().unwrap();
    let out = spike().arg("finalize").arg(dir.path())
        .args(["--stt-model", "/nonexistent/ggml-small.bin", "--llm-model", "y.gguf"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ggml-small.bin"));
}

#[test]
fn bad_language_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let out = spike().arg("finalize").arg(dir.path())
        .args(["--stt-model", "a", "--llm-model", "b", "--lang", "de"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--lang"), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn json_resume_with_nothing_to_do() {
    let root = tempfile::tempdir().unwrap();
    let out = spike().args(["resume", "--json", "--root"]).arg(root.path())
        .args(["--stt-model", "x.bin", "--llm-model", "y.gguf"]).output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "{\"event\":\"nothing_to_finish\"}\n");
}

#[test]
fn json_finalize_reports_error_event() {
    let dir = tempfile::tempdir().unwrap();
    let out = spike().arg("finalize").arg(dir.path())
        .args(["--json", "--stt-model", "/nonexistent/x.bin", "--llm-model", "y.gguf"]).output().unwrap();
    assert!(!out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    let last = stdout.lines().last().expect("an event line");
    assert!(last.contains("\"event\":\"error\"") && last.contains("x.bin"), "{stdout}");
}
