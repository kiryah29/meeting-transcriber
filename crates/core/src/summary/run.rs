//! Run the summary: one LLM call per chunk, then merge calls if there were several.
//! Every prompt is checked against the model's context with its own tokenizer;
//! chunks that don't fit are halved, merges that don't fit are done in parts.
use super::chunk::chunk_transcript;
use super::prompt::{chunk_prompt, merge_prompt};
use super::Summary;
use crate::engine::Llm;
#[cfg(test)]
use crate::engine::estimate_tokens;

const ANSWER_TOKENS: u32 = 1500;
/// Rough size of the fixed prompt text around a chunk.
const PROMPT_OVERHEAD_TOKENS: u32 = 700;
const RETRY_NOTE: &str = "Your previous answer was not valid JSON. Answer with the JSON object only.";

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

fn fits(llm: &dyn Llm, prompt: &str) -> Result<bool, SummaryError> {
    Ok(llm.count_tokens(prompt)? + ANSWER_TOKENS <= llm.context_tokens())
}

/// Ask once; on unparseable output ask again, saying what went wrong.
fn ask(llm: &dyn Llm, prompt: &str) -> Result<Summary, SummaryError> {
    if let Some(s) = parse(&llm.complete(prompt, ANSWER_TOKENS)?) {
        return Ok(s);
    }
    parse(&llm.complete(&format!("{prompt}\n{RETRY_NOTE}\n"), ANSWER_TOKENS)?)
        .ok_or(SummaryError::InvalidOutput)
}

fn summarize_chunk(llm: &dyn Llm, chunk: &str, lang: &str, out: &mut Vec<Summary>) -> Result<(), SummaryError> {
    let prompt = chunk_prompt(chunk, lang);
    let lines: Vec<&str> = chunk.lines().collect();
    if lines.len() > 1 && !fits(llm, &prompt)? {
        let mid = lines.len() / 2;
        summarize_chunk(llm, &lines[..mid].join("\n"), lang, out)?;
        return summarize_chunk(llm, &lines[mid..].join("\n"), lang, out);
    }
    out.push(ask(llm, &prompt)?);
    Ok(())
}

/// Without the model: put the parts' topics and action items side by side.
fn combine(parts: Vec<Summary>) -> Summary {
    let mut it = parts.into_iter();
    let mut first = it.next().expect("at least one part");
    for p in it {
        first.topics.extend(p.topics);
        first.action_items.extend(p.action_items);
    }
    first
}

fn merge_all(llm: &dyn Llm, mut parts: Vec<Summary>, lang: &str) -> Result<Summary, SummaryError> {
    if parts.len() == 1 {
        return Ok(parts.pop().unwrap());
    }
    let prompt = merge_prompt(&parts, lang);
    if fits(llm, &prompt)? {
        return ask(llm, &prompt);
    }
    if parts.len() == 2 {
        return Ok(combine(parts));
    }
    let right = parts.split_off(parts.len() / 2);
    let a = merge_all(llm, parts, lang)?;
    let b = merge_all(llm, right, lang)?;
    merge_all(llm, vec![a, b], lang)
}

pub fn summarize(llm: &dyn Llm, transcript_lines: &str, lang_hint: &str,
                 progress: &dyn Fn(u8)) -> Result<Summary, SummaryError> {
    let budget = llm.context_tokens().saturating_sub(ANSWER_TOKENS + PROMPT_OVERHEAD_TOKENS).max(256);
    let chunks = chunk_transcript(transcript_lines, budget);
    let total = chunks.len() + usize::from(chunks.len() > 1);
    let mut partials = Vec::with_capacity(chunks.len());
    for (i, c) in chunks.iter().enumerate() {
        summarize_chunk(llm, c, lang_hint, &mut partials)?;
        progress(((i + 1) * 100 / total.max(1)) as u8);
    }
    if partials.is_empty() {
        return Err(SummaryError::InvalidOutput);
    }
    let merged = merge_all(llm, partials, lang_hint)?;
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
        prompts: Mutex<Vec<String>>,
        ctx: u32,
        /// Some(n): tokenizer counts chars/n and prompts that don't fit are refused,
        /// like the real worker. None: default estimate, no limit check.
        chars_per_token: Option<usize>,
    }
    impl FakeLlm {
        fn new(ctx: u32, replies: &[&str]) -> Self {
            Self { replies: Mutex::new(replies.iter().map(|s| s.to_string()).collect()),
                   calls: Mutex::new(0), prompts: Mutex::new(vec![]), ctx, chars_per_token: None }
        }
        fn strict(ctx: u32, chars_per_token: usize, replies: &[&str]) -> Self {
            Self { chars_per_token: Some(chars_per_token), ..Self::new(ctx, replies) }
        }
        fn calls(&self) -> u32 { *self.calls.lock().unwrap() }
    }
    impl Llm for FakeLlm {
        fn complete(&self, p: &str, m: u32) -> anyhow::Result<String> {
            *self.calls.lock().unwrap() += 1;
            self.prompts.lock().unwrap().push(p.to_string());
            if let Some(n) = self.chars_per_token {
                if (p.len() / n) as u32 + m > self.ctx { anyhow::bail!("prompt does not fit") }
            }
            let mut r = self.replies.lock().unwrap();
            Ok(if r.len() > 1 { r.remove(0) } else { r[0].clone() })
        }
        fn context_tokens(&self) -> u32 { self.ctx }
        fn count_tokens(&self, text: &str) -> anyhow::Result<u32> {
            Ok(match self.chars_per_token { Some(n) => (text.len() / n) as u32, None => estimate_tokens(text) })
        }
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
        let s = summarize(&llm, &transcript(60), "nl", &|_| {}).unwrap();
        assert_eq!(llm.calls(), 4);
        assert_eq!(s.topics[0].title, "merged");
    }

    #[test]
    fn retries_bad_json_once() {
        let llm = FakeLlm::new(8192, &["oops", OK]);
        assert!(summarize(&llm, &transcript(5), "nl", &|_| {}).is_ok());
        assert_eq!(llm.calls(), 2);
        let prompts = llm.prompts.lock().unwrap();
        assert!(!prompts[0].contains("not valid JSON"));
        assert!(prompts[1].contains("Your previous answer was not valid JSON"));
    }

    #[test]
    fn chunks_shrink_until_they_fit() {
        // Tokenizer twice as dense as the estimate; every call must still fit.
        let llm = FakeLlm::strict(4096, 2, &[OK]);
        assert!(summarize(&llm, &transcript(200), "nl", &|_| {}).is_ok());
    }

    #[test]
    fn merge_that_does_not_fit_is_split_then_combined() {
        let big = format!(r#"{{"language":"nl","topics":[{{"title":"T","points":["{}"],"decisions":[]}}],"action_items":[{{"owner":"Jan","task":"x","due":null}}]}}"#, "p".repeat(1_500));
        let llm = FakeLlm::strict(3000, 2, &[&big]);
        let s = summarize(&llm, &transcript(120), "nl", &|_| {}).unwrap();
        assert!(s.topics.len() >= 2, "partials were combined, not dropped: {}", s.topics.len());
        assert!(s.action_items.iter().all(|a| a.owner.as_deref() == Some("Jan")));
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
