//! Markdown of a note: parsed with `pulldown-cmark` into a small block model
//! (pure, tested) and drawn as GPUI elements.
//!
//! The React panel showed the note's text as is (`whitespace-pre-wrap`); the
//! plan asks for markdown, so headings, emphasis, code, lists (with task
//! markers), quotes, rules and links are drawn, and line breaks inside a
//! paragraph are kept as they were typed.

use std::ops::Range;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, FontStyle, FontWeight, HighlightStyle, InteractiveText, IntoElement,
    ParentElement as _, SharedString, StrikethroughStyle, Styled as _, StyledText, UnderlineStyle,
    Window, div, px,
};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::ui::prelude::*;

/// A run of text with one style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// `Some` for a task list item (`- [x]`).
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    Code(String),
    Quote(Vec<Block>),
    /// `start` is `Some` for an ordered list.
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Rule,
}

enum Frame {
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Item {
        checked: Option<bool>,
        blocks: Vec<Block>,
    },
}

struct Builder {
    root: Vec<Block>,
    stack: Vec<Frame>,
    inline: Vec<Span>,
    bold: u32,
    italic: u32,
    strike: u32,
    link: Vec<String>,
    heading: Option<u8>,
    code: Option<String>,
}

impl Builder {
    fn push_block(&mut self, block: Block) {
        match self.stack.last_mut() {
            Some(Frame::Quote(b)) | Some(Frame::Item { blocks: b, .. }) => b.push(block),
            // A block directly in a list cannot happen; keep it anyway.
            Some(Frame::List { items, .. }) => items.push(ListItem {
                checked: None,
                blocks: vec![block],
            }),
            None => self.root.push(block),
        }
    }

    /// Text of a tight list item has no paragraph around it: close it as one.
    fn flush_inline(&mut self) {
        if !self.inline.is_empty() {
            let spans = std::mem::take(&mut self.inline);
            self.push_block(Block::Paragraph(spans));
        }
    }

    fn text(&mut self, text: &str, code: bool) {
        if text.is_empty() {
            return;
        }
        let span = Span {
            text: text.to_string(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code,
            link: self.link.last().cloned(),
        };
        // Merge neighbours with the same style so highlights stay few.
        if let Some(last) = self.inline.last_mut()
            && last.bold == span.bold
            && last.italic == span.italic
            && last.strike == span.strike
            && last.code == span.code
            && last.link == span.link
        {
            last.text.push_str(&span.text);
            return;
        }
        self.inline.push(span);
    }
}

/// Parses a note's text.
pub fn parse(src: &str) -> Vec<Block> {
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut b = Builder {
        root: Vec::new(),
        stack: Vec::new(),
        inline: Vec::new(),
        bold: 0,
        italic: 0,
        strike: 0,
        link: Vec::new(),
        heading: None,
        code: None,
    };
    for event in Parser::new_ext(src, options) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {}
                Tag::Heading { level, .. } => b.heading = Some(level as u8),
                Tag::BlockQuote(_) => {
                    b.flush_inline();
                    b.stack.push(Frame::Quote(Vec::new()));
                }
                Tag::CodeBlock(kind) => {
                    b.flush_inline();
                    let _ = matches!(kind, CodeBlockKind::Fenced(_));
                    b.code = Some(String::new());
                }
                Tag::List(start) => {
                    b.flush_inline();
                    b.stack.push(Frame::List {
                        start,
                        items: Vec::new(),
                    });
                }
                Tag::Item => b.stack.push(Frame::Item {
                    checked: None,
                    blocks: Vec::new(),
                }),
                Tag::Emphasis => b.italic += 1,
                Tag::Strong => b.bold += 1,
                Tag::Strikethrough => b.strike += 1,
                Tag::Link { dest_url, .. } => b.link.push(dest_url.to_string()),
                // Images are not fetched from a note's text: show the alt text.
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => {
                    let spans = std::mem::take(&mut b.inline);
                    b.push_block(Block::Paragraph(spans));
                }
                TagEnd::Heading(_) => {
                    let spans = std::mem::take(&mut b.inline);
                    let level = b.heading.take().unwrap_or(1);
                    b.push_block(Block::Heading { level, spans });
                }
                TagEnd::BlockQuote(_) => {
                    b.flush_inline();
                    if let Some(Frame::Quote(blocks)) = b.stack.pop() {
                        b.push_block(Block::Quote(blocks));
                    }
                }
                TagEnd::CodeBlock => {
                    let text = b.code.take().unwrap_or_default();
                    b.push_block(Block::Code(text.trim_end_matches('\n').to_string()));
                }
                TagEnd::List(_) => {
                    if let Some(Frame::List { start, items }) = b.stack.pop() {
                        b.push_block(Block::List { start, items });
                    }
                }
                TagEnd::Item => {
                    b.flush_inline();
                    if let Some(Frame::Item { checked, blocks }) = b.stack.pop()
                        && let Some(Frame::List { items, .. }) = b.stack.last_mut()
                    {
                        items.push(ListItem { checked, blocks });
                    }
                }
                TagEnd::Emphasis => b.italic = b.italic.saturating_sub(1),
                TagEnd::Strong => b.bold = b.bold.saturating_sub(1),
                TagEnd::Strikethrough => b.strike = b.strike.saturating_sub(1),
                TagEnd::Link => {
                    b.link.pop();
                }
                _ => {}
            },
            Event::Text(t) => match b.code.as_mut() {
                Some(code) => code.push_str(&t),
                None => b.text(&t, false),
            },
            Event::Code(t) => b.text(&t, true),
            Event::Html(t) | Event::InlineHtml(t) => match b.code.as_mut() {
                Some(code) => code.push_str(&t),
                None => b.text(&t, false),
            },
            Event::SoftBreak | Event::HardBreak => b.text("\n", false),
            Event::Rule => {
                b.flush_inline();
                b.push_block(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                if let Some(Frame::Item { checked, .. }) = b.stack.last_mut() {
                    *checked = Some(done);
                }
            }
            _ => {}
        }
    }
    b.flush_inline();
    b.root
}

