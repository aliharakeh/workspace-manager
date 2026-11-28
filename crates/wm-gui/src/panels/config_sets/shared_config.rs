//! The workspace's shared config (`shared-config-dialog.tsx`): sets of
//! variables that app config sets link to. A change here reaches every linked
//! config set at once; the apps only read them.

use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div,
    px,
};
use wm_api::types::{
    EnvVarCreateInput, EnvVarUpdateInput, SharedEnvVar, SharedSet, SharedSetDetail,
};

use crate::panels::env_vars::options_dialog;
use crate::panels::env_vars::provider::EnvProviderEditor;
use super::pick::{Choice, pick_button};
use super::set_dialogs::description;
use crate::state::{AppStoreEvent, Stores};
use crate::ui::dialogs;
use crate::ui::prelude::*;

// ------------------------------------------------------------------ pure logic

/// "app / config set" lines of everywhere a shared variable is used.
pub fn usage_lines(v: &SharedEnvVar) -> Vec<String> {
    v.used_by
        .iter()
        .map(|u| format!("{} / {}", u.app_name, u.config_set_name))
        .collect()
}

/// Which set is selected after a reload: the preferred one, else the one that
/// was selected, else the first (all only when still there).
pub fn choose_selected(ids: &[i64], prefer: Option<i64>, selected: Option<i64>) -> Option<i64> {
    prefer
        .filter(|p| ids.contains(p))
        .or_else(|| selected.filter(|s| ids.contains(s)))
        .or_else(|| ids.first().copied())
}

/// How many distinct app config sets use the set's variables.
pub fn used_count(detail: Option<&SharedSetDetail>) -> usize {
    let mut ids: Vec<i64> = detail
        .map(|d| {
            d.vars
                .iter()
                .flat_map(|v| v.used_by.iter().map(|u| u.config_set_id))
                .collect()
        })
        .unwrap_or_default();
    ids.sort_unstable();
    ids.dedup();
    ids.len()
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { one.into() } else { many.into() }
}

/// The toast after saving a variable.
pub fn saved_message(used_by: usize) -> String {
    if used_by > 0 {
        format!(
            "Updated in {used_by} config set{}",
            plural(used_by, "", "s")
        )
    } else {
        "Variable updated".into()
    }
}

/// The text of the "delete variable" confirmation.
pub fn delete_var_text(v: &SharedEnvVar) -> String {
    if v.used_by.is_empty() {
        "No app uses it yet.".into()
    } else {
        format!(
            "It is used by {} app config set{} ({}) and is removed from all of them.",
            v.used_by.len(),
            plural(v.used_by.len(), "", "s"),
            usage_lines(v).join(", ")
        )
    }
}

/// The text of the "delete set" confirmation.
pub fn delete_set_text(used: usize) -> String {
    if used > 0 {
        format!(
            "{used} app config set{} it. Their shared variables are removed and they stop sharing.",
            plural(used, " uses", "s use")
        )
    } else {
        "Its variables are deleted. No app config set uses it.".into()
    }
}

// ------------------------------------------------------------------- variable row

struct SharedVarRow {
    stores: Stores,
    parent: WeakEntity<SharedConfigDialog>,
    item: SharedEnvVar,
    /// A newer version of the item, applied at the next render.
    pending: Option<SharedEnvVar>,
    key: Entity<InputState>,
    value: Entity<InputState>,
    saving: bool,
}

impl SharedVarRow {
    fn new(
        stores: Stores,
        parent: WeakEntity<SharedConfigDialog>,
        item: SharedEnvVar,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Self {
        let key = text_input(window, cx, "", &item.key);
        let value = cx.new(|cx| {
            let mut s = InputState::new(window, cx).default_value(item.value.clone());
            if item.private {
                s = s.masked(true);
            }
            s
        });
        Self {
            stores,
            parent,
            item,
            pending: None,
            key,
            value,
            saving: false,
        }
    }

    fn is_choice(&self) -> bool {
        !self.item.options.is_empty()
    }

    fn dirty(&self, cx: &gpui::App) -> bool {
        input_value(&self.key, cx).trim() != self.item.key
            || (!self.is_choice() && input_value(&self.value, cx) != self.item.value)
    }

    fn apply_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.pending.take() else {
            return;
        };
        if item.key != self.item.key || item.value != self.item.value {
            self.key
                .update(cx, |s, cx| s.set_value(item.key.clone(), window, cx));
            self.value
                .update(cx, |s, cx| s.set_value(item.value.clone(), window, cx));
        }
        if item.private != self.item.private {
            self.value
                .update(cx, |s, cx| s.set_masked(item.private, window, cx));
        }
        self.item = item;
    }

