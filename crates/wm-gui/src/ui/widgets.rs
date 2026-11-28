//! App-flavoured widgets: pills, status dots, key chips, empty states, the
//! pill-shaped tab strip, tooltips and text inputs.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Entity, Hsla, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle};
use gpui_component::tab::{Tab, TabBar};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme as _, Icon, StyledExt as _, h_flex, v_flex};
use gpui_kit_assets::IconName;

use super::theme::{AMBER_500, EMERALD_500, RED_500, parse_color};
use crate::app_state::AppVisualState;

/// The colorway of a pill or dot (the emerald / amber / red / neutral
/// treatments of `AppStateBadge`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Success,
    Warning,
    Danger,
}

impl From<AppVisualState> for Tone {
    fn from(s: AppVisualState) -> Self {
        match s {
            AppVisualState::Running => Tone::Success,
            AppVisualState::Task => Tone::Warning,
            AppVisualState::Failed => Tone::Danger,
            AppVisualState::Idle => Tone::Neutral,
        }
    }
}

fn hex(s: &str) -> Hsla {
    parse_color(s).expect("palette color").to_hsla()
}

impl Tone {
    /// The solid dot color (`bg-emerald-500`, ...); idle is `muted-foreground/35`.
    pub fn dot(self, cx: &App) -> Hsla {
        match self {
            Tone::Success => hex(EMERALD_500),
            Tone::Warning => hex(AMBER_500),
            Tone::Danger => hex(RED_500),
            Tone::Neutral => {
                let mut c = cx.theme().muted_foreground;
                c.a *= 0.35;
                c
            }
        }
    }

    /// (border, fill, text) of a pill (`border-emerald-500/40 bg-emerald-500/15
    /// text-emerald-700 dark:text-emerald-400`).
    pub fn pill_colors(self, cx: &App) -> (Hsla, Hsla, Hsla) {
        let dark = cx.theme().is_dark();
        let tinted = |base: &str, text_light: &str, text_dark: &str| {
            let c = parse_color(base).expect("palette color");
            (
                c.with_alpha(0.4).to_hsla(),
                c.with_alpha(0.15).to_hsla(),
                hex(if dark { text_dark } else { text_light }),
            )
        };
        match self {
            Tone::Success => tinted(EMERALD_500, "#047857", "#34d399"),
            Tone::Warning => tinted(AMBER_500, "#b45309", "#fbbf24"),
            Tone::Danger => tinted(RED_500, "#b91c1c", "#f87171"),
            Tone::Neutral => (
                cx.theme().border,
                cx.theme().muted,
                cx.theme().muted_foreground,
            ),
        }
    }
}

/// A small round dot for an app's state. (Pulsing while running needs an
/// animation clock; the solid dot is enough for now.)
pub fn status_dot(tone: Tone) -> StatusDot {
    StatusDot { tone, size: 8.0 }
}

#[derive(IntoElement)]
pub struct StatusDot {
    tone: Tone,
    size: f32,
}

impl StatusDot {
    pub fn size(mut self, px_size: f32) -> Self {
        self.size = px_size;
        self
    }
}

impl RenderOnce for StatusDot {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex_shrink_0()
            .size(px(self.size))
            .rounded_full()
            .bg(self.tone.dot(cx))
    }
}

/// A colored pill: `h-5 rounded-full border px-2 text-xs font-medium`.
pub fn pill(text: impl Into<SharedString>) -> Pill {
    Pill {
        text: text.into(),
        tone: Tone::Neutral,
        dot: false,
    }
}

#[derive(IntoElement)]
pub struct Pill {
    text: SharedString,
    tone: Tone,
    dot: bool,
}

impl Pill {
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// A leading status dot (`AppStateBadge`).
    pub fn with_dot(mut self) -> Self {
        self.dot = true;
        self
    }
}

