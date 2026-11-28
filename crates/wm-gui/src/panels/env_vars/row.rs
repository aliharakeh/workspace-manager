//! One variable of the app (`env-vars/env-var-row.tsx`) and one mirrored from
//! the workspace's shared config (`env-vars/shared-env-var-row.tsx`).
//!
//! Rows are entities the panel keeps across reloads, so what the user typed
//! and has not saved stays when the list is refetched (`set_item` resets an
//! input only when the daemon's value changed).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::EnvVar;

use super::model;
use super::options_dialog;
use super::secret::{secret_input, secret_state, set_secret, set_text};
use crate::api::ApiError;
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;

pub enum RowEvent {
    /// The daemon accepted a change; carries the updated variable.
    Saved(EnvVar),
    /// The trash button: the panel confirms and deletes.
    RequestDelete(EnvVar),
}

type Choices = Vec<SharedString>;

pub struct EnvVarRow {
    stores: Stores,
    item: EnvVar,
    pub(super) key: Entity<InputState>,
    pub(super) value: Entity<InputState>,
    select: Option<Entity<SelectState<Choices>>>,
    select_labels: Vec<String>,
    select_sub: Option<Subscription>,
    saving: bool,
    toggling_private: bool,
    switching: bool,
    pub deleting: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<RowEvent> for EnvVarRow {}

impl EnvVarRow {
    pub fn new(stores: Stores, item: EnvVar, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = crate::ui::text_input(window, cx, "", &item.key);
        let value = secret_state(window, cx, "", &item.value, item.private);
        let mut row = Self {
            stores,
            item,
            key,
            value,
            select: None,
            select_labels: vec![],
            select_sub: None,
            saving: false,
            toggling_private: false,
            switching: false,
            deleting: false,
            _subs: vec![],
        };
        // Enter in an input saves, like the Save button.
        for state in [row.key.clone(), row.value.clone()] {
            let sub =
                cx.subscribe_in(
                    &state,
                    window,
                    |this, _, ev: &InputEvent, window, cx| match ev {
                        InputEvent::PressEnter { .. } => this.save(window, cx),
                        InputEvent::Change => cx.notify(),
                        _ => {}
                    },
                );
            row._subs.push(sub);
        }
        row.sync_select(window, cx);
        row
    }

    /// Takes the daemon's current state of this variable. The inputs are reset
    /// only when its key or value changed, so unsaved edits survive reloads.
    pub fn set_item(&mut self, item: EnvVar, window: &mut Window, cx: &mut Context<Self>) {
        let reset = model::needs_reset(&self.item, &item);
        let private = item.private;
        let private_changed = self.item.private != private;
        self.item = item;
        if reset {
            set_text(&self.key, &self.item.key, window, cx);
            set_text(&self.value, &self.item.value, window, cx);
        }
        if model::is_choice(&self.item) && input_value(&self.value, cx) != self.item.value {
            set_text(&self.value, &self.item.value, window, cx);
        }
        if private_changed {
            set_secret(&self.value, private, window, cx);
        }
        self.sync_select(window, cx);
        cx.notify();
    }

    /// Builds or refreshes the dropdown of a choice.
    fn sync_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !model::is_choice(&self.item) {
            self.select = None;
            self.select_sub = None;
            self.select_labels.clear();
            return;
        }
        let labels: Vec<String> = self.item.options.iter().map(|o| o.label.clone()).collect();
        let items: Choices = labels
            .iter()
            .map(|l| SharedString::from(l.clone()))
            .collect();
        let selected = SharedString::from(self.item.selected.clone());
        match &self.select {
            Some(select) => {
                if labels != self.select_labels {
                    select.update(cx, |s, cx| s.set_items(items, window, cx));
                }
                select.update(cx, |s, cx| s.set_selected_value(&selected, window, cx));
            }
            None => {
                let select = cx.new(|cx| SelectState::new(items, None, window, cx));
                select.update(cx, |s, cx| s.set_selected_value(&selected, window, cx));
                self.select_sub = Some(cx.subscribe_in(
                    &select,
                    window,
                    |this, _, ev: &SelectEvent<Choices>, window, cx| {
                        if let SelectEvent::Confirm(Some(label)) = ev {
                            this.choose(label.to_string(), window, cx);
                        }
                    },
                ));
                self.select = Some(select);
            }
        }
        self.select_labels = labels;
    }

