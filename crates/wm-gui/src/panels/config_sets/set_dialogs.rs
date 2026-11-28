//! The switcher's dialogs: new config set, rename, and "copy into current"
//! (`config-set-switcher.tsx`).

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, WeakEntity, Window, div, px,
};
use wm_api::types::{ConfigSet, ConfigSetCreateInput};

use super::parts_picker::PartsPicker;
use super::pick::{Choice, pick_button};
use super::selection::{parts_enabled, sel_to_parts};
use super::switcher::ConfigSetSwitcher;
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::field;
use crate::ui::prelude::*;

/// The muted paragraph under a dialog's title.
pub fn description(text: impl Into<SharedString>, cx: &gpui::App) -> gpui::AnyElement {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
        .into_any_element()
}

/// Cancel and the primary button, right-aligned (`DialogFooter`).
pub fn footer(
    cancel_id: impl Into<gpui::ElementId>,
    cancel_disabled: bool,
    primary: impl IntoElement,
) -> impl IntoElement {
    h_flex()
        .justify_end()
        .gap_2()
        .child(
            Button::new(cancel_id)
                .outline()
                .label("Cancel")
                .disabled(cancel_disabled)
                .on_click(|_, window, cx| dialogs::close(window, cx)),
        )
        .child(primary)
}

// --------------------------------------------------------------------- create

pub struct CreateSetDialog {
    stores: Stores,
    switcher: WeakEntity<ConfigSetSwitcher>,
    app_id: i64,
    sets: Vec<ConfigSet>,
    name: Entity<InputState>,
    copy_from: Option<i64>,
    picker: Entity<PartsPicker>,
    saving: bool,
}

/// Opens "New config set". It starts by copying from the active set.
pub fn open_create(
    stores: &Stores,
    switcher: WeakEntity<ConfigSetSwitcher>,
    app_id: i64,
    sets: Vec<ConfigSet>,
    active: Option<ConfigSet>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let name = text_input(window, cx, "Staging", "");
    let focus = gpui::Focusable::focus_handle(name.read(cx), cx);
    let api = stores.api.clone();
    let picker = cx.new(|cx| PartsPicker::new(api, "create-parts", window, cx));
    let copy_from = active.map(|a| a.id);
    if let Some(id) = copy_from {
        picker.update(cx, |p, cx| p.load(id, cx));
    }
    let dialog = cx.new(|_| CreateSetDialog {
        stores: stores.clone(),
        switcher,
        app_id,
        sets,
        name,
        copy_from,
        picker,
        saving: false,
    });
    dialogs::open_view_dialog(
        window,
        cx,
        Some("New config set".into()),
        px(768.),
        dialog,
        Some(focus),
    );
}

