use anyhow::{anyhow, Context, Result};
use mt_core::engine::{TimedText, Transcriber, Transcription};
use mt_core::types::Language;
use std::path::Path;
use std::sync::Mutex;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

/// Clips shorter than this get a reduced encoder window when `short_clip_ctx` is on.
const SHORT_CLIP_MS: u64 = 10_000;

pub struct WhisperTranscriber {
    // One reusable state: whisper.cpp allocates large buffers per state.
    state: Mutex<WhisperState>,
    _ctx: WhisperContext,
    threads: u32,
    short_clip_ctx: bool,
}

impl WhisperTranscriber {
    pub fn load(model_path: &Path, threads: u32) -> Result<Self> {
        let path = model_path.to_str().context("model path is not valid UTF-8")?;
        if !model_path.is_file() {
            anyhow::bail!("model file not found: {}", model_path.display());
        }
        let ctx = WhisperContext::new_with_params(path, WhisperContextParameters::default())
            .with_context(|| format!("load whisper model {}", model_path.display()))?;
        let state = ctx.create_state()?;
        Ok(Self { state: Mutex::new(state), _ctx: ctx, threads, short_clip_ctx: false })
    }

    /// For the live preview: encode short clips with a window that fits the clip
    /// instead of the full 30 s (much faster, slightly less accurate).
    pub fn with_short_clip_ctx(mut self) -> Self {
        self.short_clip_ctx = true;
        self
    }
}

impl Transcriber for WhisperTranscriber {
    fn transcribe(&self, samples: &[f32], lang: Language) -> Result<Transcription> {
        let mut state = self.state.lock().map_err(|_| anyhow!("whisper state lock poisoned"))?;
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_language(Some(match lang {
            Language::Auto => "auto",
            Language::Nl => "nl",
            Language::En => "en",
        }));
        p.set_n_threads(self.threads as i32);
        p.set_no_context(true);
        p.set_no_timestamps(false);
        p.set_print_special(false);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_timestamps(false);
        let clip_ms = samples.len() as u64 / 16;
        if self.short_clip_ctx && clip_ms < SHORT_CLIP_MS {
            // 1500 encoder frames = 30 s → 50 frames per second, plus margin.
            p.set_audio_ctx(((clip_ms / 20) + 64).min(1500) as i32);
        }
        state.full(p, samples)?;
        let parts = state
            .as_iter()
            .filter_map(|s| {
                let text = s.to_str_lossy().ok()?.trim().to_string();
                (!text.is_empty()).then(|| TimedText {
                    start_ms: (s.start_timestamp().max(0) as u64) * 10,
                    end_ms: (s.end_timestamp().max(0) as u64) * 10,
                    text,
                })
            })
            .collect();
        let lang = whisper_rs::get_lang_str(state.full_lang_id_from_state()).map(str::to_string);
        Ok(Transcription { parts, lang })
    }
}
