//! Helpers for the mt-spike binary that can be tested on any OS.
use std::io::BufRead;

/// Blocks until a line reading `stop` (any case, surrounding spaces ignored) or
/// the end of input; both mean the controlling app wants the recording to end.
pub fn stop_requested(r: impl BufRead) -> bool {
    for line in r.lines() {
        match line {
            Ok(l) if l.trim().eq_ignore_ascii_case("stop") => return true,
            Ok(_) => continue,
            Err(_) => return true,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn stop_on_stop_line() {
        assert!(stop_requested(Cursor::new("hello\n STOP \n")));
    }

    #[test]
    fn stop_on_eof() {
        assert!(stop_requested(Cursor::new("")));
    }
}
