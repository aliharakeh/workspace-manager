//! Small widgets of the Git panel (`list-actions.tsx` and friends).

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    Window, div, px,
};

use crate::state::Stores;
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem};

use super::model::Level;

/// An icon-only outline button; the label is its tooltip (`IconAction`).
pub fn icon_action(
    id: impl Into<SharedString>,
    icon: IconName,
    label: impl Into<SharedString>,
) -> Button {
    Button::new(id.into())
        .icon(icon)
        .small()
        .outline()
        .tooltip(label)
}

/// Select-all checkbox with a "Delete selected" button above a list
/// (`BulkBar`). The button is always laid out, so showing it does not change
/// the bar's height.
pub fn bulk_bar(
    id: &str,
    label: &str,
    total: usize,
    selected: usize,
    on_toggle_all: impl Fn(bool, &mut Window, &mut App) + 'static,
    on_delete: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .items_center()
        .gap_2()
        .px_1()
        .child(
            Checkbox::new(SharedString::from(format!("{id}-all")))
                .checked(selected == total)
                .tooltip(format!("Select all {label}"))
                .on_click(move |checked, window, cx| on_toggle_all(*checked, window, cx)),
        )
        .child(div().text_xs().text_color(muted).child(if selected > 0 {
            format!("{selected} of {total} selected")
        } else {
            format!("Select {label}")
        }))
        .child(div().flex_1())
        .child(
            div().when(selected == 0, |d| d.invisible()).child(
                Button::new(SharedString::from(format!("{id}-delete")))
                    .small()
                    .danger()
                    .icon(IconName::Trash)
                    .label("Delete selected")
                    .disabled(selected == 0)
                    .on_click(move |_, window, cx| on_delete(window, cx)),
            ),
        )
}

/// The "open in an editor" menu button: one item per installed editor.
/// `on_pick` gets the editor's id.
pub fn editor_menu(
    id: impl Into<SharedString>,
    stores: &Stores,
    cx: &mut App,
    on_pick: impl Fn(&str, &mut App) + 'static,
) -> AnyElement {
    let api = stores.api.clone();
    stores.editors.update(cx, |e, cx| e.ensure(api, cx));
    let editors = stores.editors.read(cx).editors.clone();
    let on_pick = Rc::new(on_pick);
    Button::new(id.into())
        .small()
        .outline()
        .icon(IconName::FileCode)
        .disabled(editors.is_empty())
        .tooltip(if editors.is_empty() {
            "No code editor found"
        } else {
            "Open in an editor"
        })
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu;
            for e in &editors {
                let on_pick = on_pick.clone();
                let editor = e.id.clone();
                menu = menu.item(
                    PopupMenuItem::new(e.name.clone())
                        .on_click(move |_, _, cx| on_pick(&editor, cx)),
                );
            }
            menu
        })
        .into_any_element()
}

/// Shows a toast of `level`. The Rust toasts have no warning level: it is an
/// info toast.
pub fn toast(stores: &Stores, level: Level, message: &str, cx: &mut App) {
    match level {
        Level::Success => stores.toast_success(message, cx),
        Level::Warning => stores.toast_warning(message, cx),
        Level::Error => stores.toast_error(message, "", cx),
    }
}

/// Text with some parts emphasised (the `<span className="font-mono">` of the
/// React dialogs): `(text, emphasised)`.
pub fn rich_text(parts: &[(String, bool)], cx: &App) -> AnyElement {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for (t, strong) in parts {
        let start = text.len();
        text.push_str(t);
        if *strong {
            highlights.push((
                start..text.len(),
                HighlightStyle {
                    color: Some(cx.theme().foreground),
                    font_weight: Some(FontWeight::MEDIUM),
                    ..Default::default()
                },
            ));
        }
    }
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(StyledText::new(text).with_highlights(highlights))
        .into_any_element()
}

/// A tinted, bordered box for the "Last git output" and similar text.
pub fn output_box(text: &str, cx: &App) -> AnyElement {
    div()
        .id("git-output")
        .max_h(px(160.))
        .overflow_y_scroll()
        .rounded(px(6.))
        .bg(cx.theme().muted)
        .p_2()
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .child(SharedString::from(text.to_string()))
        .into_any_element()
}
