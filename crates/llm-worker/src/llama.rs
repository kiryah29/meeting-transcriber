use anyhow::{bail, Context, Result};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use mt_core::engine::Llm;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

const BATCH: usize = 512;
const TEMPERATURE: f32 = 0.2;
/// Chat-template tokens around the user message (role markers etc.).
const TEMPLATE_TOKENS: u32 = 32;

pub struct LlamaLlm {
    backend: LlamaBackend,
    model: LlamaModel,
    ctx_tokens: u32,
    threads: u32,
    /// New sampling seed per call, so a retry doesn't repeat the same answer.
    calls: AtomicU32,
}

/// Drop a `<think>…</think>` block if the model emits one despite `/no_think`.
fn strip_think(s: &str) -> &str {
    match s.find("</think>") {
        Some(i) => &s[i + "</think>".len()..],
        None => s,
    }
}

impl LlamaLlm {
    pub fn load(model_path: &Path, ctx_tokens: u32, threads: u32) -> Result<Self> {
        if !model_path.is_file() {
            bail!("model file not found: {}", model_path.display());
        }
        let mut backend = LlamaBackend::init()?;
        backend.void_logs();
        let model = LlamaModel::load_from_file(&backend, model_path, &LlamaModelParams::default())
            .with_context(|| format!("load LLM {}", model_path.display()))?;
        Ok(Self { backend, model, ctx_tokens, threads, calls: AtomicU32::new(0) })
    }
}

impl Llm for LlamaLlm {
    fn context_tokens(&self) -> u32 {
        self.ctx_tokens
    }

    fn count_tokens(&self, text: &str) -> Result<u32> {
        Ok(self.model.vocab().tokenize(text.as_bytes(), false, true).len() as u32 + TEMPLATE_TOKENS)
    }

    fn complete(&self, prompt: &str, max_tokens: u32) -> Result<String> {
        let tmpl = self.model.chat_template(None)?;
        let text = self.model.apply_chat_template(
            &tmpl, &[LlamaChatMessage::new("user".into(), prompt.into())?], true)?;
        let vocab = self.model.vocab();
        let tokens = vocab.tokenize(text.as_bytes(), true, true);
        if tokens.len() as u32 + max_tokens > self.ctx_tokens {
            bail!("prompt of {} tokens does not fit the {}-token context", tokens.len(), self.ctx_tokens);
        }
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(self.ctx_tokens))
            .with_n_batch(BATCH as u32)
            .with_n_threads(self.threads as i32)
            .with_n_threads_batch(self.threads as i32);
        let mut ctx = self.model.new_context(&self.backend, params)?;

        let mut batch = LlamaBatch::new(BATCH, 1);
        for (ci, chunk) in tokens.chunks(BATCH).enumerate() {
            batch.clear();
            let last_chunk = (ci + 1) * BATCH >= tokens.len();
            for (i, t) in chunk.iter().enumerate() {
                let pos = (ci * BATCH + i) as i32;
                batch.add(*t, pos, &[0], last_chunk && i == chunk.len() - 1)?;
            }
            ctx.decode(&mut batch)?;
        }

        let mut sampler = LlamaSampler::chain_simple([LlamaSampler::temp(TEMPERATURE), LlamaSampler::dist(1234 + self.calls.fetch_add(1, Ordering::Relaxed))]);
        let mut out: Vec<u8> = Vec::new();
        let mut pos = tokens.len() as i32;
        for _ in 0..max_tokens {
            let tok = sampler.sample(&ctx, batch.n_tokens() - 1);
            sampler.accept(tok);
            if vocab.is_eog(tok) {
                break;
            }
            out.extend(vocab.token_to_piece(tok, false, None));
            batch.clear();
            batch.add(tok, pos, &[0], true)?;
            pos += 1;
            ctx.decode(&mut batch)?;
        }
        Ok(strip_think(&String::from_utf8_lossy(&out)).trim().to_string())
    }
}
