//! Merge the "You" and "Others" tracks into one time-ordered list.
use crate::types::Segment;

const MIN_OVERLAP: f64 = 0.5;
const MIN_SIMILARITY: f64 = 0.8;

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_duplicate(a: &Segment, b: &Segment) -> bool {
    let overlap = a.end_ms.min(b.end_ms).saturating_sub(a.start_ms.max(b.start_ms)) as f64;
    let shorter = (a.end_ms - a.start_ms).min(b.end_ms - b.start_ms).max(1) as f64;
    overlap / shorter >= MIN_OVERLAP
        && strsim::normalized_levenshtein(&normalize(&a.text), &normalize(&b.text)) >= MIN_SIMILARITY
}

/// Sorted by start time. The same utterance heard on both tracks is kept once,
/// from the louder track.
pub fn merge_tracks(mic: Vec<Segment>, system: Vec<Segment>) -> Vec<Segment> {
    let mut keep_mic = vec![true; mic.len()];
    let mut keep_sys = vec![true; system.len()];
    for (i, m) in mic.iter().enumerate() {
        for (j, s) in system.iter().enumerate() {
            if keep_sys[j] && is_duplicate(m, s) {
                if m.rms >= s.rms { keep_sys[j] = false } else { keep_mic[i] = false }
                break;
            }
        }
    }
    let mut out: Vec<Segment> = mic.into_iter().zip(keep_mic).filter(|(_, k)| *k).map(|(s, _)| s)
        .chain(system.into_iter().zip(keep_sys).filter(|(_, k)| *k).map(|(s, _)| s))
        .collect();
    out.sort_by_key(|s| s.start_ms);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Segment, Track};

    fn seg(track: Track, s: u64, e: u64, text: &str, rms: f32) -> Segment {
        Segment { track, start_ms: s, end_ms: e, text: text.into(), lang: None, rms }
    }

    #[test]
    fn interleaves_by_time() {
        let out = merge_tracks(
            vec![seg(Track::Mic, 0, 500, "a", 0.1), seg(Track::Mic, 2000, 2500, "c", 0.1)],
            vec![seg(Track::System, 1000, 1500, "b", 0.1)],
        );
        let tracks: Vec<Track> = out.iter().map(|s| s.track).collect();
        assert_eq!(tracks, vec![Track::Mic, Track::System, Track::Mic]);
    }

    #[test]
    fn drops_leaked_duplicate() {
        let out = merge_tracks(
            vec![seg(Track::Mic, 10_200, 13_100, "we moeten het budget afronden.", 0.05)],
            vec![seg(Track::System, 10_000, 13_000, "We moeten het budget afronden", 0.3)],
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].track, Track::System);
    }

    #[test]
    fn keeps_crosstalk_with_different_text() {
        let out = merge_tracks(
            vec![seg(Track::Mic, 10_000, 13_000, "Ja dat klopt helemaal", 0.2)],
            vec![seg(Track::System, 10_500, 12_500, "Wanneer is de deadline eigenlijk", 0.3)],
        );
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn empty_inputs() {
        assert!(merge_tracks(vec![], vec![]).is_empty());
    }
}
