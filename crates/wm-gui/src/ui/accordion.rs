//! A bordered accordion row (`AccordionItem` + `AccordionTrigger` of
//! `components/ui/accordion.tsx`): a clickable header with a chevron and a body
//! shown while the row is open. Shared by the templates and URL pattern lists.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::prelude::*;

/// One accordion row. `trigger` is the header content (it fills the row);
/// `body` is only shown (and built) while `open`.
pub fn accordion_item(
    id: impl Into<ElementId>,
    open: bool,
    trigger: impl IntoElement,
    body: Option<AnyElement>,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .px_3()
        .child(
            h_flex()
                .id(id)
                .w_full()
                .py_3()
                .gap_2()
                .items_center()
                .cursor_pointer()
                .on_click(on_toggle)
                .child(div().flex_1().min_w_0().child(trigger))
                .child(
                    Icon::new(if open {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .size(px(16.))
                    .text_color(theme.muted_foreground),
                ),
        )
        .when_some(body.filter(|_| open), |d, body| {
            d.child(div().pb_3().child(body))
        })
}

/// The small muted badge of an accordion header ("Private", "Unsaved").
pub fn badge(text: &'static str, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex_shrink_0()
        .px_1p5()
        .py_0p5()
        .rounded(px(6.))
        .bg(theme.muted)
        .text_color(theme.muted_foreground)
        .text_size(px(11.5))
        .font_medium()
        .child(text)
}