    fn update(&mut self, body: EnvVarUpdateInput, success: Option<String>, cx: &mut Context<Self>) {
        self.saving = true;
        cx.notify();
        let stores = self.stores.clone();
        let id = self.item.id;
        cx.spawn(async move |this, cx| {
            let r = stores.api.shared_sets().update_var(id, &body).await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match r {
                    Ok(_) => {
                        let _ = this.parent.update(cx, |p, cx| p.load(None, true, cx));
                        if let Some(m) = success {
                            this.stores.toast_success(m, cx);
                        }
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to update", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_options(&self, window: &mut Window, cx: &mut Context<Self>) {
        let parent = self.parent.clone();
        options_dialog::open_shared(
            self.stores.clone(),
            &self.item,
            move |_, _, cx| {
                let _ = parent.update(cx, |p, cx| p.load(None, true, cx));
            },
            window,
            cx,
        );
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let key = input_value(&self.key, cx).trim().to_string();
        if key.is_empty() {
            self.stores.toast_error("Key is required", "", cx);
            return;
        }
        if !self.dirty(cx) {
            return;
        }
        let body = if self.is_choice() {
            EnvVarUpdateInput {
                key: Some(key),
                ..Default::default()
            }
        } else {
            EnvVarUpdateInput {
                key: Some(key),
                value: Some(input_value(&self.value, cx)),
                ..Default::default()
            }
        };
        let msg = saved_message(self.item.used_by.len());
        self.update(body, Some(msg), cx);
    }
}

impl Render for SharedVarRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_pending(window, cx);
        let theme = cx.theme().clone();
        let id = self.item.id as usize;
        let busy = self.saving;
        let dirty = self.dirty(cx);
        let choice = self.is_choice();
        let private = self.item.private;
        let used = self.item.used_by.len();
        let lines = usage_lines(&self.item);
        let item = self.item.clone();
        let parent = self.parent.clone();

        let used_by = if used == 0 {
            div().id(("used-by", id)).child(pill("unused"))
        } else {
            tooltip_text(
                div()
                    .id(("used-by", id))
                    .child(pill(format!("used by {used}"))),
                lines.join("\n"),
            )
        };

        h_flex()
            .items_center()
            .gap_2()
            .p_3()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .w(px(192.))
                    .flex_shrink_0()
                    .child(Input::new(&self.key).disabled(busy)),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.value)
                        .disabled(busy || choice)
                        .when(private, |i| i.mask_toggle()),
                ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .child(used_by)
                    .child(
                        div().px_1().child(
                            Checkbox::new(("shared-private", id))
                                .checked(private)
                                .label("Private")
                                .disabled(busy)
                                .on_click(cx.listener(|this, c: &bool, _, cx| {
                                    this.update(
                                        EnvVarUpdateInput {
                                            private: Some(*c),
                                            ..Default::default()
                                        },
                                        None,
                                        cx,
                                    )
                                })),
                        ),
                    )
                    .child(
                        Button::new(("shared-options", id))
                            .ghost()
                            .small()
                            .icon(IconName::ListChecks)
                            .tooltip("Pick the value from a list of options")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_options(window, cx)
                            })),
                    )
                    .child(
                        Button::new(("shared-save", id))
                            .ghost()
                            .small()
                            .icon(IconName::Save)
                            .tooltip("Save")
                            .disabled(!dirty || busy)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )
                    .child(
                        Button::new(("shared-delete", id))
                            .ghost()
                            .small()
                            .icon(IconName::Trash)
                            .tooltip("Delete")
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                let item = item.clone();
                                let _ = parent
                                    .update(cx, |p, cx| p.confirm_delete_var(item, window, cx));
                            }),
                    ),
            )
    }
}

// ----------------------------------------------------------------------- dialog