impl CreateSetDialog {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = input_value(&self.name, cx).trim().to_string();
        if name.is_empty() {
            self.stores.toast_error("Name is required", "", cx);
            return;
        }
        let parts = self
            .copy_from
            .map(|_| sel_to_parts(self.picker.read(cx).sel()));
        if let Some(p) = &parts
            && !parts_enabled(p)
        {
            self.stores
                .toast_error("Select at least one item to copy", "", cx);
            return;
        }
        self.saving = true;
        cx.notify();
        let stores = self.stores.clone();
        let app_id = self.app_id;
        let copy_from = self.copy_from;
        cx.spawn_in(window, async move |this, cx| {
            let created = stores
                .api
                .config_sets()
                .create(
                    app_id,
                    &ConfigSetCreateInput {
                        name,
                        copy_from_id: copy_from,
                        activate: Some(true),
                        parts,
                    },
                )
                .await;
            let result = match created {
                Ok(c) => stores.api.apps().get(app_id).await.map(|app| (c, app)),
                Err(e) => Err(e),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok((created, app)) => {
                        this.stores.apps.update(cx, |a, cx| a.upsert(app, cx));
                        let switcher = this.switcher.clone();
                        let _ = switcher.update(cx, |s, cx| s.reload(cx));
                        dialogs::close(window, cx);
                        this.stores.toast_success(
                            if copy_from.is_none() {
                                format!("Created “{}”", created.name)
                            } else {
                                format!("Created “{}” (copied)", created.name)
                            },
                            cx,
                        );
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to create", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for CreateSetDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let choices: Vec<Choice> =
            std::iter::once(Choice::new("Empty (start fresh)", self.copy_from.is_none()))
                .chain(
                    self.sets
                        .iter()
                        .map(|s| Choice::new(s.name.clone(), self.copy_from == Some(s.id))),
                )
                .collect();
        let ids: Vec<i64> = self.sets.iter().map(|s| s.id).collect();
        let current = match self.copy_from {
            None => "Empty (start fresh)".to_string(),
            Some(id) => self
                .sets
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.name.clone())
                .unwrap_or_default(),
        };
        let saving = self.saving;
        v_flex()
            .gap_4()
            .child(description(
                "Each set has its own env vars, templates, and run configurations. Optionally copy selected parts from an existing set.",
                cx,
            ))
            .child(field("Name", Input::new(&self.name)))
            .child(field(
                "Copy from",
                div().flex().child(pick_button(
                    "create-copy-from",
                    current,
                    choices,
                    saving,
                    move |ix, _, cx| {
                        this.update(cx, |this, cx| {
                            this.copy_from = if ix == 0 { None } else { ids.get(ix - 1).copied() };
                            let picked = this.copy_from;
                            this.picker.update(cx, |p, cx| match picked {
                                Some(id) => p.load(id, cx),
                                None => p.clear(cx),
                            });
                            cx.notify();
                        });
                    },
                )),
            ))
            .when_some(self.copy_from, |d, _| d.child(self.picker.clone()))
            .child(footer(
                "create-cancel",
                false,
                Button::new("create-ok")
                    .primary()
                    .label(if saving { "Creating…" } else { "Create" })
                    .disabled(saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            ))
    }
}

use gpui::prelude::FluentBuilder as _;

// --------------------------------------------------------------------- rename

pub struct RenameSetDialog {
    stores: Stores,
    switcher: WeakEntity<ConfigSetSwitcher>,
    app_id: i64,
    set: ConfigSet,
    name: Entity<InputState>,
    saving: bool,
    _sub: Subscription,
}

pub fn open_rename(
    stores: &Stores,
    switcher: WeakEntity<ConfigSetSwitcher>,
    app_id: i64,
    set: ConfigSet,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let name = text_input(window, cx, "", &set.name);
    let focus = gpui::Focusable::focus_handle(name.read(cx), cx);
    let stores = stores.clone();
    let dialog = cx.new(|cx| {
        let sub = cx.subscribe_in(
            &name,
            window,
            |this: &mut RenameSetDialog, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.save(window, cx);
                }
            },
        );
        RenameSetDialog {
            stores,
            switcher,
            app_id,
            set,
            name,
            saving: false,
            _sub: sub,
        }
    });
    dialogs::open_view_dialog(
        window,
        cx,
        Some("Rename config set".into()),
        px(448.),
        dialog,
        Some(focus),
    );
}

impl RenameSetDialog {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = input_value(&self.name, cx).trim().to_string();
        if name.is_empty() {
            self.stores.toast_error("Name is required", "", cx);
            return;
        }
        if self.saving {
            return;
        }
        self.saving = true;
        cx.notify();
        let stores = self.stores.clone();
        let id = self.set.id;
        let _ = self.app_id;
        cx.spawn_in(window, async move |this, cx| {
            let result = stores.api.config_sets().update(id, &name).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(updated) => {
                        let _ = this.switcher.update(cx, |s, cx| s.reload(cx));
                        dialogs::close(window, cx);
                        this.stores
                            .toast_success(format!("Renamed to “{}”", updated.name), cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to rename", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for RenameSetDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let saving = self.saving;
        v_flex()
            .gap_4()
            .child(description(
                format!("Change the display name of “{}”.", self.set.name),
                cx,
            ))
            .child(field("Name", Input::new(&self.name)))
            .child(footer(
                "rename-cancel",
                false,
                Button::new("rename-ok")
                    .primary()
                    .label(if saving { "Saving…" } else { "Rename" })
                    .disabled(saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            ))
    }
}

// ------------------------------------------------------------------ copy into

pub struct CopyIntoDialog {
    stores: Stores,
    switcher: WeakEntity<ConfigSetSwitcher>,
    target: ConfigSet,
    sets: Vec<ConfigSet>,
    source: Option<i64>,
    picker: Entity<PartsPicker>,
    saving: bool,
}

pub fn open_copy_into(
    stores: &Stores,
    switcher: WeakEntity<ConfigSetSwitcher>,
    target: ConfigSet,
    sets: Vec<ConfigSet>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let api = stores.api.clone();
    let picker = cx.new(|cx| PartsPicker::new(api, "copy-parts", window, cx));
    let source = sets.iter().find(|s| s.id != target.id).map(|s| s.id);
    if let Some(id) = source {
        picker.update(cx, |p, cx| p.load(id, cx));
    }
    let title = format!("Copy into “{}”", target.name);
    let dialog = cx.new(|_| CopyIntoDialog {
        stores: stores.clone(),
        switcher,
        target,
        sets,
        source,
        picker,
        saving: false,
    });
    dialogs::open_view_dialog(window, cx, Some(title.into()), px(768.), dialog, None);
}

impl CopyIntoDialog {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.source else {
            self.stores.toast_error("Pick a source config set", "", cx);
            return;
        };
        let parts = sel_to_parts(self.picker.read(cx).sel());
        if !parts_enabled(&parts) {
            self.stores
                .toast_error("Select at least one item to copy", "", cx);
            return;
        }
        self.saving = true;
        cx.notify();
        let stores = self.stores.clone();
        let target = self.target.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = stores
                .api
                .config_sets()
                .copy_from(target.id, source, Some(&parts))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(_) => {
                        let _ = this.switcher.update(cx, |s, cx| s.reload(cx));
                        dialogs::close(window, cx);
                        this.stores
                            .toast_success(format!("Copied into “{}”", target.name), cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to copy", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for CopyIntoDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let others: Vec<&ConfigSet> = self
            .sets
            .iter()
            .filter(|s| s.id != self.target.id)
            .collect();
        let ids: Vec<i64> = others.iter().map(|s| s.id).collect();
        let choices: Vec<Choice> = others
            .iter()
            .map(|s| Choice::new(s.name.clone(), self.source == Some(s.id)))
            .collect();
        let current = others
            .iter()
            .find(|s| self.source == Some(s.id))
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let saving = self.saving;
        v_flex()
            .gap_4()
            .child(description(
                "Replaces the selected parts in the current set with a copy from another set.",
                cx,
            ))
            .child(field(
                "Source set",
                div().flex().child(pick_button(
                    "copy-source",
                    current,
                    choices,
                    saving,
                    move |ix, _, cx| {
                        let Some(id) = ids.get(ix).copied() else {
                            return;
                        };
                        this.update(cx, |this, cx| {
                            this.source = Some(id);
                            this.picker.update(cx, |p, cx| p.load(id, cx));
                            cx.notify();
                        });
                    },
                )),
            ))
            .child(self.picker.clone())
            .child(footer(
                "copy-cancel",
                false,
                Button::new("copy-ok")
                    .primary()
                    .label(if saving {
                        "Copying…"
                    } else {
                        "Replace with copy"
                    })
                    .disabled(saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            ))
    }
}
