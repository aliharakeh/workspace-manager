//! The "Unlink shared variables?" dialog of the Env panel: keep the mirrored
//! variables as the app's own, or delete them.

use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, WeakEntity,
    Window, div, px,
};

use super::EnvVarsPanel;
use super::model;
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;

struct UnlinkDialog {
    stores: Stores,
    config_set_id: i64,
    count: usize,
    set_name: String,
    panel: WeakEntity<EnvVarsPanel>,
    busy: bool,
}

pub fn open(
    stores: Stores,
    config_set_id: i64,
    count: usize,
    set_name: String,
    panel: WeakEntity<EnvVarsPanel>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let view = cx.new(|_| UnlinkDialog {
        stores,
        config_set_id,
        count,
        set_name,
        panel,
        busy: false,
    });
    dialogs::open_view_dialog(
        window,
        cx,
        Some("Unlink shared variables?".into()),
        px(512.),
        view,
        None,
    );
}

impl UnlinkDialog {
    fn unlink(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        let (api, id) = (self.stores.api.clone(), self.config_set_id);
        cx.spawn_in(window, async move |this, cx| {
            let result = api.shared_sets().unlink(id, keep).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        dialogs::close(window, cx);
                        this.panel
                            .update(cx, |p, cx| p.after_unlink(keep, window, cx))
                            .ok();
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to unlink", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for UnlinkDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(model::unlink_description(self.count, &self.set_name)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("unlink-cancel")
                            .outline()
                            .label("Cancel")
                            .disabled(self.busy)
                            .on_click(|_, window, cx| dialogs::close(window, cx)),
                    )
                    .child(
                        Button::new("unlink-delete")
                            .outline()
                            .label("Delete them")
                            .disabled(self.busy)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.unlink(false, window, cx)),
                            ),
                    )
                    .child(
                        Button::new("unlink-keep")
                            .primary()
                            .label("Keep as app variables")
                            .disabled(self.busy)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.unlink(true, window, cx)),
                            ),
                    ),
            )
    }
}