pub struct SharedConfigDialog {
    stores: Stores,
    workspace_id: i64,
    workspace_name: String,
    sets: Vec<SharedSet>,
    selected: Option<i64>,
    detail: Option<SharedSetDetail>,
    loading: bool,
    busy: bool,
    creating_set: bool,
    new_set_name: Entity<InputState>,
    renaming: bool,
    rename: Entity<InputState>,
    new_key: Entity<InputState>,
    new_value: Entity<InputState>,
    rows: HashMap<i64, Entity<SharedVarRow>>,
    /// The script editor of the selected set.
    provider: Option<(i64, Entity<EnvProviderEditor>)>,
    seq: u64,
    _subs: Vec<Subscription>,
}

/// Opens the workspace's shared config.
pub fn open_shared_config(
    stores: &Stores,
    workspace_id: i64,
    window: &mut Window,
    cx: &mut gpui::App,
) -> bool {
    let Some(ws) = stores.workspaces.read(cx).get(workspace_id).cloned() else {
        return false;
    };
    let dialog = cx.new(|cx| SharedConfigDialog::new(stores, workspace_id, &ws.name, window, cx));
    dialogs::open_view_dialog(
        window,
        cx,
        Some(format!("Shared config · {}", ws.name).into()),
        px(896.),
        dialog,
        None,
    );
    true
}

