//! Transcript lines: `[HH:MM:SS] You: text`.
use crate::types::Segment;

pub fn render_transcript_lines(segs: &[Segment]) -> String {
    segs.iter()
        .map(|s| {
            let t = s.start_ms / 1000;
            format!("[{:02}:{:02}:{:02}] {}: {}", t / 3600, t / 60 % 60, t % 60, s.track.label(), s.text)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Segment, Track};

    #[test]
    fn renders_timestamp_and_label() {
        let s = Segment { track: Track::Mic, start_ms: 3_723_000, end_ms: 3_724_000,
                          text: "Hoi".into(), lang: None, rms: 0.1 };
        let o = Segment { track: Track::System, start_ms: 5_000, ..s.clone() };
        assert_eq!(render_transcript_lines(&[s]), "[01:02:03] You: Hoi");
        assert_eq!(render_transcript_lines(&[o.clone(), o]),
                   "[00:00:05] Others: Hoi\n[00:00:05] Others: Hoi");
    }
}