/// Only these schemes are opened from a note: a note may hold anything, and
/// `file:` or custom schemes must not start programs.
pub fn safe_link(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|p| lower.starts_with(p))
}

/// The plain text and the style ranges of a paragraph.
pub fn flatten(spans: &[Span]) -> (String, Vec<(Range<usize>, Span)>) {
    let mut text = String::new();
    let mut ranges = Vec::new();
    for s in spans {
        let start = text.len();
        text.push_str(&s.text);
        ranges.push((start..text.len(), s.clone()));
    }
    (text, ranges)
}

// ------------------------------------------------------------------ drawing

struct Ctx<'a> {
    theme: &'a gpui_component::Theme,
    /// Gives each interactive text a distinct id.
    next_id: usize,
    scope: SharedString,
}

/// Draws the blocks. `scope` makes element ids unique per note.
pub fn render(blocks: &[Block], scope: &str, cx: &App) -> AnyElement {
    let mut ctx = Ctx {
        theme: cx.theme(),
        next_id: 0,
        scope: SharedString::from(scope.to_string()),
    };
    blocks_view(blocks, &mut ctx)
}

fn blocks_view(blocks: &[Block], ctx: &mut Ctx) -> AnyElement {
    let mut col = v_flex().gap_2().min_w_0();
    for b in blocks {
        col = col.child(block_view(b, ctx));
    }
    col.into_any_element()
}

fn block_view(block: &Block, ctx: &mut Ctx) -> AnyElement {
    match block {
        Block::Paragraph(spans) => inline_view(spans, ctx, None),
        Block::Heading { level, spans } => {
            let size = match level {
                1 => px(23.),
                2 => px(19.5),
                3 => px(17.),
                _ => px(16.),
            };
            div()
                .text_size(size)
                .font_semibold()
                .child(inline_view(spans, ctx, Some(FontWeight::SEMIBOLD)))
                .into_any_element()
        }
        Block::Code(text) => div()
            .w_full()
            .px_2()
            .py_1p5()
            .rounded(px(6.))
            .bg(ctx.theme.muted)
            .text_xs()
            .font_family(ctx.theme.mono_font_family.clone())
            .child(SharedString::from(text.clone()))
            .into_any_element(),
        Block::Quote(blocks) => div()
            .pl_3()
            .border_l_2()
            .border_color(ctx.theme.border)
            .text_color(ctx.theme.muted_foreground)
            .child(blocks_view(blocks, ctx))
            .into_any_element(),
        Block::Rule => div()
            .w_full()
            .h(px(1.))
            .bg(ctx.theme.border)
            .into_any_element(),
        Block::List { start, items } => {
            let mut col = v_flex().gap_1().min_w_0();
            for (i, item) in items.iter().enumerate() {
                let marker: SharedString = match (item.checked, start) {
                    (Some(true), _) => "☑".into(),
                    (Some(false), _) => "☐".into(),
                    (None, Some(n)) => format!("{}.", n + i as u64).into(),
                    (None, None) => "•".into(),
                };
                col = col.child(
                    h_flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .min_w(px(16.))
                                .text_color(ctx.theme.muted_foreground)
                                .child(marker),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .when(item.checked == Some(true), |d| {
                                    d.text_color(ctx.theme.muted_foreground)
                                })
                                .child(blocks_view(&item.blocks, ctx)),
                        ),
                );
            }
            col.into_any_element()
        }
    }
}

