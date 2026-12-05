//! Split a transcript into chunks that should fit the LLM context, using the
//! conservative 2.5 characters per token estimate. `summarize` checks each prompt
//! with the real tokenizer and splits further if needed.

pub fn chunk_transcript(lines: &str, max_tokens: u32) -> Vec<String> {
    let max_chars = max_tokens as usize * 5 / 2;
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for line in lines.lines() {
        if !cur.is_empty() && cur.len() + 1 + line.len() > max_chars {
            chunks.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        cur.push_str(line);
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_respects_limit_and_lines() {
        let line = "x".repeat(80);
        let input = vec![line; 1000].join("\n");
        let chunks = chunk_transcript(&input, 5_000);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| c.len() <= 12_500));
        assert!(chunks.iter().all(|c| c.lines().all(|l| l.len() == 80)));
        assert_eq!(chunks.join("\n"), input);
    }
}
