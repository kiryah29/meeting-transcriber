//! The meeting.md file: header, summary by topic, action items, transcript.
use crate::summary::Summary;
use chrono::NaiveDateTime;
use std::fmt::Write;

pub struct MeetingMeta {
    pub title: String,
    pub started: NaiveDateTime,
    pub duration_s: u64,
    /// "nl" | "en" | "mixed"
    pub language: String,
    pub draft: bool,
}

pub enum SummaryState {
    Ok(Summary),
    NoSpeech,
    Failed,
}

pub fn render_meeting_md(meta: &MeetingMeta, summary: SummaryState, transcript_lines: &str) -> String {
    let mut md = String::new();
    let _ = writeln!(md, "# {} — {}", meta.title, meta.started.format("%Y-%m-%d %H:%M"));
    let _ = writeln!(md, "Duration: {:02}:{:02} · Language: {}",
                     meta.duration_s / 3600, meta.duration_s / 60 % 60, meta.language);
    if meta.draft {
        md.push_str("> Draft transcript (live preview); final transcription failed.\n");
    }
    md.push_str("\n## Summary\n\n");
    match summary {
        SummaryState::NoSpeech => md.push_str("_No speech detected._\n"),
        SummaryState::Failed => md.push_str("_Summary failed. Use \"Re-summarize\" to try again._\n"),
        SummaryState::Ok(s) => {
            for t in &s.topics {
                let _ = writeln!(md, "### {}", t.title);
                for p in &t.points {
                    let _ = writeln!(md, "- {p}");
                }
                for d in &t.decisions {
                    let _ = writeln!(md, "- Decision: {d}");
                }
                md.push('\n');
            }
            md.push_str("## Action items\n\n");
            if s.action_items.is_empty() {
                md.push_str("_None._\n");
            }
            for a in &s.action_items {
                let owner = a.owner.as_deref().unwrap_or("(no owner)");
                let due = a.due.as_deref().map(|d| format!(" ({d})")).unwrap_or_default();
                let _ = writeln!(md, "- [ ] {owner}: {}{due}", a.task);
            }
        }
    }
    if !transcript_lines.is_empty() {
        let _ = write!(md, "\n## Transcript\n\n{transcript_lines}\n");
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::summary::{ActionItem, Summary, Topic};

    fn meta(draft: bool) -> MeetingMeta {
        MeetingMeta {
            title: "Weekoverleg".into(),
            started: chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap().and_hms_opt(9, 30, 0).unwrap(),
            duration_s: 3_725,
            language: "nl".into(),
            draft,
        }
    }
    const LINES: &str = "[00:00:01] You: Hoi\n[00:00:03] Others: Hallo";

    #[test]
    fn renders_ok_summary() {
        let s = Summary {
            language: "nl".into(),
            topics: vec![
                Topic { title: "Budget".into(), points: vec!["Te krap".into()], decisions: vec!["Extra €500".into()] },
                Topic { title: "Planning".into(), points: vec!["Uitstel".into()], decisions: vec![] },
            ],
            action_items: vec![
                ActionItem { owner: Some("Hugo".into()), task: "Budget sturen".into(), due: Some("vrijdag".into()) },
                ActionItem { owner: None, task: "Zaal boeken".into(), due: None },
            ],
        };
        let expected = "# Weekoverleg — 2026-12-05 09:30\n\
Duration: 01:02 · Language: nl\n\n\
## Summary\n\n\
### Budget\n- Te krap\n- Decision: Extra €500\n\n\
### Planning\n- Uitstel\n\n\
## Action items\n\n\
- [ ] Hugo: Budget sturen (vrijdag)\n\
- [ ] (no owner): Zaal boeken\n\n\
## Transcript\n\n\
[00:00:01] You: Hoi\n[00:00:03] Others: Hallo\n";
        assert_eq!(render_meeting_md(&meta(false), SummaryState::Ok(s), LINES), expected);
    }

    #[test]
    fn renders_no_speech() {
        let md = render_meeting_md(&meta(false), SummaryState::NoSpeech, "");
        assert!(md.contains("## Summary\n\n_No speech detected._\n"), "{md}");
        assert!(!md.contains("## Action items"));
    }

    #[test]
    fn renders_failed() {
        let md = render_meeting_md(&meta(false), SummaryState::Failed, LINES);
        assert!(md.contains("_Summary failed. Use \"Re-summarize\" to try again._"), "{md}");
        assert!(md.contains("[00:00:03] Others: Hallo"));
    }

    #[test]
    fn renders_draft_banner() {
        let md = render_meeting_md(&meta(true), SummaryState::Failed, LINES);
        assert!(md.contains("Language: nl\n> Draft transcript (live preview); final transcription failed.\n"), "{md}");
    }

    #[test]
    fn empty_action_items_say_none() {
        let s = Summary { language: "en".into(), topics: vec![], action_items: vec![] };
        assert!(render_meeting_md(&meta(false), SummaryState::Ok(s), LINES).contains("## Action items\n\n_None._\n"));
    }
}
