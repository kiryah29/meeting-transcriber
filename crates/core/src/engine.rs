//! The two engines the pipeline depends on. Real implementations live in mt-engines;
//! tests use fakes.
use crate::types::Language;

/// A piece of text with times relative to the start of the clip.
#[derive(Debug, Clone, PartialEq)]
pub struct TimedText {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Transcription {
    pub parts: Vec<TimedText>,
    /// Detected language code ("nl", "en", …), if any.
    pub lang: Option<String>,
}

impl Transcription {
    pub fn text(&self) -> String {
        self.parts.iter().map(|p| p.text.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
    }
}

pub trait Transcriber: Send + Sync {
    /// samples: 16 kHz mono f32, up to ~30 s.
    fn transcribe(&self, samples: &[f32], lang: Language) -> anyhow::Result<Transcription>;
}

/// Conservative token estimate (2.5 characters per token): digits and Dutch text
/// tokenize densely. Used when the model can't count for us.
pub fn estimate_tokens(text: &str) -> u32 {
    (text.chars().count() * 2 / 5) as u32 + 1
}

pub trait Llm: Send + Sync {
    fn complete(&self, prompt: &str, max_tokens: u32) -> anyhow::Result<String>;
    fn context_tokens(&self) -> u32;
    /// Tokens `text` takes with this model's tokenizer.
    fn count_tokens(&self, text: &str) -> anyhow::Result<u32> {
        Ok(estimate_tokens(text))
    }
}
