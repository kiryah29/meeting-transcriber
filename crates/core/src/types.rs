use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Track {
    Mic,
    System,
}

impl Track {
    pub fn label(self) -> &'static str {
        match self {
            Track::Mic => "You",
            Track::System => "Others",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Auto,
    Nl,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeechSpan {
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub track: Track,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub lang: Option<String>,
    pub rms: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    Transcribing { pct: u8 },
    Summarizing { pct: u8 },
    Writing,
    Done,
}
