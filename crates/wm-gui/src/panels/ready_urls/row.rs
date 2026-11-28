//! One pattern of the list (`PatternRow`): an accordion row with a label
//! input, a pattern textarea, save and delete.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::{self as t, ReadyUrlPattern};

use crate::state::Stores;
use crate::ui::prelude::*;
use crate::ui::{Textarea, TextareaState, accordion_item, badge};

pub enum RowEvent {
    Delete(ReadyUrlPattern),
}

impl EventEmitter<RowEvent> for PatternRow {}

pub struct PatternRow {
    stores: Stores,
    pub item: ReadyUrlPattern,
    label: Entity<InputState>,
    pattern: Entity<TextareaState>,
    open: bool,
    saving: bool,
    deleting: bool,
    _subs: Vec<Subscription>,
}

impl PatternRow {
    pub fn new(
        stores: Stores,
        item: ReadyUrlPattern,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let label = text_input(window, cx, "Label", &item.label);
        let value = item.pattern.clone();
        let pattern = cx.new(|cx| TextareaState::new(window, cx).rows(4).default_value(value));
        let subs = vec![
            cx.subscribe(&label, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&pattern, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            stores,
            item,
            label,
            pattern,
            open,
            saving: false,
            deleting: false,
            _subs: subs,
        }
    }

    pub fn id(&self) -> i64 {
        self.item.id
    }

    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = open;
        cx.notify();
    }

    pub fn set_deleting(&mut self, deleting: bool) {
        self.deleting = deleting;
    }

    fn draft(&self, cx: &gpui::App) -> (String, String) {
        (
            input_value(&self.label, cx),
            self.pattern.read(cx).value().to_string(),
        )
    }

    fn dirty(&self, cx: &gpui::App) -> bool {
        let (label, pattern) = self.draft(cx);
        label.trim() != self.item.label || pattern.trim() != self.item.pattern
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (label, pattern) = self.draft(cx);
        let (label, pattern) = match super::validate(&label, &pattern) {
            Ok(v) => v,
            Err(msg) => {
                self.stores.toast_error(msg, "", cx);
                return;
            }
        };
        if !self.dirty(cx) {
            return;
        }
        self.saving = true;
        cx.notify();
        let api = self.stores.api.clone();
        let id = self.item.id;
        cx.spawn_in(window, async move |this, cx| {
            let result = api
                .ready_url_patterns()
                .update(
                    id,
                    &t::ReadyUrlPatternUpdateInput {
                        label: Some(label),
                        pattern: Some(pattern),
                        flags: None,
                    },
                )
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(updated) => {
                        // Show the trimmed values the daemon stored.
                        let (l, p) = (updated.label.clone(), updated.pattern.clone());
                        this.item = updated;
                        this.label.update(cx, |s, cx| s.set_value(l, window, cx));
                        this.pattern.update(cx, |s, cx| s.set_value(p, window, cx));
                        this.stores.toast_success("Pattern updated", cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to update", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for PatternRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dirty = self.dirty(cx);
        let item = self.item.clone();
        let id = item.id as usize;

        let trigger = v_flex()
            .gap_1()
            .min_w_0()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_medium()
                            .child(SharedString::from(item.label.clone())),
                    )
                    .child(match item.key.clone().filter(|k| !k.is_empty()) {
                        Some(key) => div()
                            .px_1p5()
                            .rounded(px(6.))
                            .bg(theme.muted)
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .child(SharedString::from(key))
                            .into_any_element(),
                        None => div()
                            .px_1p5()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme.border)
                            .text_xs()
                            .child("Custom")
                            .into_any_element(),
                    })
                    .when(dirty, |d| d.child(badge("Unsaved", cx))),
            )
            .child(
                div()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(item.pattern.clone())),
            );

        let busy = self.saving || self.deleting;
        let body = self.open.then(|| {
            let editable = !busy;
            v_flex()
                .gap_3()
                .child(crate::ui::field(
                    "Label",
                    Input::new(&self.label).disabled(!editable),
                ))
                .child(crate::ui::field(
                    "Pattern",
                    v_flex()
                        .gap_1p5()
                        .child(Textarea::new(&self.pattern).h(px(88.)).disabled(!editable))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Named group url or port required."),
                        ),
                ))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new(("pattern-save", id))
                                .primary()
                                .icon(IconName::Save)
                                .label(if self.saving { "Saving…" } else { "Save" })
                                .disabled(!dirty || busy)
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        )
                        .child(
                            Button::new(("pattern-delete", id))
                                .danger()
                                .icon(IconName::Trash)
                                .label("Delete")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.emit(RowEvent::Delete(this.item.clone()))
                                })),
                        ),
                )
                .into_any_element()
        });

        accordion_item(
            ("pattern-row", id),
            self.open,
            trigger,
            body,
            cx.listener(|this, _, _, cx| this.set_open(!this.open, cx)),
            cx,
        )
    }
}