impl SharedConfigDialog {
    /// Builds the dialog and starts loading.
    pub fn new(
        stores: &Stores,
        workspace_id: i64,
        workspace_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let new_set_name = text_input(window, cx, "dev2", "");
        let rename = text_input(window, cx, "", "");
        let new_key = text_input(window, cx, "DATABASE_URL", "");
        let new_value = text_input(window, cx, "value", "");
        let mut subs = vec![cx.subscribe(
            &stores.apps,
            |this: &mut SharedConfigDialog, _, ev: &AppStoreEvent, cx| {
                if let AppStoreEvent::SharedChanged { ids } = ev
                    && (ids.is_empty() || ids.contains(&this.workspace_id))
                {
                    this.load(None, true, cx);
                }
            },
        )];
        subs.push(cx.subscribe_in(
            &new_set_name,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.create_set(window, cx);
                }
            },
        ));
        subs.push(
            cx.subscribe_in(&rename, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.rename_set(window, cx);
                }
            }),
        );
        subs.push(cx.subscribe_in(
            &new_value,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_var(window, cx);
                }
            },
        ));
        let mut d = SharedConfigDialog {
            stores: stores.clone(),
            workspace_id,
            workspace_name: workspace_name.to_string(),
            sets: vec![],
            selected: None,
            detail: None,
            loading: true,
            busy: false,
            creating_set: false,
            new_set_name,
            renaming: false,
            rename,
            new_key,
            new_value,
            rows: HashMap::new(),
            provider: None,
            seq: 0,
            _subs: subs,
        };
        d.load(None, false, cx);
        d
    }

    /// Fetches the sets and the selected one's variables (`load`). `silent`
    /// keeps what is shown and swallows errors.
    pub fn load(&mut self, prefer: Option<i64>, silent: bool, cx: &mut Context<Self>) {
        self.seq += 1;
        let seq = self.seq;
        if !silent {
            self.loading = true;
        }
        let api = self.stores.api.clone();
        let ws = self.workspace_id;
        let current = self.selected;
        cx.spawn(async move |this, cx| {
            let result: Result<_, crate::api::ApiError> = async {
                let list = api.shared_sets().list(ws).await?;
                let ids: Vec<i64> = list.iter().map(|s| s.id).collect();
                let id = choose_selected(&ids, prefer, current);
                let detail = match id {
                    Some(id) => Some(api.shared_sets().get(id).await?),
                    None => None,
                };
                Ok((list, id, detail))
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.seq != seq {
                    return;
                }
                match result {
                    Ok((list, id, detail)) => {
                        this.sets = list;
                        this.selected = id;
                        this.detail = detail;
                    }
                    Err(e) => {
                        if !silent {
                            this.stores
                                .toast_error(&e.message, "Failed to load shared config", cx);
                        }
                    }
                }
                if !silent {
                    this.loading = false;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Runs a write with the dialog busy; `then` shows the outcome.
    fn run<T: Send + 'static>(
        &mut self,
        failure: &'static str,
        task: impl std::future::Future<Output = Result<T, crate::api::ApiError>> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match r {
                    Ok(v) => done(this, v, window, cx),
                    Err(e) => this.stores.toast_error(&e.message, failure, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn create_set(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = input_value(&self.new_set_name, cx).trim().to_string();
        if name.is_empty() {
            self.stores.toast_error("Name is required", "", cx);
            return;
        }
        let api = self.stores.api.clone();
        let ws = self.workspace_id;
        self.run(
            "Failed to create",
            async move { api.shared_sets().create(ws, &name).await },
            |this, created, window, cx| {
                this.new_set_name
                    .update(cx, |s, cx| s.set_value("", window, cx));
                this.creating_set = false;
                this.load(Some(created.id), true, cx);
                this.stores
                    .toast_success(format!("Created “{}”", created.name), cx);
            },
            window,
            cx,
        );
    }

    fn rename_set(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self
            .selected
            .and_then(|id| self.sets.iter().find(|s| s.id == id).cloned())
        else {
            return;
        };
        let name = input_value(&self.rename, cx).trim().to_string();
        if name.is_empty() {
            self.stores.toast_error("Name is required", "", cx);
            return;
        }
        let api = self.stores.api.clone();
        self.run(
            "Failed to rename",
            async move {
                if name != sel.name {
                    api.shared_sets().rename(sel.id, &name).await?;
                }
                Ok(sel.id)
            },
            |this, id, _, cx| {
                this.renaming = false;
                this.load(Some(id), true, cx);
            },
            window,
            cx,
        );
    }

    fn delete_set(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        let api = self.stores.api.clone();
        self.run(
            "Failed to delete",
            async move { api.shared_sets().delete(id).await },
            |this, _, _, cx| {
                this.selected = None;
                this.load(None, true, cx);
                this.stores.toast_success("Shared config set deleted", cx);
            },
            window,
            cx,
        );
    }

    fn add_var(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(set) = self.selected else {
            return;
        };
        let key = input_value(&self.new_key, cx).trim().to_string();
        if key.is_empty() {
            self.stores.toast_error("Key is required", "", cx);
            return;
        }
        let value = input_value(&self.new_value, cx);
        let api = self.stores.api.clone();
        self.run(
            "Failed to add",
            async move {
                api.shared_sets()
                    .create_var(
                        set,
                        &EnvVarCreateInput {
                            key,
                            value: Some(value),
                            ..Default::default()
                        },
                    )
                    .await
            },
            move |this, _, window, cx| {
                this.new_key.update(cx, |s, cx| s.set_value("", window, cx));
                this.new_value
                    .update(cx, |s, cx| s.set_value("", window, cx));
                this.load(Some(set), true, cx);
            },
            window,
            cx,
        );
    }

    /// Asks before deleting a variable (`pendingDeleteVar`).
    pub fn confirm_delete_var(
        &mut self,
        var: SharedEnvVar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let api = self.stores.api.clone();
        let stores = self.stores.clone();
        let set = self.selected;
        dialogs::confirm(
            window,
            cx,
            format!("Delete “{}”?", var.key),
            delete_var_text(&var),
            "Delete",
            true,
            move |_, cx| {
                let (this, api, stores) = (this.clone(), api.clone(), stores.clone());
                let id = var.id;
                cx.spawn(async move |cx| {
                    let r = api.shared_sets().delete_var(id).await;
                    cx.update(|cx| match r {
                        Ok(_) => {
                            let _ = this.update(cx, |t, cx| t.load(set, true, cx));
                            stores.toast_success("Variable deleted", cx);
                        }
                        Err(e) => stores.toast_error(&e.message, "Failed to delete", cx),
                    });
                })
                .detach();
            },
        );
    }

    fn confirm_delete_set(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self
            .selected
            .and_then(|id| self.sets.iter().find(|s| s.id == id).cloned())
        else {
            return;
        };
        let this = cx.weak_entity();
        dialogs::confirm(
            window,
            cx,
            format!("Delete “{}”?", sel.name),
            delete_set_text(used_count(self.detail.as_ref())),
            "Delete set",
            true,
            move |window, cx| {
                let _ = this.update(cx, |t, cx| t.delete_set(window, cx));
            },
        );
    }

    fn row_view(
        &mut self,
        v: &SharedEnvVar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SharedVarRow> {
        if let Some(row) = self.rows.get(&v.id) {
            if row.read(cx).item != *v {
                row.update(cx, |r, cx| {
                    r.pending = Some(v.clone());
                    cx.notify();
                });
            }
            return row.clone();
        }
        let stores = self.stores.clone();
        let parent = cx.weak_entity();
        let item = v.clone();
        let row = cx.new(|cx| SharedVarRow::new(stores, parent, item, window, cx));
        self.rows.insert(v.id, row.clone());
        row
    }
}

impl Render for SharedConfigDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let busy = self.busy;
        let this = cx.entity();
        let selected = self
            .selected
            .and_then(|id| self.sets.iter().find(|s| s.id == id).cloned());

        let intro = description(
            "Variables every app in this workspace can use. An app config set links to one set here and picks the variables it needs; they are read-only in the app, and a change here reaches all of them straight away.",
            cx,
        );
        if self.loading {
            return v_flex()
                .gap_4()
                .child(intro)
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Loading…"),
                )
                .into_any_element();
        }
        let _ = &self.workspace_name;

        // Left side: the set picker, or the rename field.
        let mut bar = h_flex().flex_wrap().items_center().gap_2();
        if self.renaming {
            bar = bar
                .child(div().w(px(224.)).child(Input::new(&self.rename)))
                .child(
                    Button::new("shared-rename-save")
                        .primary()
                        .label("Save")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.rename_set(window, cx))),
                )
                .child(
                    Button::new("shared-rename-cancel")
                        .ghost()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.renaming = false;
                            cx.notify();
                        })),
                );
        } else if let Some(sel) = &selected {
            let ids: Vec<i64> = self.sets.iter().map(|s| s.id).collect();
            let choices: Vec<Choice> = self
                .sets
                .iter()
                .map(|s| Choice::new(s.name.clone(), s.id == sel.id))
                .collect();
            let sel_name = sel.name.clone();
            bar = bar
                .child(pick_button(
                    "shared-set-pick",
                    sel.name.clone(),
                    choices,
                    busy,
                    move |ix, _, cx| {
                        if let Some(id) = ids.get(ix).copied() {
                            this.update(cx, |this, cx| {
                                this.selected = Some(id);
                                this.load(Some(id), true, cx);
                            });
                        }
                    },
                ))
                .child(
                    Button::new("shared-rename")
                        .ghost()
                        .small()
                        .icon(IconName::Pencil)
                        .tooltip("Rename set")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let name = sel_name.clone();
                            this.rename
                                .update(cx, |s, cx| s.set_value(name, window, cx));
                            this.renaming = true;
                            let f = this.rename.clone();
                            f.update(cx, |s, cx| s.focus(window, cx));
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("shared-delete-set")
                        .ghost()
                        .small()
                        .icon(IconName::Trash)
                        .tooltip("Delete set")
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.confirm_delete_set(window, cx)),
                        ),
                );
        }
        // Right side: creating a set.
        let create = if self.creating_set {
            h_flex()
                .items_center()
                .gap_2()
                .child(div().w(px(176.)).child(Input::new(&self.new_set_name)))
                .child(
                    Button::new("shared-create-set")
                        .primary()
                        .label("Create")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.create_set(window, cx))),
                )
                .child(
                    Button::new("shared-create-cancel")
                        .ghost()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.creating_set = false;
                            cx.notify();
                        })),
                )
                .into_any_element()
        } else {
            Button::new("shared-new-set")
                .outline()
                .icon(IconName::Plus)
                .label("New set")
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.creating_set = true;
                    let f = this.new_set_name.clone();
                    f.update(cx, |s, cx| s.focus(window, cx));
                    cx.notify();
                }))
                .into_any_element()
        };

        let body = if selected.is_none() {
            div()
                .p_6()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .text_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("No shared config yet. Create a set (for example “dev”) and add the variables several apps need, like the database URL.")
                .into_any_element()
        } else {
            let vars: Vec<SharedEnvVar> = self
                .detail
                .as_ref()
                .map(|d| d.vars.clone())
                .unwrap_or_default();
            // Drop rows of variables that are gone.
            self.rows.retain(|id, _| vars.iter().any(|v| v.id == *id));
            let rows: Vec<Entity<SharedVarRow>> =
                vars.iter().map(|v| self.row_view(v, window, cx)).collect();
            let set_id = selected.as_ref().map(|s| s.id).unwrap_or_default();
            if self.provider.as_ref().map(|p| p.0) != Some(set_id) {
                let stores = self.stores.clone();
                let editor = cx.new(|cx| EnvProviderEditor::new(stores, true, set_id, cx));
                self.provider = Some((set_id, editor));
            }
            let provider = self.provider.as_ref().map(|p| p.1.clone());
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .p_3()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .w(px(192.))
                                .flex_shrink_0()
                                .child(Input::new(&self.new_key)),
                        )
                        .child(div().flex_1().min_w_0().child(Input::new(&self.new_value)))
                        .child(
                            Button::new("shared-add-var")
                                .primary()
                                .icon(IconName::Plus)
                                .label("Add")
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.add_var(window, cx)),
                                ),
                        ),
                )
                .children(provider)
                .child(if self.detail.as_ref().is_some_and(|d| d.vars.is_empty()) {
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("This set has no variables yet.")
                        .into_any_element()
                } else {
                    v_flex().gap_2().children(rows).into_any_element()
                })
                .into_any_element()
        };

        v_flex()
            .gap_4()
            .child(intro)
            .child(
                v_flex()
                    .id("shared-config-body")
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .gap_4()
                    .child(
                        h_flex()
                            .items_center()
                            .child(bar)
                            .child(div().ml_auto().child(create)),
                    )
                    .child(body),
            )
            .into_any_element()
    }
}

