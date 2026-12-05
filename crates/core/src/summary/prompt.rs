//! Fixed prompts for the topic summary. `/no_think` turns off Qwen3's thinking mode.
use super::Summary;

const SCHEMA: &str = r#"{"language":"nl|en","topics":[{"title":"...","points":["..."],"decisions":["..."]}],"action_items":[{"owner":"Name or null","task":"...","due":"date or null"}]}"#;

fn language_name(hint: &str) -> &'static str {
    match hint {
        "nl" => "Dutch",
        "en" => "English",
        _ => "the main language of the meeting",
    }
}

const RULES: &str = "Rules:
- Answer with JSON only, exactly matching this schema: SCHEMA
- Group the content by the topics that were actually discussed, in the order they came up.
- Points: the key things said about each topic, short.
- Decisions: only things that were explicitly agreed. Leave the list empty otherwise.
- Action items: tasks someone has to do. Set owner only when that person's name is said in the transcript; otherwise owner is null. Never invent names.
- Due: only when a date or deadline is said; otherwise null.
- Lines starting with \"You:\" are the person recording; \"Others:\" are everyone else.";

pub fn chunk_prompt(chunk: &str, lang_hint: &str) -> String {
    format!(
        "/no_think\nSummarize this part of a meeting transcript. Write in {}.\n{}\n\nTranscript:\n{}\n",
        language_name(lang_hint),
        RULES.replace("SCHEMA", SCHEMA),
        chunk
    )
}

pub fn merge_prompt(partials: &[Summary], lang_hint: &str) -> String {
    let parts = partials
        .iter()
        .map(|p| serde_json::to_string(p).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "/no_think\nThese are summaries of consecutive parts of one meeting. Merge them into one summary: combine topics that are the same, keep every decision and action item once. Write in {}.\n{}\n\nPart summaries:\n{}\n",
        language_name(lang_hint),
        RULES.replace("SCHEMA", SCHEMA),
        parts
    )
}
