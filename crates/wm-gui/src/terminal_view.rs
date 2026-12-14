//! The terminal pane: a GPUI view over [`TermState`] with a custom element
//! that paints the grid (colors, wide chars, cursor, selection), handles the
//! mouse wheel, mouse selection and copy, and reports its size in cells.
//!
//! Adapted from the approach of Zed's `terminal_view` element: cells are laid
//! out per row into background rectangles and shaped text segments that start
//! at an exact cell column, so proportional fallbacks and wide characters can
//! never drift the grid.

use alacritty_terminal::index::Side;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Rgb};
use gpui::{
    App, Bounds, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, Font, FontStyle,
    FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollEvent, SharedString,
    Styled, TextRun, UnderlineStyle, Window, canvas, div, fill, point, px, rgb, size,
};

use crate::term::{TermEvent, TermState};

pub const FONT_FAMILY: &str = "Consolas";
pub const FONT_SIZE: f32 = 13.0;

/// Terminal palette: default colors and the 16 ANSI colors.
#[derive(Clone)]
pub struct Palette {
    pub fg: Hsla,
    pub bg: Hsla,
    pub cursor: Hsla,
    pub selection: Hsla,
    pub ansi: [Hsla; 16],
}

fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

impl Palette {
    /// The `DARK` theme of `terminal.tsx`.
    pub fn dark() -> Self {
        Self {
            fg: hex(0xd4d4d8),
            bg: hex(0x0b0b0d),
            cursor: hex(0xd4d4d8),
            selection: Hsla {
                a: 0.45,
                ..hex(0x71717a)
            },
            ansi: [
                hex(0x27272a),
                hex(0xf87171),
                hex(0x4ade80),
                hex(0xfacc15),
                hex(0x60a5fa),
                hex(0xc084fc),
                hex(0x22d3ee),
                hex(0xe4e4e7),
                hex(0x71717a),
                hex(0xfca5a5),
                hex(0x86efac),
                hex(0xfde047),
                hex(0x93c5fd),
                hex(0xd8b4fe),
                hex(0x67e8f9),
                hex(0xfafafa),
            ],
        }
    }

    /// The `LIGHT` theme of `terminal.tsx`.
    pub fn light() -> Self {
        Self {
            fg: hex(0x18181b),
            bg: hex(0xfafafa),
            cursor: hex(0x18181b),
            selection: Hsla {
                a: 0.5,
                ..hex(0xa1a1aa)
            },
            ansi: [
                hex(0x18181b),
                hex(0xdc2626),
                hex(0x15803d),
                hex(0xa16207),
                hex(0x2563eb),
                hex(0x9333ea),
                hex(0x0e7490),
                hex(0x52525b),
                hex(0x71717a),
                hex(0xef4444),
                hex(0x16a34a),
                hex(0xca8a04),
                hex(0x3b82f6),
                hex(0xa855f7),
                hex(0x0891b2),
                hex(0x27272a),
            ],
        }
    }
}

fn rgb_to_hsla(c: Rgb) -> Hsla {
    rgb(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32).into()
}

/// Resolves a cell color (named, indexed or 24-bit), honoring colors the
/// program changed through OSC sequences.
pub fn resolve_color(
    color: AnsiColor,
    palette: &Palette,
    dynamic: &alacritty_terminal::term::color::Colors,
) -> Hsla {
    match color {
        AnsiColor::Spec(c) => rgb_to_hsla(c),
        AnsiColor::Named(n) => {
            let idx = n as usize;
            if let Some(c) = dynamic[idx] {
                return rgb_to_hsla(c);
            }
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => palette.fg,
                NamedColor::DimForeground => dim(palette.fg),
                NamedColor::Background => palette.bg,
                NamedColor::Cursor => palette.cursor,
                _ if idx < 16 => palette.ansi[idx],
                _ if (259..=266).contains(&idx) => dim(palette.ansi[idx - 259]),
                _ => palette.fg,
            }
        }
        AnsiColor::Indexed(i) => {
            if let Some(c) = dynamic[i as usize] {
                return rgb_to_hsla(c);
            }
            indexed_color(i, palette)
        }
    }
}

