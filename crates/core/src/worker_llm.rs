//! `Llm` implemented by a child process (mt-llm-worker) speaking JSON lines.
//! Protocol: worker prints `{"ready":true,"ctx":N}` (or `{"err":…}`) once the model
//! is loaded; then for each request line `{"prompt":…,"max_tokens":…}` it answers
//! one line `{"ok":"text"}` or `{"err":"message"}`. A count request
//! `{"count":"text"}` is answered with `{"tokens":N}`.
use crate::engine::Llm;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

pub fn encode_request(prompt: &str, max_tokens: u32) -> String {
    format!("{}\n", json!({ "prompt": prompt, "max_tokens": max_tokens }))
}

fn parse(line: &str) -> Result<Value> {
    serde_json::from_str(line.trim()).with_context(|| format!("bad worker output: {}", line.trim()))
}

pub fn decode_response(line: &str) -> Result<String> {
    let v = parse(line)?;
    if let Some(e) = v.get("err").and_then(Value::as_str) {
        bail!("LLM worker: {e}");
    }
    v.get("ok").and_then(Value::as_str).map(str::to_string)
        .ok_or_else(|| anyhow!("bad worker output: {}", line.trim()))
}

pub fn encode_count(text: &str) -> String {
    format!("{}\n", json!({ "count": text }))
}

pub fn decode_count(line: &str) -> Result<u32> {
    let v = parse(line)?;
    if let Some(e) = v.get("err").and_then(Value::as_str) {
        bail!("LLM worker: {e}");
    }
    v.get("tokens").and_then(Value::as_u64).map(|n| n as u32)
        .ok_or_else(|| anyhow!("bad worker output: {}", line.trim()))
}

pub fn decode_ready(line: &str) -> Result<u32> {
    let v = parse(line)?;
    if let Some(e) = v.get("err").and_then(Value::as_str) {
        bail!("LLM worker: {e}");
    }
    v.get("ctx").and_then(Value::as_u64).map(|c| c as u32)
        .ok_or_else(|| anyhow!("bad worker output: {}", line.trim()))
}

struct Io {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Io {
    fn read_line(&mut self) -> Result<String> {
        let mut line = String::new();
        if self.stdout.read_line(&mut line)? == 0 {
            bail!("LLM worker exited unexpectedly");
        }
        Ok(line)
    }
}

pub struct WorkerLlm {
    io: Mutex<Io>,
    ctx: u32,
}

impl WorkerLlm {
    /// Start the worker and wait until its model is loaded.
    pub fn spawn(exe: &Path, args: &[String]) -> Result<Self> {
        let mut child = Command::new(exe)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("start {}", exe.display()))?;
        let stdin = child.stdin.take().context("worker stdin")?;
        let stdout = BufReader::new(child.stdout.take().context("worker stdout")?);
        let mut io = Io { child, stdin, stdout };
        let ctx = decode_ready(&io.read_line()?)?;
        Ok(Self { io: Mutex::new(io), ctx })
    }
}

impl Llm for WorkerLlm {
    fn complete(&self, prompt: &str, max_tokens: u32) -> Result<String> {
        let mut io = self.io.lock().map_err(|_| anyhow!("LLM worker lock poisoned"))?;
        io.stdin.write_all(encode_request(prompt, max_tokens).as_bytes())?;
        io.stdin.flush()?;
        decode_response(&io.read_line()?)
    }

    fn context_tokens(&self) -> u32 {
        self.ctx
    }

    fn count_tokens(&self, text: &str) -> Result<u32> {
        let mut io = self.io.lock().map_err(|_| anyhow!("LLM worker lock poisoned"))?;
        io.stdin.write_all(encode_count(text).as_bytes())?;
        io.stdin.flush()?;
        decode_count(&io.read_line()?)
    }
}

impl Drop for WorkerLlm {
    fn drop(&mut self) {
        if let Ok(io) = self.io.get_mut() {
            let _ = io.child.kill();
            let _ = io.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_is_one_json_line() {
        let l = encode_request("hoi\n\"daar\"", 100);
        assert!(!l.trim_end().contains('\n') && l.ends_with('\n'));
        let v: serde_json::Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["prompt"], "hoi\n\"daar\"");
        assert_eq!(v["max_tokens"], 100);
    }

    #[test]
    fn decodes_ok_err_and_ready() {
        assert_eq!(decode_response(r#"{"ok":"x"}"#).unwrap(), "x");
        assert!(decode_response(r#"{"err":"too long"}"#).unwrap_err().to_string().contains("too long"));
        assert!(decode_response("garbage").is_err());
        assert_eq!(decode_ready(r#"{"ready":true,"ctx":8192}"#).unwrap(), 8192);
        assert!(decode_ready(r#"{"err":"no model"}"#).unwrap_err().to_string().contains("no model"));
    }

    #[test]
    fn count_request_and_reply() {
        let v: serde_json::Value = serde_json::from_str(&encode_count("a\nb")).unwrap();
        assert_eq!(v["count"], "a\nb");
        assert_eq!(decode_count(r#"{"tokens":42}"#).unwrap(), 42);
        assert!(decode_count(r#"{"err":"x"}"#).is_err());
    }

    #[test]
    fn missing_worker_is_an_error() {
        let e = WorkerLlm::spawn(std::path::Path::new("/nonexistent/mt-llm-worker"), &[]).err().unwrap();
        assert!(e.to_string().contains("mt-llm-worker"), "{e}");
    }
}
