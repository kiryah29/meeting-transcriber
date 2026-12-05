//! mt-llm-worker: runs llama.cpp in its own process (see mt_core::worker_llm for the
//! protocol). Separate from the main app because whisper.cpp and llama.cpp each
//! bundle their own ggml and cannot be linked into one executable.
//!
//! Usage: mt-llm-worker --model <file.gguf> [--ctx 8192] [--threads N]
//! Test modes (no model): --fake-reply <text> | --fake-error <message>
mod llama;

use mt_core::engine::Llm;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn default_threads() -> u32 {
    let cores = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(2);
    cores.saturating_sub(2).max(2)
}

fn lower_priority() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS};
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    }
}

fn send(out: &mut impl Write, v: Value) {
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn main() {
    lower_priority();
    let args: Vec<String> = std::env::args().collect();
    let ctx: u32 = arg(&args, "--ctx").and_then(|c| c.parse().ok()).unwrap_or(8192);
    let threads: u32 = arg(&args, "--threads").and_then(|c| c.parse().ok()).unwrap_or_else(default_threads);
    let mut out = std::io::stdout().lock();

    let fake_reply = arg(&args, "--fake-reply");
    let fake_error = arg(&args, "--fake-error");
    let model = if fake_reply.is_some() || fake_error.is_some() {
        None
    } else {
        let Some(path) = arg(&args, "--model") else {
            send(&mut out, json!({ "err": "missing --model" }));
            return;
        };
        match llama::LlamaLlm::load(path.as_ref(), ctx, threads) {
            Ok(m) => Some(m),
            Err(e) => {
                send(&mut out, json!({ "err": format!("{e:#}") }));
                return;
            }
        }
    };
    send(&mut out, json!({ "ready": true, "ctx": ctx }));

    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            send(&mut out, json!({ "err": "bad request" }));
            continue;
        };
        if let Some(text) = req["count"].as_str() {
            let n = match &model {
                Some(m) => m.count_tokens(text),
                None => Ok((text.chars().count() / 4) as u32),
            };
            match n {
                Ok(n) => send(&mut out, json!({ "tokens": n })),
                Err(e) => send(&mut out, json!({ "err": format!("{e:#}") })),
            }
            continue;
        }
        let prompt = req["prompt"].as_str().unwrap_or_default();
        let max = req["max_tokens"].as_u64().unwrap_or(1500) as u32;
        let reply = if let Some(r) = &fake_reply {
            Ok(r.clone())
        } else if let Some(e) = &fake_error {
            Err(anyhow::anyhow!(e.clone()))
        } else {
            model.as_ref().unwrap().complete(prompt, max)
        };
        match reply {
            Ok(text) => send(&mut out, json!({ "ok": text })),
            Err(e) => send(&mut out, json!({ "err": format!("{e:#}") })),
        }
    }
}