fn dim(c: Hsla) -> Hsla {
    Hsla { a: c.a * 0.6, ..c }
}

/// The xterm 256-color table: 16 ANSI, a 6x6x6 cube, then 24 grays.
pub fn indexed_color(i: u8, palette: &Palette) -> Hsla {
    match i {
        0..=15 => palette.ansi[i as usize],
        16..=231 => {
            let n = i - 16;
            let level = |v: u8| if v == 0 { 0u32 } else { 55 + 40 * v as u32 };
            hex((level(n / 36) << 16) | (level((n / 6) % 6) << 8) | level(n % 6))
        }
        232..=255 => {
            let g = 8 + 10 * (i as u32 - 232);
            hex((g << 16) | (g << 8) | g)
        }
    }
}

/// Emitted when the pane's size in cells changes (the owner calls
/// `runner.resize`).
pub enum TerminalEvent {
    Resized { cols: u16, rows: u16 },
}

/// Emitted by an interactive pane for each keystroke or paste: the bytes to
/// send to the program (see [`crate::term_input`]).
pub struct TerminalInput(pub String);

#[derive(Clone, Copy, Default)]
struct Geometry {
    bounds: Bounds<Pixels>,
    cell_w: Pixels,
    line_h: Pixels,
}

pub struct TerminalView {
    pub state: TermState,
    pub palette: Palette,
    focus: FocusHandle,
    geometry: Geometry,
    scroll_px: Pixels,
    selecting: bool,
    /// Keystrokes become [`TerminalInput`] events (a blueprint run); the
    /// default pane is read-only.
    pub interactive: bool,
}

impl EventEmitter<TerminalEvent> for TerminalView {}
impl EventEmitter<TerminalInput> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalView {
    pub fn new(palette: Palette, cx: &mut Context<Self>) -> Self {
        Self {
            state: TermState::new(80, 24),
            palette,
            focus: cx.focus_handle(),
            geometry: Geometry::default(),
            scroll_px: px(0.),
            selecting: false,
            interactive: false,
        }
    }

    /// Feeds live output; keeps a scrolled-back view where it is.
    pub fn apply_chunk(&mut self, offset: i64, bytes: &[u8], cx: &mut Context<Self>) {
        if self.state.apply_chunk(offset, bytes) {
            self.flush_events(cx);
            cx.notify();
        }
    }

    pub fn apply_catch_up(&mut self, bytes: &[u8], end: i64, cx: &mut Context<Self>) {
        self.state.apply_catch_up(bytes, end);
        self.flush_events(cx);
        cx.notify();
    }

