//! `env-var-options-dialog.tsx`: edits the options of one variable. The
//! dropdown in the list only switches between them; adding, renaming and
//! changing values happens here.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};
use wm_api::types::{EnvVar, EnvVarUpdateInput, SharedEnvVar};

use super::model::{self, Draft};
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;

type OnSaved = Rc<dyn Fn(EnvVar, &mut Window, &mut App)>;

struct DraftRow {
    key: usize,
    label: Entity<InputState>,
    value: Entity<InputState>,
}

struct OptionsDialog {
    stores: Stores,
    item: EnvVar,
    rows: Vec<DraftRow>,
    selected: usize,
    next_key: usize,
    saving: bool,
    /// Save through `sharedVars.update` (a workspace shared variable).
    shared: bool,
    on_saved: OnSaved,
}

/// Opens the dialog for `item`. `on_saved` gets the updated variable.
pub fn open(
    stores: Stores,
    item: EnvVar,
    on_saved: impl Fn(EnvVar, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    open_for(stores, item, false, on_saved, window, cx);
}

/// A shared variable viewed as an app variable (`asEnvVar`).
pub fn shared_as_env_var(v: &SharedEnvVar) -> EnvVar {
    EnvVar {
        id: v.id,
        config_set_id: v.set_id,
        key: v.key.clone(),
        value: v.value.clone(),
        private: v.private,
        options: v.options.clone(),
        selected: v.selected.clone(),
        shared_var_id: None,
        created_at: v.created_at.clone(),
        updated_at: v.updated_at.clone(),
    }
}

/// Opens the dialog for a workspace shared variable; saving goes through
/// `sharedVars.update`.
pub fn open_shared(
    stores: Stores,
    item: &SharedEnvVar,
    on_saved: impl Fn(EnvVar, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    open_for(stores, shared_as_env_var(item), true, on_saved, window, cx);
}

fn open_for(
    stores: Stores,
    item: EnvVar,
    shared: bool,
    on_saved: impl Fn(EnvVar, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let (drafts, selected) = model::seed(&item);
    let title = format!("Options for {}", item.key);
    let view = cx.new(|cx| {
        let mut d = OptionsDialog {
            stores,
            item,
            rows: vec![],
            selected,
            next_key: drafts.len(),
            saving: false,
            shared,
            on_saved: Rc::new(on_saved),
        };
        for draft in &drafts {
            d.push_row(draft, window, cx);
        }
        d
    });
    dialogs::open_view_dialog(window, cx, Some(title.into()), px(672.), view, None);
}

impl OptionsDialog {
    fn push_row(&mut self, draft: &Draft, window: &mut Window, cx: &mut Context<Self>) {
        let label = crate::ui::text_input(window, cx, "label", &draft.label);
        let value = crate::ui::text_input(window, cx, "value", &draft.value);
        self.rows.push(DraftRow {
            key: draft.key,
            label,
            value,
        });
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = Draft {
            key: self.next_key,
            label: String::new(),
            value: String::new(),
        };
        self.next_key += 1;
        self.push_row(&draft, window, cx);
        cx.notify();
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.rows.len() <= 1 || index >= self.rows.len() {
            return;
        }
        self.rows.remove(index);
        self.selected = model::selected_after_remove(self.selected, index);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<(String, String)> = self
            .rows
            .iter()
            .map(|r| (input_value(&r.label, cx), input_value(&r.value, cx)))
            .collect();
        let (options, selected) = match model::validate_options(&rows, self.selected) {
            Ok(v) => v,
            Err(msg) => {
                self.stores.toast_error(msg, "", cx);
                return;
            }
        };
        self.saving = true;
        cx.notify();
        let (api, id, shared) = (self.stores.api.clone(), self.item.id, self.shared);
        let body = EnvVarUpdateInput {
            options: Some(options),
            selected: Some(selected),
            ..Default::default()
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = if shared {
                api.shared_sets()
                    .update_var(id, &body)
                    .await
                    .map(|v| shared_as_env_var(&v))
            } else {
                api.env_vars().update(id, &body).await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(updated) => {
                        (this.on_saved.clone())(updated, window, cx);
                        dialogs::close(window, cx);
                        this.stores.toast_success("Options saved", cx);
                    }
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to save options", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for OptionsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let saving = self.saving;
        let only_one = self.rows.len() == 1;
        let mut list = v_flex()
            .id("opt-list")
            .gap_2()
            .max_h(px(360.))
            .overflow_y_scroll();
        for (index, row) in self.rows.iter().enumerate() {
            let is_selected = index == self.selected;
            list = list.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new(SharedString::from(format!("opt-select-{}", row.key)))
                            .ghost()
                            .icon(if is_selected {
                                IconName::CircleCheck
                            } else {
                                IconName::Circle
                            })
                            .tooltip(if is_selected {
                                "In use"
                            } else {
                                "Use this option"
                            })
                            .disabled(saving)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = index;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .w(px(144.))
                            .child(Input::new(&row.label).disabled(saving)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&row.value).disabled(saving)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("opt-remove-{}", row.key)))
                            .ghost()
                            .icon(IconName::Trash)
                            .tooltip(if only_one {
                                "Keep one option, or untick Options to make this a plain value"
                            } else {
                                "Remove option"
                            })
                            .disabled(saving || only_one)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove(index, cx))),
                    ),
            );
        }
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(
                        "The variable takes the value of the selected option. Use the circle to choose which option is in use.",
                    ),
            )
            .child(list)
            .child(
                div().child(
                    Button::new("opt-add")
                        .outline()
                        .icon(IconName::Plus)
                        .label("Add option")
                        .disabled(saving)
                        .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("opt-cancel")
                            .outline()
                            .label("Cancel")
                            .disabled(saving)
                            .on_click(|_, window, cx| dialogs::close(window, cx)),
                    )
                    .child(
                        Button::new("opt-save")
                            .primary()
                            .label(if saving { "Saving…" } else { "Save options" })
                            .disabled(saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}
