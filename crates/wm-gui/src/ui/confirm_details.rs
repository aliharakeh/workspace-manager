//! A confirmation dialog with a detail list under the description (the
//! `AlertDialog` + `<dl>` of the ports and URL pattern panels).

use std::rc::Rc;

use gpui::{
    App, Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div,
    px,
};

use gpui::AppContext as _;

use super::dialogs;
use super::prelude::*;

type OnOk = Rc<dyn Fn(&mut Window, &mut App)>;

struct DetailsDialog {
    description: SharedString,
    /// (label, value, monospace)
    rows: Vec<(SharedString, SharedString, bool)>,
    ok_label: SharedString,
    on_ok: OnOk,
}

impl Render for DetailsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut dl = v_flex()
            .gap_1p5()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .px_3()
            .py_2p5()
            .text_sm();
        for (label, value, mono) in self.rows.clone() {
            dl = dl.child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .w(px(64.))
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground)
                            .child(label),
                    )
                    .child({
                        let d = div().min_w_0().flex_1().truncate().child(value);
                        if mono {
                            d.font_family(theme.mono_font_family.clone()).text_xs()
                        } else {
                            d.font_medium()
                        }
                    }),
            );
        }
        let on_ok = self.on_ok.clone();
        v_flex()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(self.description.clone()),
            )
            .child(dl)
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("details-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(|_, window, cx| dialogs::close(window, cx)),
                    )
                    .child(
                        Button::new("details-ok")
                            .danger()
                            .label(self.ok_label.clone())
                            .on_click(move |_, window, cx| {
                                dialogs::close(window, cx);
                                on_ok(window, cx);
                            }),
                    ),
            )
    }
}

/// Opens a destructive confirmation listing `rows` (label, value, monospace).
/// `on_ok` runs after the dialog closed.
pub fn confirm_with_details(
    window: &mut Window,
    cx: &mut App,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    rows: Vec<(SharedString, SharedString, bool)>,
    ok_label: impl Into<SharedString>,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
) {
    let view = cx.new(|_| DetailsDialog {
        description: description.into(),
        rows,
        ok_label: ok_label.into(),
        on_ok: Rc::new(on_ok),
    });
    dialogs::open_view_dialog(window, cx, Some(title.into()), px(448.), view, None);
}
