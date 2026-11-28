//! The terminal model: an `alacritty_terminal` grid fed with the runner's raw
//! bytes, plus the offset bookkeeping that joins the `runner.output` catch-up
//! to the live `LogEvent` stream (the same rule as `logs-panel.tsx`).

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;

pub const SCROLLBACK: usize = 10_000;

/// What the emulator asks of its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermEvent {
    /// A reply to a query (cursor position, device attributes, ...) that must
    /// go back to the program's input.
    PtyWrite(String),
    /// OSC 52: the program wants this text on the clipboard. The clipboard is
    /// never read for it.
    ClipboardStore(String),
}

/// Collects the events of one emulator.
#[derive(Clone, Default)]
pub struct Listener(Arc<Mutex<Vec<TermEvent>>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let e = match event {
            Event::PtyWrite(s) => TermEvent::PtyWrite(s),
            Event::ClipboardStore(_, s) => TermEvent::ClipboardStore(s),
            _ => return,
        };
        if let Ok(mut q) = self.0.lock() {
            q.push(e);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermSize {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct TermState {
    pub term: Term<Listener>,
    events: Listener,
    parser: Processor,
    pub size: TermSize,
    /// Bytes of the command's output consumed so far (the next expected
    /// `LogEvent.offset`).
    pub end: i64,
    /// A catch-up fetch is in flight; live chunks wait in `pending`.
    pub loading: bool,
    pending: Vec<(i64, Vec<u8>)>,
    /// Total bytes ever fed, for the throughput figures.
    pub fed_bytes: u64,
}

impl TermState {
    pub fn new(cols: usize, rows: usize) -> Self {
        let size = TermSize {
            cols: cols.max(2),
            rows: rows.max(1),
        };
        let config = Config {
            scrolling_history: SCROLLBACK,
            ..Config::default()
        };
        let events = Listener::default();
        Self {
            term: Term::new(config, &size, events.clone()),
            events,
            parser: Processor::new(),
            size,
            end: 0,
            loading: false,
            pending: Vec::new(),
            fed_bytes: 0,
        }
    }

    /// Feeds raw bytes to the emulator.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.fed_bytes += bytes.len() as u64;
        self.parser.advance(&mut self.term, bytes);
    }

    /// The events raised since the last call.
    pub fn take_events(&mut self) -> Vec<TermEvent> {
        self.events
            .0
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    /// A new session: forget everything.
    pub fn reset(&mut self) {
        *self = TermState::new(self.size.cols, self.size.rows);
    }

    /// Applies one live chunk. `offset` is the number of bytes the command had
    /// produced before it; bytes already seen (from the catch-up) are dropped.
    /// Returns whether anything changed.
    pub fn apply_chunk(&mut self, offset: i64, bytes: &[u8]) -> bool {
        if self.loading {
            self.pending.push((offset, bytes.to_vec()));
            return false;
        }
        let chunk_end = offset + bytes.len() as i64;
        if chunk_end <= self.end {
            return false;
        }
        let skip = (self.end - offset).max(0) as usize;
        self.feed(&bytes[skip..]);
        self.end = chunk_end;
        true
    }

    /// Replaces the screen with the catch-up output (`end` = bytes produced
    /// so far), then replays the chunks that arrived while it was loading.
    pub fn apply_catch_up(&mut self, bytes: &[u8], end: i64) {
        // The live stream may already be ahead of the snapshot.
        if self.end <= end {
            let (cols, rows) = (self.size.cols, self.size.rows);
            let mut fresh = TermState::new(cols, rows);
            fresh.fed_bytes = self.fed_bytes;
            fresh.pending = std::mem::take(&mut self.pending);
            *self = fresh;
            self.feed(bytes);
            // The snapshot replays old output: its queries were answered then.
            self.take_events();
            self.end = end;
        }
        self.loading = false;
        for (offset, chunk) in std::mem::take(&mut self.pending) {
            self.apply_chunk(offset, &chunk);
        }
    }

    /// Resizes the grid; returns whether the size changed.
    pub fn resize(&mut self, cols: usize, rows: usize) -> bool {
        let size = TermSize {
            cols: cols.max(2),
            rows: rows.max(1),
        };
        if size == self.size {
            return false;
        }
        self.size = size;
        self.term.resize(size);
        true
    }

    pub fn scroll_lines(&mut self, lines: i32) {
        if lines != 0 {
            self.term.scroll_display(Scroll::Delta(lines));
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn history_size(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Viewport (row, col) to a grid point, honoring the scroll offset.
    pub fn viewport_point(&self, row: usize, col: usize) -> Point {
        Point::new(
            Line(row as i32 - self.display_offset() as i32),
            Column(col.min(self.size.cols - 1)),
        )
    }

    pub fn start_selection(&mut self, point: Point, side: Side) {
        self.term.selection = Some(Selection::new(SelectionType::Simple, point, side));
    }

    pub fn update_selection(&mut self, point: Point, side: Side) {
        if let Some(sel) = self.term.selection.as_mut() {
            sel.update(point, side);
        }
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    pub fn selected_text(&self) -> Option<String> {
        self.term.selection_to_string().filter(|s| !s.is_empty())
    }

    /// The URL under a viewport cell, if any (`WebLinksAddon`).
    pub fn url_at(&self, row: usize, col: usize) -> Option<String> {
        let line = Line(row as i32 - self.display_offset() as i32);
        let cells = &self.term.grid()[line];
        // One char per column; the right half of a wide char counts as blank.
        let chars: Vec<char> = (0..self.size.cols)
            .map(|c| {
                let cell = &cells[Column(c)];
                if cell
                    .flags
                    .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER)
                    || cell.c == '\0'
                {
                    ' '
                } else {
                    cell.c
                }
            })
            .collect();
        url_in(&chars, col)
    }

    /// The text of one visible row (trailing blanks trimmed), for tests.
    pub fn row_text(&self, row: usize) -> String {
        let line = Line(row as i32 - self.display_offset() as i32);
        let cells = &self.term.grid()[line];
        let mut s = String::new();
        for c in 0..self.size.cols {
            let cell = &cells[Column(c)];
            if !cell
                .flags
                .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER)
            {
                s.push(cell.c);
            }
        }
        s.trim_end().to_string()
    }
}

/// The `http(s)://` URL covering column `col` of a row of chars.
pub fn url_in(chars: &[char], col: usize) -> Option<String> {
    let text: String = chars.iter().collect();
    let mut from = 0;
    while let Some(i) = text[from..].find("http") {
        let start_byte = from + i;
        let rest = &text[start_byte..];
        if rest.starts_with("http://") || rest.starts_with("https://") {
            let mut end = rest
                .find(|c: char| c.is_whitespace() || "<>\"'`".contains(c))
                .unwrap_or(rest.len());
            while let Some(c) = rest[..end].chars().next_back() {
                if !".,;:!?)]}".contains(c) {
                    break;
                }
                end -= c.len_utf8();
            }
            let start = text[..start_byte].chars().count();
            let len = rest[..end].chars().count();
            if col >= start && col < start + len {
                return Some(rest[..end].to_string());
            }
        }
        from = start_byte + "http".len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_urls_under_a_column() {
        let row: Vec<char> = "Local: http://localhost:5173/, ok".chars().collect();
        assert_eq!(url_in(&row, 3), None);
        assert_eq!(url_in(&row, 7).as_deref(), Some("http://localhost:5173/"));
        assert_eq!(url_in(&row, 29), None);
        assert_eq!(url_in(&row, 31), None);
    }

    #[test]
    fn queries_and_osc52_become_events() {
        let mut t = TermState::new(20, 4);
        t.feed(b"\x1b[6n");
        t.feed(b"\x1b]52;c;aGk=\x07");
        let events = t.take_events();
        assert!(events.contains(&TermEvent::PtyWrite("\x1b[1;1R".into())));
        assert!(events.contains(&TermEvent::ClipboardStore("hi".into())));
        assert!(t.take_events().is_empty());
    }

    #[test]
    fn feeds_text_and_colors() {
        let mut t = TermState::new(20, 4);
        t.feed(b"hello\r\n\x1b[31mred\x1b[0m world");
        assert_eq!(t.row_text(0), "hello");
        assert_eq!(t.row_text(1), "red world");
        let cell = &t.term.grid()[Line(1)][Column(0)];
        assert_eq!(
            cell.fg,
            alacritty_terminal::vte::ansi::Color::Named(
                alacritty_terminal::vte::ansi::NamedColor::Red
            )
        );
    }

    #[test]
    fn wide_chars_take_two_columns() {
        let mut t = TermState::new(10, 2);
        t.feed("a\u{4e2d}b".as_bytes());
        let row = &t.term.grid()[Line(0)];
        assert!(
            row[Column(1)]
                .flags
                .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR)
        );
        assert_eq!(row[Column(3)].c, 'b');
        assert_eq!(t.row_text(0), "a\u{4e2d}b");
    }

    #[test]
    fn offsets_join_catch_up_and_live_chunks() {
        let mut t = TermState::new(20, 4);
        t.loading = true;
        // Arrives while the snapshot is in flight: overlaps it by 3 bytes.
        t.apply_chunk(3, b"lo\r\nmore");
        t.apply_catch_up(b"hel", 3);
        assert!(!t.loading);
        assert_eq!(t.end, 11);
        assert_eq!(t.row_text(0), "hello");
        assert_eq!(t.row_text(1), "more");
        // A duplicate chunk is dropped.
        assert!(!t.apply_chunk(3, b"lo"));
        // A partial overlap keeps only the new tail.
        assert!(t.apply_chunk(9, b"reXY"));
        assert_eq!(t.end, 13);
        assert_eq!(t.row_text(1), "moreXY");
    }

    #[test]
    fn scrollback_and_scroll() {
        let mut t = TermState::new(10, 3);
        for i in 0..50 {
            t.feed(format!("line{i}\r\n").as_bytes());
        }
        assert!(t.history_size() >= 40);
        assert_eq!(t.display_offset(), 0);
        t.scroll_lines(10);
        assert_eq!(t.display_offset(), 10);
        t.scroll_to_bottom();
        assert_eq!(t.display_offset(), 0);
    }

    #[test]
    fn selection_copies_text() {
        let mut t = TermState::new(20, 3);
        t.feed(b"hello world");
        t.start_selection(t.viewport_point(0, 0), Side::Left);
        t.update_selection(t.viewport_point(0, 4), Side::Right);
        assert_eq!(t.selected_text().as_deref(), Some("hello"));
        t.clear_selection();
        assert!(t.selected_text().is_none());
    }

    #[test]
    fn resize_reports_change() {
        let mut t = TermState::new(10, 3);
        assert!(!t.resize(10, 3));
        assert!(t.resize(30, 8));
        assert_eq!((t.size.cols, t.size.rows), (30, 8));
    }
}