    /// Answers the program's queries (interactive panes only) and honors its
    /// clipboard writes (OSC 52); it can never read the clipboard.
    fn flush_events(&mut self, cx: &mut Context<Self>) {
        for event in self.state.take_events() {
            match event {
                TermEvent::PtyWrite(reply) if self.interactive => cx.emit(TerminalInput(reply)),
                TermEvent::PtyWrite(_) => {}
                TermEvent::ClipboardStore(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text))
                }
            }
        }
    }

    fn font(&self) -> Font {
        Font {
            family: SharedString::from(FONT_FAMILY),
            features: Default::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        }
    }

    /// Mouse position to (row, col, side) in the viewport.
    fn cell_at(&self, pos: Point<Pixels>) -> Option<(usize, usize, Side)> {
        let g = self.geometry;
        if g.cell_w <= px(0.) || g.line_h <= px(0.) {
            return None;
        }
        let rel = pos - g.bounds.origin;
        let x = rel.x.max(px(0.));
        let y = rel.y.max(px(0.));
        let col = ((x / g.cell_w).floor() as usize).min(self.state.size.cols - 1);
        let row = ((y / g.line_h).floor() as usize).min(self.state.size.rows - 1);
        let within = x - g.cell_w * col as f32;
        let side = if within < g.cell_w / 2. {
            Side::Left
        } else {
            Side::Right
        };
        Some((row, col, side))
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if let Some((row, col, side)) = self.cell_at(e.position) {
            let p = self.state.viewport_point(row, col);
            self.state.start_selection(p, side);
            self.selecting = true;
            cx.notify();
        }
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || !e.dragging() {
            return;
        }
        if let Some((row, col, side)) = self.cell_at(e.position) {
            let p = self.state.viewport_point(row, col);
            self.state.update_selection(p, side);
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, e: &MouseUpEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        // A click without a drag leaves an empty selection: drop it, and open
        // a URL under the pointer.
        if self.state.selected_text().is_none() {
            self.state.clear_selection();
            if let Some((row, col, _)) = self.cell_at(e.position)
                && let Some(url) = self.state.url_at(row, col)
            {
                cx.open_url(&url);
            }
            cx.notify();
        }
    }

    fn on_scroll(&mut self, e: &ScrollEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let lh = if self.geometry.line_h > px(0.) {
            self.geometry.line_h
        } else {
            px(16.)
        };
        self.scroll_px += e.delta.pixel_delta(lh).y;
        let lines = (self.scroll_px / lh).trunc() as i32;
        if lines != 0 {
            self.scroll_px -= lh * lines as f32;
            // Wheel up (positive y) goes back in history.
            self.state.scroll_lines(lines);
            cx.notify();
        }
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if self.interactive {
            self.interactive_key(e, cx);
            return;
        }
        if m.secondary(cx) && e.keystroke.key == "c" {
            self.copy(cx);
        }
    }

    /// A keystroke of an interactive pane: copy, paste, or bytes for the program.
    fn interactive_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        use crate::term_input::{Mods, encode, paste};
        let k = &e.keystroke;
        let m = k.modifiers;
        let key = k.key.as_str();
        if m.secondary(cx) && key == "c" && self.state.selected_text().is_some() {
            self.copy(cx);
            return;
        }
        let is_paste = (m.secondary(cx) && key == "v") || (m.shift && key == "insert");
        if is_paste {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let bracketed = self.state.term.mode().contains(TermMode::BRACKETED_PASTE);
                self.state.scroll_to_bottom();
                cx.emit(TerminalInput(paste(&text, bracketed)));
                cx.notify();
            }
            return;
        }
        let mods = Mods {
            control: m.control,
            alt: m.alt,
            shift: m.shift,
            platform: m.platform,
        };
        if let Some(bytes) = encode(key, k.key_char.as_deref(), mods) {
            self.state.scroll_to_bottom();
            self.state.clear_selection();
            cx.emit(TerminalInput(bytes));
            cx.notify();
        }
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.state.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Paint-time geometry: records the cell size and resizes the grid.
    fn set_geometry(&mut self, g: Geometry, cx: &mut Context<Self>) {
        self.geometry = g;
        if g.cell_w <= px(0.) || g.line_h <= px(0.) {
            return;
        }
        let cols = ((g.bounds.size.width / g.cell_w).floor() as usize).max(2);
        let rows = ((g.bounds.size.height / g.line_h).floor() as usize).max(1);
        if self.state.resize(cols, rows) {
            cx.emit(TerminalEvent::Resized {
                cols: cols as u16,
                rows: rows as u16,
            });
        }
    }
}

struct Segment {
    col: usize,
    /// Grid column right after the last cell pushed (cells, not chars:
    /// zero-width combining chars do not advance it).
    next_col: usize,
    text: String,
    runs: Vec<TextRun>,
    row: usize,
}

impl Segment {
    fn new(row: usize, col: usize) -> Self {
        Segment {
            col,
            next_col: col,
            text: String::new(),
            runs: Vec::new(),
            row,
        }
    }

    /// Whether a cell at (`row`, `col`) continues this segment.
    fn continues_at(&self, row: usize, col: usize) -> bool {
        self.row == row && self.next_col == col
    }
}

