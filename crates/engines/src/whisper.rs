use anyhow::{Context, Result};
use mt_core::engine::Transcriber;
use mt_core::types::Language;
use std::path::Path;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub struct WhisperTranscriber {
    ctx: WhisperContext,
    threads: u32,
}

impl WhisperTranscriber {
    pub fn load(model_path: &Path, threads: u32) -> Result<Self> {
        let path = model_path.to_str().context("model path is not valid UTF-8")?;
        let ctx = WhisperContext::new_with_params(path, WhisperContextParameters::default())
            .with_context(|| format!("load whisper model {}", model_path.display()))?;
        Ok(Self { ctx, threads })
    }
}

impl Transcriber for WhisperTranscriber {
    fn transcribe(&self, samples: &[f32], lang: Language) -> Result<(String, Option<String>)> {
        let mut state = self.ctx.create_state()?;
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_language(Some(match lang {
            Language::Auto => "auto",
            Language::Nl => "nl",
            Language::En => "en",
        }));
        p.set_n_threads(self.threads as i32);
        p.set_no_context(true);
        p.set_no_timestamps(true);
        p.set_print_special(false);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_timestamps(false);
        state.full(p, samples)?;
        let text = state
            .as_iter()
            .filter_map(|s| s.to_str_lossy().ok().map(|t| t.trim().to_string()))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let detected = whisper_rs::get_lang_str(state.full_lang_id_from_state()).map(str::to_string);
        Ok((text, detected))
    }
}
