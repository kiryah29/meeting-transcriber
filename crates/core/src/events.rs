//! Machine-readable engine output: one JSON object per stdout line (`--json`).
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Recording { dir: String },
    Live { track: String, start_ms: u64, text: String },
    Level { track: String, rms: f32 },
    Device { track: String, state: String },
    LiveLevel { level: String, note: Option<String> },
    Saved { dir: String },
    Progress { phase: String, pct: u8 },
    Finished { dir: String, outcome: String, seconds: f64 },
    NothingToFinish,
    Error { message: String },
}

impl Event {
    /// Compact JSON plus a newline (newlines inside strings are escaped).
    pub fn line(&self) -> String {
        format!("{}\n", serde_json::to_string(self).unwrap_or_default())
    }

    /// Print as one line on stdout and flush, so a reading process sees it at once.
    pub fn emit(&self) {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(self.line().as_bytes());
        let _ = out.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_lines() {
        assert_eq!(Event::Progress { phase: "summarizing".into(), pct: 40 }.line(),
                   "{\"event\":\"progress\",\"phase\":\"summarizing\",\"pct\":40}\n");
        assert_eq!(Event::NothingToFinish.line(), "{\"event\":\"nothing_to_finish\"}\n");
        assert_eq!(Event::Live { track: "You".into(), start_ms: 1, text: "a\nb".into() }.line().matches('\n').count(), 1);
    }
}
