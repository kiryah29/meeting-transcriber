//! Rule-based transcript cleanup (no LLM): fillers, repeats, spacing, capitals.
use regex::Regex;
use std::sync::OnceLock;

const PHRASES: &str = "zeg maar|nou ja|you know|like";
/// Words that are legitimately doubled ("ik denk dat dat klopt", "had had").
const VALID_DOUBLES: &[&str] = &["dat", "die", "had", "that"];

struct Rules {
    between_commas: Regex,
    before_end: Regex,
    sentence_start: Regex,
    fillers: Regex,
    space_before_punct: Regex,
    no_space_after_punct: Regex,
}

fn rules() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| Rules {
        between_commas: Regex::new(&format!(r"(?i),\s*(?:{PHRASES})\s*,")).unwrap(),
        before_end: Regex::new(&format!(r"(?i),\s*(?:{PHRASES})\s*([.!?]|$)")).unwrap(),
        sentence_start: Regex::new(&format!(r"(?i)(^|[.!?]\s+)(?:{PHRASES})\s*,\s*")).unwrap(),
        fillers: Regex::new(r"(?i)\b(?:uhm|uh|ehm|eh|um)\b,?").unwrap(),
        space_before_punct: Regex::new(r"\s+([.,!?;:])").unwrap(),
        // Only before a capital: "hello.World" is a missing space, "site.com" and "o.a." are not.
        no_space_after_punct: Regex::new(r"([.!?])(\p{Lu})").unwrap(),
    })
}

fn collapse_repeats(s: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for w in s.split_whitespace() {
        let same = out.last().is_some_and(|p| {
            p.to_lowercase() == w.to_lowercase()
                && p.chars().all(|c| c.is_alphanumeric())
                && !VALID_DOUBLES.contains(&w.to_lowercase().as_str())
        });
        if !same {
            out.push(w);
        }
    }
    out.join(" ")
}

/// "o.a.", "e.g.", "a." — a full stop that does not end a sentence.
fn is_abbreviation(word: &str) -> bool {
    let body = word.trim_end_matches('.');
    body.contains('.') || body.chars().count() == 1
}

fn upper_first(w: &str) -> String {
    let mut c = w.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Capitalize the first word and words after a sentence end (whitespace-separated).
fn capitalize_sentences(s: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut new_sentence = true;
    for w in s.split(' ') {
        out.push(if new_sentence { upper_first(w) } else { w.to_string() });
        if !w.is_empty() {
            new_sentence = (w.ends_with(['!', '?']) || w.ends_with('.')) && !is_abbreviation(w);
        }
    }
    out.join(" ")
}

pub fn clean_text(s: &str) -> String {
    let r = rules();
    let mut t = r.between_commas.replace_all(s, " ").into_owned();
    t = r.before_end.replace_all(&t, "$1").into_owned();
    t = r.sentence_start.replace_all(&t, "$1").into_owned();
    t = r.fillers.replace_all(&t, " ").into_owned();
    t = r.space_before_punct.replace_all(&t, "$1").into_owned();
    t = r.no_space_after_punct.replace_all(&t, "$1 $2").into_owned();
    t = collapse_repeats(&t);
    capitalize_sentences(t.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_standalone_fillers() {
        assert_eq!(clean_text("uh ik denk eh dat uhm het werkt"), "Ik denk dat het werkt");
    }
    #[test]
    fn removes_dutch_phrases() {
        assert_eq!(clean_text("het is, zeg maar, klaar. nou ja, prima"), "Het is klaar. Prima");
    }
    #[test]
    fn english_filler_only_when_comma_delimited() {
        assert_eq!(clean_text("It was, like, fine, you know."), "It was fine.");
        assert_eq!(clean_text("I like this"), "I like this");
    }
    #[test]
    fn collapses_repeats() {
        assert_eq!(clean_text("the the plan plan"), "The plan");
    }
    #[test]
    fn keeps_grammatical_doubles() {
        assert_eq!(clean_text("ik denk dat dat klopt"), "Ik denk dat dat klopt");
        assert_eq!(clean_text("she had had enough"), "She had had enough");
    }
    #[test]
    fn keeps_urls_and_abbreviations() {
        assert_eq!(clean_text("kijk op tilburgdanceplatform.com o.a. voor info"),
                   "Kijk op tilburgdanceplatform.com o.a. voor info");
    }
    #[test]
    fn fixes_spacing_and_capitals() {
        assert_eq!(clean_text("hello .  world"), "Hello. World");
    }
}
