//! Run the summary: one LLM call per chunk, then one merge call if there were several.
use super::chunk::chunk_transcript;
use super::prompt::{chunk_prompt, merge_prompt};
use super::Summary;
use crate::engine::Llm;

/// Room left in the context for the prompt text and the answer.
const RESERVED_TOKENS: u32 = 2048;
const ANSWER_TOKENS: u32 = 1500;

#[derive(Debug, thiserror::Error)]
pub enum SummaryError {
    #[error("the model did not return a valid summary")]
    InvalidOutput,
    #[error("model error: {0}")]
    Llm(#[from] anyhow::Error),
}

fn parse(raw: &str) -> Option<Summary> {
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    if end < start {
        return None;
    }
    serde_json::from_str(&raw[start..=end]).ok()
}

/// Ask once, retry once on unparseable output.
fn ask(llm: &dyn Llm, prompt: &str) -> Result<Summary, SummaryError> {
    for _ in 0..2 {
        if let Some(s) = parse(&llm.complete(prompt, ANSWER_TOKENS)?) {
            return Ok(s);
        }
    }
    Err(SummaryError::InvalidOutput)
}

pub fn summarize(llm: &dyn Llm, transcript_lines: &str, lang_hint: &str,
                 progress: &dyn Fn(u8)) -> Result<Summary, SummaryError> {
    let max = llm.context_tokens().saturating_sub(RESERVED_TOKENS).max(256);
    let chunks = chunk_transcript(transcript_lines, max);
    let total = chunks.len() + usize::from(chunks.len() > 1);
    let mut partials = Vec::with_capacity(chunks.len());
    for (i, c) in chunks.iter().enumerate() {
        partials.push(ask(llm, &chunk_prompt(c, lang_hint))?);
        progress(((i + 1) * 100 / total) as u8);
    }
    if partials.len() == 1 {
        return Ok(partials.pop().unwrap());
    }
    let merged = ask(llm, &merge_prompt(&partials, lang_hint))?;
    progress(100);
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Llm;
    use std::sync::Mutex;

    struct FakeLlm {
        replies: Mutex<Vec<String>>, // popped from the front; last one repeats
        calls: Mutex<u32>,
        ctx: u32,
    }
    impl FakeLlm {
        fn new(ctx: u32, replies: &[&str]) -> Self {
            Self { replies: Mutex::new(replies.iter().map(|s| s.to_string()).collect()),
                   calls: Mutex::new(0), ctx }
        }
        fn calls(&self) -> u32 { *self.calls.lock().unwrap() }
    }
    impl Llm for FakeLlm {
        fn complete(&self, _p: &str, _m: u32) -> anyhow::Result<String> {
            *self.calls.lock().unwrap() += 1;
            let mut r = self.replies.lock().unwrap();
            Ok(if r.len() > 1 { r.remove(0) } else { r[0].clone() })
        }
        fn context_tokens(&self) -> u32 { self.ctx }
    }

    const OK: &str = r#"Here you go: {"language":"nl","topics":[{"title":"Budget","points":["p"],"decisions":[]}],"action_items":[{"owner":null,"task":"t","due":null}]} done"#;
    const MERGED: &str = r#"{"language":"nl","topics":[{"title":"merged","points":[],"decisions":[]}],"action_items":[]}"#;

    fn transcript(lines: usize) -> String {
        vec!["[00:00:01] You: ".to_string() + &"a".repeat(64); lines].join("\n")
    }

    #[test]
    fn single_chunk_no_merge() {
        let llm = FakeLlm::new(8192, &[OK]);
        let s = summarize(&llm, &transcript(10), "nl", &|_| {}).unwrap();
        assert_eq!(llm.calls(), 1);
        assert_eq!(s.topics[0].title, "Budget");
    }

    #[test]
    fn multi_chunk_merges() {
        let llm = FakeLlm::new(3048, &[OK, OK, OK, MERGED]);
        let s = summarize(&llm, &transcript(120), "nl", &|_| {}).unwrap();
        assert_eq!(llm.calls(), 4);
        assert_eq!(s.topics[0].title, "merged");
    }

    #[test]
    fn retries_bad_json_once() {
        let llm = FakeLlm::new(8192, &["oops", OK]);
        assert!(summarize(&llm, &transcript(5), "nl", &|_| {}).is_ok());
        assert_eq!(llm.calls(), 2);
    }

    #[test]
    fn fails_after_second_bad_json() {
        let llm = FakeLlm::new(8192, &["{broken"]);
        assert!(matches!(summarize(&llm, &transcript(5), "nl", &|_| {}),
                         Err(SummaryError::InvalidOutput)));
    }

    #[test]
    fn null_owner_preserved() {
        let llm = FakeLlm::new(8192, &[OK]);
        let s = summarize(&llm, &transcript(5), "nl", &|_| {}).unwrap();
        assert_eq!(s.action_items[0].owner, None);
    }

    #[test]
    fn prompts_carry_rules() {
        let p = crate::summary::prompt::chunk_prompt("[00:00:01] You: hoi", "nl");
        assert!(p.starts_with("/no_think"));
        assert!(p.contains("[00:00:01] You: hoi"));
        assert!(p.contains("Never invent names"));
    }
}