struct Layout {
    bg: Hsla,
    rects: Vec<(Bounds<Pixels>, Hsla)>,
    selection: Vec<Bounds<Pixels>>,
    sel_color: Hsla,
    segments: Vec<(Point<Pixels>, gpui::ShapedLine)>,
    cursor: Option<(Bounds<Pixels>, Hsla)>,
}

impl Render for TerminalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let bg = self.palette.bg;
        div()
            .id("terminal")
            .size_full()
            .bg(bg)
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let font = view.read(cx).font();
                        let font_size = px(FONT_SIZE);
                        let ts = window.text_system().clone();
                        let font_id = ts.resolve_font(&font);
                        let cell_w = ts
                            .advance(font_id, font_size, 'm')
                            .map(|s| s.width)
                            .unwrap_or(px(8.));
                        let line_h = (font_size * 1.3).round();
                        view.update(cx, |v, cx| {
                            v.set_geometry(
                                Geometry {
                                    bounds,
                                    cell_w,
                                    line_h,
                                },
                                cx,
                            )
                        });
                        build_layout(
                            &view.read(cx).state,
                            &view.read(cx).palette,
                            view.read(cx).interactive,
                            &font,
                            font_size,
                            bounds,
                            cell_w,
                            line_h,
                            window,
                        )
                    },
                    move |bounds, layout, window, cx| {
                        let line_h = (px(FONT_SIZE) * 1.3).round();
                        window.paint_quad(fill(bounds, layout.bg));
                        for (b, c) in &layout.rects {
                            window.paint_quad(fill(*b, *c));
                        }
                        for (origin, line) in &layout.segments {
                            let _ = line.paint(
                                *origin,
                                line_h,
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                        for b in &layout.selection {
                            window.paint_quad(fill(*b, layout.sel_color));
                        }
                        if let Some((b, c)) = layout.cursor {
                            window.paint_quad(fill(b, c));
                        }
                    },
                )
                .size_full(),
            )
    }
}

