//! Terminal output buffer and the plain-text line tap (port of `terminal.go`).

use regex::Regex;
use std::sync::LazyLock;

/// How much recent output of a command is kept for a UI that opens late. The
/// buffer may grow to twice this before it is trimmed.
pub(crate) const MAX_TERM_BUFFER: usize = 1 << 20;
/// Bounds the text kept while waiting for a newline.
pub(crate) const MAX_TERM_LINE: usize = 64 * 1024;

/// Keeps the most recent output of one terminal and counts all of it.
#[derive(Default)]
pub(crate) struct TermBuffer {
    pub data: Vec<u8>,
    pub total: i64,
    pub last_byte: u8,
}

impl TermBuffer {
    /// Appends `p` and returns the offset `p` starts at.
    pub fn add(&mut self, p: &[u8]) -> i64 {
        let start = self.total;
        if p.is_empty() {
            return start;
        }
        self.data.extend_from_slice(p);
        self.total += p.len() as i64;
        self.last_byte = p[p.len() - 1];
        if self.data.len() > 2 * MAX_TERM_BUFFER {
            let cut = self.data.len() - MAX_TERM_BUFFER;
            self.data.drain(..cut);
        }
        start
    }

    /// A copy of the buffered output, starting at a line boundary when older
    /// output was dropped so it never begins inside an escape sequence.
    pub fn snapshot(&self) -> Vec<u8> {
        let mut data = &self.data[..];
        if data.len() > MAX_TERM_BUFFER {
            data = &data[data.len() - MAX_TERM_BUFFER..];
        }
        if (data.len() as i64) < self.total
            && let Some(i) = data.iter().position(|&b| b == b'\n')
            && i < 16 * 1024
        {
            data = &data[i + 1..];
        }
        data.to_vec()
    }
}

/// Cursor movements a terminal uses instead of a line feed (H, f, E, B, d);
/// line-based matching treats them as line breaks.
static CURSOR_MOVE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*[HfEBd]").expect("valid regex"));
static ANSI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[()][0-9A-Za-z]|\x1b[=>78]",
    )
    .expect("valid regex")
});

pub(crate) fn strip_ansi(s: &str) -> String {
    ANSI_RE.replace_all(s, "").into_owned()
}

/// Turns raw terminal output into plain-text lines (for ready-URL detection
/// and diagnostics) without touching the output itself.
#[derive(Default)]
pub(crate) struct LineTap {
    pending: Vec<u8>,
    pub truncated: bool,
    /// Diagnostics keep the error prefix of oversized lines; URL detection
    /// keeps the tail.
    pub keep_start: bool,
}

impl LineTap {
    pub fn keeping_start() -> Self {
        LineTap {
            keep_start: true,
            ..Default::default()
        }
    }

    /// Adds the unfinished end of a line to `pending`, bounded: the start is
    /// kept by not copying what does not fit, the tail by dropping the front
    /// (at most once per chunk).
    fn push_partial(&mut self, part: &[u8]) {
        let room = MAX_TERM_LINE.saturating_sub(self.pending.len());
        if part.len() <= room {
            self.pending.extend_from_slice(part);
            return;
        }
        self.truncated = true;
        if self.keep_start {
            self.pending.extend_from_slice(&part[..room]);
        } else if part.len() >= MAX_TERM_LINE {
            self.pending.clear();
            self.pending
                .extend_from_slice(&part[part.len() - MAX_TERM_LINE..]);
        } else {
            self.pending.drain(..part.len() - room);
            self.pending.extend_from_slice(part);
        }
    }

