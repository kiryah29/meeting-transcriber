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

pub trait Llm: Send + Sync {
    fn complete(&self, prompt: &str, max_tokens: u32) -> anyhow::Result<String>;
    fn context_tokens(&self) -> u32;
}