#[allow(clippy::too_many_arguments)]
fn build_layout(
    state: &TermState,
    palette: &Palette,
    interactive: bool,
    font: &Font,
    font_size: Pixels,
    bounds: Bounds<Pixels>,
    cell_w: Pixels,
    line_h: Pixels,
    window: &mut Window,
) -> Layout {
    let content = state.term.renderable_content();
    let dynamic = content.colors;
    let offset = content.display_offset as i32;
    let selection = content.selection;
    let mut rects: Vec<(Bounds<Pixels>, Hsla)> = Vec::new();
    let mut sel_rects: Vec<Bounds<Pixels>> = Vec::new();
    let mut segments: Vec<Segment> = Vec::new();
    let mut cur: Option<Segment> = None;
    // Cached to merge adjacent background cells.
    let mut last_bg: Option<(usize, usize, Hsla)> = None; // (row, end col, color)
    let mut last_sel: Option<(usize, usize)> = None;
    // Font variants built once per frame, indexed by bold | italic << 1.
    let fonts: [Font; 4] = std::array::from_fn(|i| {
        let mut f = font.clone();
        if i & 1 != 0 {
            f.weight = FontWeight::BOLD;
        }
        if i & 2 != 0 {
            f.style = FontStyle::Italic;
        }
        f
    });

    let cols = state.size.cols;
    let rows = state.size.rows;
    let cell_origin = |row: usize, col: usize| {
        point(
            bounds.origin.x + cell_w * col as f32,
            bounds.origin.y + line_h * row as f32,
        )
    };

    for indexed in content.display_iter {
        let row = indexed.point.line.0 + offset;
        if row < 0 || row as usize >= rows {
            continue;
        }
        let row = row as usize;
        let col = indexed.point.column.0;
        let cell = indexed.cell;
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let width = if cell.flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };

        let mut fg_color = cell.fg;
        // Bold turns the eight normal colors into their bright variants.
        if cell.flags.contains(Flags::BOLD)
            && let AnsiColor::Named(n) = fg_color
            && (n as usize) < 8
        {
            fg_color = AnsiColor::Indexed(n as u8 + 8);
        }
        let mut fg = resolve_color(fg_color, palette, dynamic);
        let mut bg = resolve_color(cell.bg, palette, dynamic);
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.flags.contains(Flags::DIM) {
            fg = dim(fg);
        }
        if cell.flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        let default_bg = !cell.flags.contains(Flags::INVERSE)
            && cell.bg == AnsiColor::Named(NamedColor::Background);

        // Background rectangle (merged with the previous cell when possible).
        if !default_bg {
            match &mut last_bg {
                Some((r, end, c)) if *r == row && *end == col && *c == bg => {
                    *end = col + width;
                    let (b, _) = rects.last_mut().unwrap();
                    b.size.width = cell_origin(row, *end).x - b.origin.x;
                }
                _ => {
                    rects.push((
                        Bounds {
                            origin: cell_origin(row, col),
                            size: size(cell_w * width as f32, line_h),
                        },
                        bg,
                    ));
                    last_bg = Some((row, col + width, bg));
                }
            }
        }

        // Selection rectangle.
        if let Some(sel) = &selection
            && sel.contains(indexed.point)
        {
            match &mut last_sel {
                Some((r, end)) if *r == row && *end == col => {
                    *end = col + width;
                    let b = sel_rects.last_mut().unwrap();
                    b.size.width = cell_origin(row, *end).x - b.origin.x;
                }
                _ => {
                    sel_rects.push(Bounds {
                        origin: cell_origin(row, col),
                        size: size(cell_w * width as f32, line_h),
                    });
                    last_sel = Some((row, col + width));
                }
            }
        }

        // Text.
        let blank = cell.c == ' ' || cell.c == '\0';
        let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
        if blank && !underline && cur.is_none() {
            continue;
        }
        // Break the segment on a row change, a gap, or around wide chars.
        let contiguous = cur.as_ref().is_some_and(|s| s.continues_at(row, col));
        if !contiguous || width == 2 {
            if let Some(s) = cur.take() {
                segments.push(s);
            }
            if blank && !underline {
                continue;
            }
            cur = Some(Segment::new(row, col));
        }
        let ch = if cell.c == '\0' { ' ' } else { cell.c };
        let seg = cur.as_mut().unwrap();
        let start_len = seg.text.len();
        seg.text.push(ch);
        if let Some(extra) = cell.zerowidth() {
            seg.text.extend(extra.iter());
        }
        seg.next_col = col + width;
        let added = seg.text.len() - start_len;
        let bold = cell.flags.contains(Flags::BOLD);
        let italic = cell.flags.contains(Flags::ITALIC);
        let underline_style = underline.then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(fg),
            wavy: cell.flags.contains(Flags::UNDERCURL),
        });
        let font_variant = &fonts[bold as usize | ((italic as usize) << 1)];
        match seg.runs.last_mut() {
            Some(last)
                if last.color == fg
                    && last.underline == underline_style
                    && last.font == *font_variant =>
            {
                last.len += added;
            }
            _ => seg.runs.push(TextRun {
                len: added,
                font: font_variant.clone(),
                color: fg,
                background_color: None,
                underline: underline_style,
                strikethrough: None,
            }),
        }
        if width == 2 {
            segments.push(cur.take().unwrap());
        }
    }
    if let Some(s) = cur.take() {
        segments.push(s);
    }

    let ts = window.text_system().clone();
    let shaped = segments
        .into_iter()
        .filter_map(|mut s| {
            // Trailing blanks only cost shaping time.
            let trimmed = s.text.trim_end_matches(' ').len();
            if trimmed == 0 {
                return None;
            }
            if trimmed < s.text.len() {
                s.text.truncate(trimmed);
                let mut left = trimmed;
                s.runs.retain_mut(|r| {
                    if left == 0 {
                        return false;
                    }
                    r.len = r.len.min(left);
                    left -= r.len;
                    true
                });
            }
            let line = ts.shape_line(SharedString::from(s.text), font_size, &s.runs, None);
            Some((cell_origin(s.row, s.col), line))
        })
        .collect();

    // Cursor: only when the program shows it and the view is not scrolled back.
    let cursor = {
        let c = content.cursor;
        // A read-only pane has no caret to show.
        let visible = interactive
            && content.mode.contains(TermMode::SHOW_CURSOR)
            && c.shape != CursorShape::Hidden
            && offset == 0;
        let row = c.point.line.0;
        if visible && row >= 0 && (row as usize) < rows && c.point.column.0 < cols {
            let o = cell_origin(row as usize, c.point.column.0);
            let col = Hsla {
                a: 0.7,
                ..palette.cursor
            };
            let b = match c.shape {
                CursorShape::Underline => Bounds {
                    origin: point(o.x, o.y + line_h - px(2.)),
                    size: size(cell_w, px(2.)),
                },
                CursorShape::Beam => Bounds {
                    origin: o,
                    size: size(px(2.), line_h),
                },
                _ => Bounds {
                    origin: o,
                    size: size(cell_w, line_h),
                },
            };
            Some((b, col))
        } else {
            None
        }
    };

    let sel_color = palette.selection;
    Layout {
        bg: palette.bg,
        rects,
        selection: sel_rects,
        sel_color,
        segments: shaped,
        cursor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};

    #[test]
    fn segment_continuity_counts_cells_not_chars() {
        let mut s = Segment::new(3, 5);
        assert!(s.continues_at(3, 5));
        // A cell carrying a combining mark advances one column only.
        s.text.push('e');
        s.text.push('\u{301}');
        s.next_col = 6;
        assert!(s.continues_at(3, 6));
        assert!(!s.continues_at(3, 7));
        assert!(!s.continues_at(4, 6));
    }

    #[gpui::test]
    fn view_joins_catch_up_and_live_chunks(cx: &mut TestAppContext) {
        let view = cx.new(|cx| TerminalView::new(Palette::dark(), cx));
        view.update(cx, |v, _| v.state.loading = true);
        view.update(cx, |v, cx| v.apply_chunk(5, b" world\r\n", cx));
        view.update(cx, |v, cx| v.apply_catch_up(b"hello", 5, cx));
        view.read_with(cx, |v, _| {
            assert_eq!(v.state.row_text(0), "hello world");
            assert_eq!(v.state.end, 13);
        });
    }

    #[gpui::test]
    fn geometry_resizes_grid_and_emits_event(cx: &mut TestAppContext) {
        let view = cx.new(|cx| TerminalView::new(Palette::dark(), cx));
        let seen = std::rc::Rc::new(std::cell::Cell::new((0u16, 0u16)));
        let s = seen.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, ev: &TerminalEvent, _| {
                let TerminalEvent::Resized { cols, rows } = *ev;
                s.set((cols, rows));
            })
            .detach();
        });
        view.update(cx, |v, cx| {
            v.set_geometry(
                Geometry {
                    bounds: Bounds {
                        origin: point(px(0.), px(0.)),
                        size: size(px(800.), px(400.)),
                    },
                    cell_w: px(8.),
                    line_h: px(16.),
                },
                cx,
            )
        });
        assert_eq!(seen.get(), (100, 25));
        view.read_with(cx, |v, _| {
            assert_eq!((v.state.size.cols, v.state.size.rows), (100, 25))
        });
    }

    #[test]
    fn palette_resolves_indexed_colors() {
        let p = Palette::dark();
        assert_eq!(indexed_color(1, &p), p.ansi[1]);
        assert_eq!(indexed_color(16, &p), hex(0x000000));
        assert_eq!(indexed_color(231, &p), hex(0xffffff));
        assert_eq!(indexed_color(232, &p), hex(0x080808));
    }
}
