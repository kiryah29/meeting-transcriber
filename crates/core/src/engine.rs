//! The two engines the pipeline depends on. Real implementations live in mt-engines;
//! tests use fakes.
use crate::types::Language;

pub trait Transcriber: Send + Sync {
    /// samples: 16 kHz mono f32. Returns text and detected language for this clip.
    fn transcribe(&self, samples: &[f32], lang: Language) -> anyhow::Result<(String, Option<String>)>;
}

pub trait Llm: Send + Sync {
    fn complete(&self, prompt: &str, max_tokens: u32) -> anyhow::Result<String>;
    fn context_tokens(&self) -> u32;
}