/// A paragraph: styled text, with links that open in the browser.
fn inline_view(spans: &[Span], ctx: &mut Ctx, weight: Option<FontWeight>) -> AnyElement {
    let (text, ranges) = flatten(spans);
    if text.is_empty() {
        return div().into_any_element();
    }
    let mut highlights = Vec::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    for (range, s) in ranges {
        if range.is_empty() {
            continue;
        }
        let mut style = HighlightStyle::default();
        let mut styled = false;
        if s.bold {
            style.font_weight = Some(FontWeight::BOLD);
            styled = true;
        } else if let Some(w) = weight {
            style.font_weight = Some(w);
        }
        if s.italic {
            style.font_style = Some(FontStyle::Italic);
            styled = true;
        }
        if s.strike {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            });
            styled = true;
        }
        if s.code {
            style.background_color = Some(ctx.theme.muted);
            styled = true;
        }
        if let Some(url) = &s.link {
            if safe_link(url) {
                style.color = Some(ctx.theme.link);
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(ctx.theme.link),
                    wavy: false,
                });
                links.push((range.clone(), url.clone()));
            }
            styled = true;
        }
        if styled {
            highlights.push((range, style));
        }
    }
    let styled = StyledText::new(SharedString::from(text)).with_highlights(highlights);
    if links.is_empty() {
        return div().min_w_0().child(styled).into_any_element();
    }
    ctx.next_id += 1;
    let id = SharedString::from(format!("{}-md-{}", ctx.scope, ctx.next_id));
    let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
    let urls: Vec<String> = links.into_iter().map(|(_, u)| u).collect();
    div()
        .min_w_0()
        .child(InteractiveText::new(id, styled).on_click(
            ranges,
            move |ix, _window: &mut Window, cx| {
                if let Some(url) = urls.get(ix) {
                    cx.open_url(url);
                }
            },
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(s: &str) -> Span {
        Span {
            text: s.into(),
            ..Default::default()
        }
    }

    #[test]
    fn paragraph_keeps_typed_line_breaks() {
        let blocks = parse("one\ntwo");
        assert_eq!(blocks, vec![Block::Paragraph(vec![plain("one\ntwo")])]);
    }

    #[test]
    fn inline_styles_split_spans() {
        let blocks = parse("a **b** *c* `d` ~~e~~ [f](https://x.y)");
        let Block::Paragraph(spans) = &blocks[0] else {
            panic!("not a paragraph")
        };
        assert_eq!(spans[0], plain("a "));
        assert!(spans[1].bold && spans[1].text == "b");
        assert!(spans[3].italic && spans[3].text == "c");
        assert!(spans[5].code && spans[5].text == "d");
        assert!(spans[7].strike && spans[7].text == "e");
        let link = spans.last().unwrap();
        assert_eq!(link.link.as_deref(), Some("https://x.y"));
        assert_eq!(link.text, "f");
    }

    #[test]
    fn headings_lists_and_tasks() {
        let blocks = parse("# T\n\n- a\n- [x] b\n\n1. one\n2. two\n");
        assert!(matches!(blocks[0], Block::Heading { level: 1, .. }));
        let Block::List { start, items } = &blocks[1] else {
            panic!("not a list")
        };
        assert_eq!(*start, None);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].checked, None);
        assert_eq!(items[1].checked, Some(true));
        assert_eq!(items[0].blocks, vec![Block::Paragraph(vec![plain("a")])]);
        let Block::List { start, items } = &blocks[2] else {
            panic!("not a list")
        };
        assert_eq!(*start, Some(1));
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn code_quote_and_rule() {
        let blocks = parse("```rust\nlet x = 1;\n```\n\n> quoted\n\n---\n");
        assert_eq!(blocks[0], Block::Code("let x = 1;".into()));
        assert_eq!(
            blocks[1],
            Block::Quote(vec![Block::Paragraph(vec![plain("quoted")])])
        );
        assert_eq!(blocks[2], Block::Rule);
    }

    #[test]
    fn empty_text_has_no_blocks() {
        assert!(parse("").is_empty());
    }

    #[test]
    fn only_web_and_mail_links_open() {
        assert!(safe_link("https://example.com"));
        assert!(safe_link("HTTP://example.com"));
        assert!(safe_link("mailto:a@b.c"));
        assert!(!safe_link("file:///C:/Windows/notepad.exe"));
        assert!(!safe_link("javascript:alert(1)"));
        assert!(!safe_link("ms-msdt:/id"));
    }

    #[test]
    fn flatten_gives_byte_ranges() {
        let (text, ranges) = flatten(&[plain("ab"), plain("cé")]);
        assert_eq!(text, "abcé");
        assert_eq!(ranges[1].0, 2..5);
    }
}