#[cfg(test)]
impl SharedConfigDialog {
    pub(super) fn add_var_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_var(window, cx);
    }

    pub(super) fn set_new_var_for_test(
        &mut self,
        key: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_key
            .update(cx, |s, cx| s.set_value(key, window, cx));
        self.new_value
            .update(cx, |s, cx| s.set_value(value, window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wm_api::types::SharedUsage;

    fn usage(app: &str, set: &str, id: i64) -> SharedUsage {
        SharedUsage {
            app_id: 1,
            app_name: app.into(),
            config_set_id: id,
            config_set_name: set.into(),
        }
    }

    fn var(key: &str, used_by: Vec<SharedUsage>) -> SharedEnvVar {
        SharedEnvVar {
            id: 1,
            key: key.into(),
            used_by,
            ..Default::default()
        }
    }

    #[test]
    fn selection_after_reload() {
        assert_eq!(choose_selected(&[1, 2, 3], Some(2), Some(1)), Some(2));
        assert_eq!(choose_selected(&[1, 2, 3], None, Some(3)), Some(3));
        assert_eq!(choose_selected(&[1, 2, 3], Some(9), Some(8)), Some(1));
        assert_eq!(choose_selected(&[], Some(1), Some(1)), None);
    }

    #[test]
    fn used_count_counts_config_sets_once() {
        let d = SharedSetDetail {
            vars: vec![
                var("A", vec![usage("web", "dev", 1), usage("api", "dev", 2)]),
                var("B", vec![usage("web", "dev", 1)]),
            ],
            ..Default::default()
        };
        assert_eq!(used_count(Some(&d)), 2);
        assert_eq!(used_count(None), 0);
    }

    #[test]
    fn copy_text_matches_the_react_dialog() {
        assert_eq!(saved_message(0), "Variable updated");
        assert_eq!(saved_message(1), "Updated in 1 config set");
        assert_eq!(saved_message(2), "Updated in 2 config sets");
        let v = var("A", vec![usage("web", "dev", 1)]);
        assert_eq!(usage_lines(&v), vec!["web / dev"]);
        assert_eq!(
            delete_var_text(&v),
            "It is used by 1 app config set (web / dev) and is removed from all of them."
        );
        assert_eq!(delete_var_text(&var("B", vec![])), "No app uses it yet.");
        assert_eq!(
            delete_set_text(1),
            "1 app config set uses it. Their shared variables are removed and they stop sharing."
        );
        assert_eq!(
            delete_set_text(2),
            "2 app config sets use it. Their shared variables are removed and they stop sharing."
        );
        assert_eq!(
            delete_set_text(0),
            "Its variables are deleted. No app config set uses it."
        );
    }
}