    /// Adds a chunk and returns the lines it completed. Only the new bytes
    /// are searched for a line end.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        let Some(cut) = chunk.iter().rposition(|&b| b == b'\r' || b == b'\n') else {
            self.push_partial(chunk);
            return Vec::new();
        };
        let lines = if self.pending.is_empty() {
            plain_lines(&chunk[..=cut])
        } else {
            let mut complete = std::mem::take(&mut self.pending);
            complete.extend_from_slice(&chunk[..=cut]);
            let lines = plain_lines(&complete);
            // Reuse the allocation for the next unfinished line.
            complete.clear();
            self.pending = complete;
            lines
        };
        self.push_partial(&chunk[cut + 1..]);
        lines
    }

    /// Returns the unfinished last line.
    pub fn flush(&mut self) -> Vec<String> {
        plain_lines(&std::mem::take(&mut self.pending))
    }
}

fn plain_lines(raw: &[u8]) -> Vec<String> {
    let has_escape = raw.contains(&0x1b);
    let raw = String::from_utf8_lossy(raw);
    let stripped;
    let text: &str = if has_escape {
        stripped = strip_ansi(&CURSOR_MOVE_RE.replace_all(&raw, "\n"));
        &stripped
    } else {
        &raw
    };
    text.split(['\n', '\r'])
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// Renders text as a dimmed terminal line, used for the app's own messages
/// inside a command's output.
pub(crate) fn dim_line(text: &str) -> Vec<u8> {
    format!("\x1b[2m{}\x1b[0m\r\n", text.trim_end_matches(['\r', '\n'])).into_bytes()
}

/// Renders text as a red terminal line.
pub(crate) fn red_line(text: &str) -> Vec<u8> {
    format!("\x1b[31m{}\x1b[0m\r\n", text.trim_end_matches(['\r', '\n'])).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_buffer_keeps_recent_output_and_counts_all() {
        let mut b = TermBuffer::default();
        assert_eq!(b.add(b"one\n"), 0);
        assert_eq!(b.add(b"two\n"), 4);
        assert_eq!(
            (
                String::from_utf8(b.snapshot()).unwrap(),
                b.total,
                b.last_byte
            ),
            ("one\ntwo\n".to_string(), 8, b'\n')
        );

        // Past the cap the oldest output goes, but the total keeps counting and
        // the snapshot restarts on a line boundary.
        let mut big = TermBuffer::default();
        let mut line = vec![b'x'; 99];
        line.push(b'\n');
        for _ in 0..(3 * MAX_TERM_BUFFER) / line.len() {
            big.add(&line);
        }
        let snap = big.snapshot();
        assert!(
            snap.len() <= MAX_TERM_BUFFER && snap.len() >= MAX_TERM_BUFFER - line.len(),
            "snapshot size = {}",
            snap.len()
        );
        assert!(
            snap.starts_with(&line) && snap.ends_with(&line),
            "snapshot must hold whole lines"
        );
        assert!(big.total >= (3 * MAX_TERM_BUFFER - line.len()) as i64);
    }

    #[test]
    fn line_tap() {
        let mut tap = LineTap::default();
        // A line split over chunks, colors, and a cursor move instead of a newline.
        assert!(tap.feed(b"\x1b[32m  Local:").is_empty());
        let got = tap.feed(b"   http://localhost:5173/\x1b[0m\r\nnext\x1b[2;1Hthird\r\n\r\n");
        assert_eq!(got, ["  Local:   http://localhost:5173/", "next", "third"]);
        tap.feed(b"no newline yet");
        assert_eq!(tap.flush(), ["no newline yet"]);
    }

    #[test]
    fn oversized_pending_is_bounded() {
        let mut tail = LineTap::default();
        tail.feed(&vec![b'a'; MAX_TERM_LINE + 10]);
        assert!(tail.truncated);
        let mut head = LineTap::keeping_start();
        head.feed(&[b"start".as_slice(), &vec![b'a'; MAX_TERM_LINE]].concat());
        assert!(head.flush()[0].starts_with("start"));
    }

    #[test]
    fn dim_and_red_lines() {
        assert_eq!(dim_line("hi\r\n"), b"\x1b[2mhi\x1b[0m\r\n");
        assert_eq!(red_line("bad"), b"\x1b[31mbad\x1b[0m\r\n");
    }
}
