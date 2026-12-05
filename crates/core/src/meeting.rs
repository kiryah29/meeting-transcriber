//! One folder per meeting: `yyyy-mm-dd HHmm <title>` holding mic.wav, system.wav,
//! live.jsonl and meeting.md.
use crate::types::Segment;
use anyhow::{Context, Result};
use chrono::NaiveDateTime;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const MAX_TITLE: usize = 80;

/// Make a title safe for a Windows folder name.
pub fn sanitize_title(s: &str) -> String {
    let replaced: String = s
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '-' } else { c })
        .take(MAX_TITLE)
        .collect();
    let trimmed = replaced.trim_end_matches(['.', ' ']).trim_start();
    if trimmed.is_empty() { "Meeting".into() } else { trimmed.into() }
}

#[derive(Debug, Clone)]
pub struct MeetingDir {
    path: PathBuf,
}

impl MeetingDir {
    pub fn create(root: &Path, started: NaiveDateTime, title: &str) -> Result<Self> {
        let base = format!("{} {}", started.format("%Y-%m-%d %H%M"), sanitize_title(title));
        let mut path = root.join(&base);
        let mut n = 2;
        while path.exists() {
            path = root.join(format!("{base} ({n})"));
            n += 1;
        }
        std::fs::create_dir_all(&path).with_context(|| format!("create {}", path.display()))?;
        Ok(Self { path })
    }

    pub fn open(path: &Path) -> Self {
        Self { path: path.to_path_buf() }
    }

    pub fn path(&self) -> &Path { &self.path }
    pub fn mic_wav(&self) -> PathBuf { self.path.join("mic.wav") }
    pub fn system_wav(&self) -> PathBuf { self.path.join("system.wav") }
    pub fn md(&self) -> PathBuf { self.path.join("meeting.md") }
    pub fn live_jsonl(&self) -> PathBuf { self.path.join("live.jsonl") }

    pub fn append_live(&self, seg: &Segment) -> Result<()> {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(self.live_jsonl())?;
        writeln!(f, "{}", serde_json::to_string(seg)?)?;
        Ok(())
    }

    /// Live draft segments; a half-written last line (crash) is skipped.
    pub fn read_live(&self) -> Result<Vec<Segment>> {
        let Ok(f) = std::fs::File::open(self.live_jsonl()) else { return Ok(Vec::new()) };
        Ok(std::io::BufReader::new(f)
            .lines()
            .map_while(|l| l.ok())
            .filter_map(|l| serde_json::from_str(&l).ok())
            .collect())
    }
}

/// Folders that have audio but no meeting.md (interrupted sessions), sorted.
pub fn find_unfinished(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut out: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .filter(|p| (p.join("mic.wav").exists() || p.join("system.wav").exists()) && !p.join("meeting.md").exists())
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Segment, Track};

    fn t() -> chrono::NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap().and_hms_opt(9, 30, 0).unwrap()
    }

    #[test]
    fn sanitizes_windows_chars() {
        assert_eq!(sanitize_title("Q4: plan/budget?"), "Q4- plan-budget-");
        assert_eq!(sanitize_title("notes. "), "notes");
        assert_eq!(sanitize_title(""), "Meeting");
        assert_eq!(sanitize_title("a\u{7}b"), "a-b");
        assert_eq!(sanitize_title(&"x".repeat(200)).len(), 80);
    }

    #[test]
    fn creates_unique_folder() {
        let root = tempfile::tempdir().unwrap();
        let a = MeetingDir::create(root.path(), t(), "Sync").unwrap();
        let b = MeetingDir::create(root.path(), t(), "Sync").unwrap();
        assert!(a.path().ends_with("2026-12-05 0930 Sync"));
        assert!(b.path().ends_with("2026-12-05 0930 Sync (2)"));
        assert!(b.path().is_dir());
    }

    #[test]
    fn finds_unfinished() {
        let root = tempfile::tempdir().unwrap();
        let done = MeetingDir::create(root.path(), t(), "Done").unwrap();
        std::fs::write(done.mic_wav(), b"x").unwrap();
        std::fs::write(done.md(), b"# x").unwrap();
        let open = MeetingDir::create(root.path(), t(), "Open").unwrap();
        std::fs::write(open.system_wav(), b"x").unwrap();
        MeetingDir::create(root.path(), t(), "Empty").unwrap();
        assert_eq!(find_unfinished(root.path()), vec![open.path().to_path_buf()]);
    }

    #[test]
    fn live_segments_roundtrip() {
        let root = tempfile::tempdir().unwrap();
        let d = MeetingDir::create(root.path(), t(), "Live").unwrap();
        assert!(d.read_live().unwrap().is_empty());
        let s = Segment { track: Track::System, start_ms: 1, end_ms: 2, text: "hoi".into(), lang: Some("nl".into()), rms: 0.1 };
        d.append_live(&s).unwrap();
        d.append_live(&s).unwrap();
        assert_eq!(d.read_live().unwrap(), vec![s.clone(), s]);
    }

    #[test]
    fn open_existing_dir() {
        let root = tempfile::tempdir().unwrap();
        let d = MeetingDir::create(root.path(), t(), "X").unwrap();
        assert_eq!(MeetingDir::open(d.path()).path(), d.path());
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn parses_folder_name() {
        let (t, title) = parse_folder_name("2026-12-05 0930 Weekly sync (2)").unwrap();
        assert_eq!(t.format("%Y-%m-%d %H:%M").to_string(), "2026-12-05 09:30");
        assert_eq!(title, "Weekly sync (2)");
        assert!(parse_folder_name("random folder").is_none());
    }
}

/// Started time and title back from a `yyyy-mm-dd HHmm <title>` folder name.
pub fn parse_folder_name(name: &str) -> Option<(NaiveDateTime, String)> {
    let (stamp, title) = (name.get(..15)?, name.get(16..)?);
    let t = NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H%M").ok()?;
    Some((t, title.to_string()))
}