impl RenderOnce for Pill {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (border, fill, text) = self.tone.pill_colors(cx);
        let dot = self.tone.dot(cx);
        h_flex()
            .h(px(20.))
            .flex_shrink_0()
            .items_center()
            .gap_1p5()
            .px_2()
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(fill)
            .text_xs()
            .font_medium()
            .text_color(text)
            .whitespace_nowrap()
            .when(self.dot, |d| {
                d.child(div().size(px(8.)).rounded_full().bg(dot))
            })
            .child(self.text)
    }
}

/// A key chip (`Kbd`).
pub fn kbd(text: impl Into<SharedString>) -> impl IntoElement {
    KbdChip { text: text.into() }
}

#[derive(IntoElement)]
struct KbdChip {
    text: SharedString,
}

impl RenderOnce for KbdChip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .h(px(20.))
            .min_w(px(20.))
            .px_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .bg(cx.theme().muted)
            .text_color(cx.theme().muted_foreground)
            .text_xs()
            .font_medium()
            .child(self.text)
    }
}

/// A row of key chips (`["Ctrl", "P"]`).
pub fn kbd_row(parts: impl IntoIterator<Item = String>) -> impl IntoElement {
    h_flex()
        .items_center()
        .gap_0p5()
        .children(parts.into_iter().map(kbd))
}

/// An empty state: optional icon, title, description and content (buttons).
/// (`Empty`, `EmptyHeader`, ... of `components/ui/empty.tsx`.)
pub fn empty_state(
    icon: Option<IconName>,
    title: impl Into<SharedString>,
    description: Option<impl Into<SharedString>>,
    content: impl IntoIterator<Item = AnyElement>,
) -> impl IntoElement {
    let mut header = EmptyHeader::new();
    if let Some(icon) = icon {
        header = header.media(
            EmptyMedia::new()
                .with_variant(gpui_component::empty::EmptyMediaVariant::Icon)
                .child(Icon::new(icon)),
        );
    }
    header = header.title(EmptyTitle::new().child(title.into()));
    if let Some(d) = description {
        header = header.description(EmptyDescription::new().child(d.into()));
    }
    let content: Vec<AnyElement> = content.into_iter().collect();
    let mut empty = Empty::new().header(header);
    if !content.is_empty() {
        empty = empty.content(
            gpui_component::empty::EmptyContent::new().child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .justify_center()
                    .children(content),
            ),
        );
    }
    empty
}

/// A section heading with an optional description under it.
pub fn section_title(title: impl Into<SharedString>) -> impl IntoElement {
    div().text_sm().font_medium().child(title.into())
}

/// The pill-shaped tab strip of an app page (`TabsList` + `TabsTrigger`).
/// `on_select` gets the index of the clicked tab.
pub fn tab_strip(
    id: impl Into<gpui::ElementId>,
    labels: impl IntoIterator<Item = SharedString>,
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    TabBar::new(id)
        .segmented()
        .selected_index(selected)
        .children(labels.into_iter().map(|l| Tab::new().label(l)))
        .on_click(move |ix, window, cx| on_select(*ix, window, cx))
}

/// Adds a text tooltip to an element.
pub fn tooltip_text<E: StatefulInteractiveElement>(el: E, text: impl Into<SharedString>) -> E {
    let text: SharedString = text.into();
    el.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}

/// A single-line text input with a placeholder and an initial value. Keep the
/// entity in your view; render it with `Input::new(&state)`.
pub fn text_input(
    window: &mut Window,
    cx: &mut App,
    placeholder: &str,
    value: &str,
) -> Entity<gpui_component::input::InputState> {
    let placeholder = placeholder.to_string();
    let value = value.to_string();
    cx.new(|cx| {
        gpui_component::input::InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
    })
}

/// The current text of an input.
pub fn input_value(state: &Entity<gpui_component::input::InputState>, cx: &App) -> String {
    state.read(cx).value().to_string()
}

/// A vertical form row: label above the control.
pub fn field(label: impl Into<SharedString>, control: impl IntoElement) -> impl IntoElement {
    v_flex()
        .gap_1p5()
        .child(div().text_sm().font_medium().child(label.into()))
        .child(control)
}