    fn dirty(&self, cx: &gpui::App) -> bool {
        model::row_dirty(
            &self.item,
            &input_value(&self.key, cx),
            &input_value(&self.value, cx),
        )
    }

    fn fail(&self, e: ApiError, fallback: &str, cx: &mut gpui::App) {
        self.stores.toast_error(&e.message, fallback, cx);
    }

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = input_value(&self.key, cx);
        if key.trim().is_empty() {
            self.stores.toast_error("Key is required", "", cx);
            return;
        }
        if !self.dirty(cx) || self.saving || self.deleting || self.toggling_private {
            return;
        }
        let body = model::save_body(&self.item, &key, &input_value(&self.value, cx));
        self.saving = true;
        cx.notify();
        let (api, id) = (self.stores.api.clone(), self.item.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = api.env_vars().update(id, &body).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(updated) => {
                        this.set_item(updated.clone(), window, cx);
                        cx.emit(RowEvent::Saved(updated));
                        this.stores.toast_success("Env var updated", cx);
                    }
                    Err(e) => this.fail(e, "Failed to update", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_private(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        if next == self.item.private {
            return;
        }
        self.toggling_private = true;
        cx.notify();
        let (api, id) = (self.stores.api.clone(), self.item.id);
        let body = wm_api::types::EnvVarUpdateInput {
            private: Some(next),
            ..Default::default()
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = api.env_vars().update(id, &body).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.toggling_private = false;
                match result {
                    Ok(updated) => {
                        this.set_item(updated.clone(), window, cx);
                        cx.emit(RowEvent::Saved(updated));
                    }
                    Err(e) => this.fail(e, "Failed to update", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The dropdown picked another option.
    fn choose(&mut self, label: String, window: &mut Window, cx: &mut Context<Self>) {
        if label == self.item.selected {
            return;
        }
        self.switching = true;
        cx.notify();
        let (api, id) = (self.stores.api.clone(), self.item.id);
        let body = wm_api::types::EnvVarUpdateInput {
            selected: Some(label),
            ..Default::default()
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = api.env_vars().update(id, &body).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.switching = false;
                match result {
                    Ok(updated) => {
                        this.set_item(updated.clone(), window, cx);
                        cx.emit(RowEvent::Saved(updated));
                    }
                    Err(e) => {
                        this.fail(e, "Failed to switch", cx);
                        // Put the dropdown back on what the daemon has.
                        this.sync_select(window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn make_plain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switching = true;
        cx.notify();
        let (api, id) = (self.stores.api.clone(), self.item.id);
        let body = wm_api::types::EnvVarUpdateInput {
            options: Some(vec![]),
            ..Default::default()
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = api.env_vars().update(id, &body).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.switching = false;
                match result {
                    Ok(updated) => {
                        this.set_item(updated.clone(), window, cx);
                        cx.emit(RowEvent::Saved(updated));
                        this.stores.toast_success("Now a plain value", cx);
                    }
                    Err(e) => this.fail(e, "Failed to update", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_options(&self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        options_dialog::open(
            self.stores.clone(),
            self.item.clone(),
            move |updated, window, cx| {
                weak.update(cx, |row, cx| {
                    row.set_item(updated.clone(), window, cx);
                    cx.emit(RowEvent::Saved(updated));
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn confirm_plain(&self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        dialogs::confirm(
            window,
            cx,
            format!("Make “{}” a plain value?", self.item.key),
            "The other options are removed. The current value stays as it is.",
            "Remove options",
            false,
            move |window, cx| {
                weak.update(cx, |row, cx| row.make_plain(window, cx)).ok();
            },
        );
    }
}

impl Render for EnvVarRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.item.id;
        let is_choice = model::is_choice(&self.item);
        let busy = self.saving || self.deleting || self.toggling_private || self.switching;
        let lock = self.saving || self.deleting || self.toggling_private;
        let dirty = self.dirty(cx);
        let private = self.item.private;
        let weak = cx.entity().downgrade();

        let value_cell = if is_choice {
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .when_some(self.select.clone(), |d, select| {
                    d.child(div().w(px(160.)).child(Select::new(&select).disabled(busy)))
                })
                .child(div().flex_1().min_w_0().child(secret_input(
                    &self.value,
                    private,
                    busy,
                    true,
                )))
        } else {
            h_flex()
                .flex_1()
                .min_w_0()
                .child(div().flex_1().min_w_0().child(secret_input(
                    &self.value,
                    private,
                    busy,
                    false,
                )))
        };

        let w_private = weak.clone();
        let w_options = weak.clone();
        h_flex()
            .id(SharedString::from(format!("env-row-{id}")))
            .gap_2()
            .p_3()
            .items_center()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .w(px(192.))
                    .flex_shrink_0()
                    .child(secret_input(&self.key, false, lock, false)),
            )
            .child(value_cell)
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        Checkbox::new(SharedString::from(format!("env-private-{id}")))
                            .label("Private")
                            .checked(private)
                            .disabled(lock)
                            .tooltip("Private: masked here, and never shown to AI or agents")
                            .on_click(move |checked, window, cx| {
                                let checked = *checked;
                                w_private
                                    .update(cx, |row, cx| row.toggle_private(checked, window, cx))
                                    .ok();
                            }),
                    )
                    .child(
                        Checkbox::new(SharedString::from(format!("env-options-{id}")))
                            .label("Options")
                            .checked(is_choice)
                            .disabled(busy)
                            .tooltip("Pick the value from a list of options instead of typing it")
                            .on_click(move |checked, window, cx| {
                                let checked = *checked;
                                w_options
                                    .update(cx, |row, cx| {
                                        if checked {
                                            row.open_options(window, cx);
                                        } else {
                                            row.confirm_plain(window, cx);
                                        }
                                    })
                                    .ok();
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("env-edit-options-{id}")))
                            .ghost()
                            .icon(IconName::ListChecks)
                            .tooltip("Edit options")
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_options(window, cx)),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("env-save-{id}")))
                            .ghost()
                            .icon(IconName::Save)
                            .tooltip(if self.saving { "Saving…" } else { "Save" })
                            .disabled(!dirty || lock)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    )
                    .child(
                        Button::new(SharedString::from(format!("env-delete-{id}")))
                            .ghost()
                            .icon(IconName::Trash)
                            .tooltip("Delete")
                            .disabled(lock)
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.emit(RowEvent::RequestDelete(this.item.clone()));
                            })),
                    ),
            )
    }
}

/// A variable taken from the workspace's shared config: shown, never edited.
pub struct SharedEnvVarRow {
    item: EnvVar,
    key: Entity<InputState>,
    value: Entity<InputState>,
}

impl SharedEnvVarRow {
    pub fn new(item: EnvVar, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = crate::ui::text_input(window, cx, "", &item.key);
        let value = secret_state(window, cx, "", &item.value, item.private);
        Self { item, key, value }
    }

    pub fn set_item(&mut self, item: EnvVar, window: &mut Window, cx: &mut Context<Self>) {
        set_text(&self.key, &item.key, window, cx);
        set_text(&self.value, &item.value, window, cx);
        if item.private != self.item.private {
            set_secret(&self.value, item.private, window, cx);
        }
        self.item = item;
        cx.notify();
    }
}

impl Render for SharedEnvVarRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_choice = model::is_choice(&self.item);
        h_flex()
            .gap_2()
            .p_3()
            .items_center()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.3))
            .child(
                h_flex()
                    .w(px(192.))
                    .flex_shrink_0()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(IconName::Lock)
                            .size(px(14.))
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(secret_input(&self.key, false, false, true)),
                    ),
            )
            .child(div().flex_1().min_w_0().child(secret_input(
                &self.value,
                self.item.private,
                false,
                true,
            )))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .when(is_choice, |d| d.child(pill(self.item.selected.clone())))
                    .when(self.item.private, |d| d.child(pill("private"))),
            )
    }
}
