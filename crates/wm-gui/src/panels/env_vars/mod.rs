//! Env vars panel (`env-vars-panel.tsx`): the app's variables of the active
//! config set, shared rows, options (choices), private values, the dynamic
//! environment script and file import.
//!
//! Unsaved edits of a row live in the row's own entity, which survives the
//! silent refetch after another client's write (`dataEpoch` in React).

mod model;
pub(crate) mod options_dialog;
pub(crate) mod provider;
mod row;
mod script_button;
mod secret;
mod unlink_dialog;

use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::{ConfigSet, EnvVar, EnvVarCreateInput};

use self::provider::EnvProviderEditor;
use self::row::{EnvVarRow, RowEvent, SharedEnvVarRow};
use self::script_button::ScriptRunButton;
use self::secret::{secret_input, secret_state, set_secret, set_text};
use super::config_sets::link_shared::{LinkSharedParams, open_link_shared};
use super::{PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::state::{AppStoreEvent, Level};
use crate::ui::dialogs;
use crate::ui::field;
use crate::ui::prelude::*;

pub static PANEL: PanelDef = PanelDef {
    id: "env_vars",
    title: "Env",
    icon: IconName::Variable,
    placement: Placement::AppTab(AppTab::Env),
    build,
};

fn build(ctx: &PanelCtx, window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| EnvVarsPanel::new(ctx, window, cx)).into()
}

pub struct EnvVarsPanel {
    ctx: PanelCtx,
    /// The config set whose variables are shown (None: none is active).
    active_set: Option<i64>,
    vars: Vec<EnvVar>,
    config_set: Option<ConfigSet>,
    loading: bool,
    load_seq: u64,
    key: Entity<InputState>,
    value: Entity<InputState>,
    search: Entity<InputState>,
    is_private: bool,
    adding: bool,
    importing: bool,
    rows: HashMap<i64, Entity<EnvVarRow>>,
    row_subs: HashMap<i64, Subscription>,
    shared_rows: HashMap<i64, Entity<SharedEnvVarRow>>,
    provider: Option<Entity<EnvProviderEditor>>,
    shared_script: Option<Entity<ScriptRunButton>>,
    _subs: Vec<Subscription>,
}

impl EnvVarsPanel {
    fn new(ctx: PanelCtx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let active_set = ctx.app(cx).and_then(|a| a.active_config_set_id);
        let key = crate::ui::text_input(window, cx, "API_URL", "");
        let value = secret_state(window, cx, "https://…", "", false);
        let search = crate::ui::text_input(window, cx, "Search key or value…", "");
        let provider = active_set.map(|id| {
            let stores = ctx.stores.clone();
            cx.new(|cx| EnvProviderEditor::new(stores, false, id, cx))
        });

        let mut subs = Vec::new();
        subs.push(
            cx.subscribe_in(&value, window, |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.add(window, cx);
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&search, window, |_, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    cx.notify();
                }
            }),
        );
        // Another writer changed this app's data: refetch in place.
        let apps = ctx.stores.apps.clone();
        subs.push(
            cx.subscribe_in(&apps, window, |this, _, ev: &AppStoreEvent, window, cx| {
                if this.affected_by(ev, cx) {
                    this.load(true, window, cx);
                    if let Some(b) = &this.shared_script {
                        b.update(cx, |b, cx| b.load(cx));
                    }
                }
            }),
        );

        let mut panel = Self {
            ctx,
            active_set,
            vars: vec![],
            config_set: None,
            loading: true,
            load_seq: 0,
            key,
            value,
            search,
            is_private: false,
            adding: false,
            importing: false,
            rows: HashMap::new(),
            row_subs: HashMap::new(),
            shared_rows: HashMap::new(),
            provider,
            shared_script: None,
            _subs: subs,
        };
        panel.load(false, window, cx);
        panel
    }

    /// Whether a store event concerns this panel: writes to the app's
    /// variables or config sets, or to its own workspace's shared config
    /// (ids are workspace ids; none means any).
    fn affected_by(&self, ev: &AppStoreEvent, cx: &gpui::App) -> bool {
        match ev {
            AppStoreEvent::AppDataChanged { entity } => {
                matches!(entity.as_str(), "envVar" | "configSet" | "sharedSet")
            }
            AppStoreEvent::SharedChanged { ids } => {
                let ws = self
                    .ctx
                    .app(cx)
                    .map(|a| a.workspace_id)
                    .or(self.ctx.workspace_id);
                ids.is_empty() || ws.is_none_or(|w| ids.contains(&w))
            }
        }
    }

    /// A silent load swaps the rows without the loading state, which would
    /// replace the list and reset the scroll position.
    fn load(&mut self, silent: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.load_seq += 1;
        let seq = self.load_seq;
        if !silent {
            self.loading = true;
            cx.notify();
        }
        let api = self.ctx.stores.api.clone();
        let (app_id, active) = (self.ctx.app_id(), self.active_set);
        cx.spawn_in(window, async move |this, cx| {
            let (envs, config_sets) = (api.env_vars(), api.config_sets());
            let (list, sets) = futures::join!(envs.list(app_id), config_sets.list(app_id));
            let _ = this.update_in(cx, |this, window, cx| {
                if seq != this.load_seq {
                    return;
                }
                this.loading = false;
                match (list, sets) {
                    (Ok(list), Ok(sets)) => {
                        this.config_set = sets.into_iter().find(|s| Some(s.id) == active);
                        this.sync_shared_script(cx);
                        this.set_vars(list, window, cx);
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        if !silent {
                            this.ctx
                                .stores
                                .toast_error(&e.message, "Failed to load env vars", cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_shared_script(&mut self, cx: &mut Context<Self>) {
        let wanted = self
            .config_set
            .as_ref()
            .and_then(|c| c.shared_set_id.map(|id| (id, c.shared_set_name.clone())));
        match wanted {
            Some((id, name)) => {
                if self.shared_script.as_ref().map(|b| b.read(cx).set_id()) != Some(id) {
                    let stores = self.ctx.stores.clone();
                    self.shared_script =
                        Some(cx.new(|cx| ScriptRunButton::new(stores, true, id, name, cx)));
                }
            }
            None => self.shared_script = None,
        }
    }

    /// Replaces the list and brings the row entities in line with it: a row
    /// that stays keeps what was typed in it.
    fn set_vars(&mut self, vars: Vec<EnvVar>, window: &mut Window, cx: &mut Context<Self>) {
        self.vars = vars;
        let (own, shared) = model::split_shared(&self.vars);
        let own_ids: Vec<i64> = own.iter().map(|v| v.id).collect();
        self.rows.retain(|id, _| own_ids.contains(id));
        self.row_subs.retain(|id, _| own_ids.contains(id));
        for v in own {
            match self.rows.get(&v.id) {
                Some(row) => row.update(cx, |r, cx| r.set_item(v, window, cx)),
                None => {
                    let id = v.id;
                    let stores = self.ctx.stores.clone();
                    let row = cx.new(|cx| EnvVarRow::new(stores, v, window, cx));
                    let sub = cx.subscribe_in(&row, window, Self::on_row_event);
                    self.row_subs.insert(id, sub);
                    self.rows.insert(id, row);
                }
            }
        }
        let shared_ids: Vec<i64> = shared.iter().map(|v| v.id).collect();
        self.shared_rows.retain(|id, _| shared_ids.contains(id));
        for v in shared {
            match self.shared_rows.get(&v.id) {
                Some(row) => row.update(cx, |r, cx| r.set_item(v, window, cx)),
                None => {
                    let id = v.id;
                    let row = cx.new(|cx| SharedEnvVarRow::new(v, window, cx));
                    self.shared_rows.insert(id, row);
                }
            }
        }
        cx.notify();
    }

    fn on_row_event(
        &mut self,
        _: &Entity<EnvVarRow>,
        ev: &RowEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            RowEvent::Saved(updated) => {
                // The row already took it; the list needs the new order.
                model::upsert_var(&mut self.vars, updated.clone());
                cx.notify();
            }
            RowEvent::RequestDelete(item) => self.confirm_delete(item.clone(), window, cx),
        }
    }

    // ------------------------------------------------------------ actions

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = input_value(&self.key, cx);
        if key.trim().is_empty() {
            self.ctx.stores.toast_error("Key is required", "", cx);
            return;
        }
        if self.adding {
            return;
        }
        self.adding = true;
        cx.notify();
        let body = EnvVarCreateInput {
            key: key.trim().to_string(),
            value: Some(input_value(&self.value, cx)),
            private: Some(self.is_private),
            ..Default::default()
        };
        let (api, app_id) = (self.ctx.stores.api.clone(), self.ctx.app_id());
        cx.spawn_in(window, async move |this, cx| {
            let result = api.env_vars().create(app_id, &body).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.adding = false;
                match result {
                    Ok(created) => {
                        let mut vars = this.vars.clone();
                        model::upsert_var(&mut vars, created);
                        this.set_vars(vars, window, cx);
                        set_text(&this.key, "", window, cx);
                        set_text(&this.value, "", window, cx);
                        this.is_private = false;
                        set_secret(&this.value, false, window, cx);
                        this.ctx.stores.toast_success("Env var added", cx);
                    }
                    Err(e) => this.ctx.stores.toast_error(&e.message, "Failed to add", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_private(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.is_private = next;
        set_secret(&self.value, next, window, cx);
        cx.notify();
    }

    fn confirm_delete(&mut self, item: EnvVar, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let id = item.id;
        dialogs::confirm(
            window,
            cx,
            "Delete env var?",
            format!(
                "This permanently deletes “{}” from the active config set.",
                item.key
            ),
            "Delete",
            true,
            move |_, cx| {
                weak.update(cx, |p, cx| p.delete(id, cx)).ok();
            },
        );
    }

    fn delete(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(&id) {
            row.update(cx, |r, cx| {
                r.deleting = true;
                cx.notify();
            });
        }
        let api = self.ctx.stores.api.clone();
        cx.spawn(async move |this, cx| {
            let result = api.env_vars().delete(id).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        this.vars.retain(|v| v.id != id);
                        this.rows.remove(&id);
                        this.row_subs.remove(&id);
                        this.ctx.stores.toast_success("Env var deleted", cx);
                    }
                    Err(e) => {
                        if let Some(row) = this.rows.get(&id) {
                            row.update(cx, |r, cx| {
                                r.deleting = false;
                                cx.notify();
                            });
                        }
                        this.ctx
                            .stores
                            .toast_error(&e.message, "Failed to delete", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        self.importing = true;
        cx.notify();
        let (api, app_id) = (self.ctx.stores.api.clone(), self.ctx.app_id());
        cx.spawn_in(window, async move |this, cx| {
            let result = api.fs().import_env(cx, app_id).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.importing = false;
                match result {
                    Ok(res) => {
                        if !res.cancelled {
                            this.set_vars(res.vars.clone(), window, cx);
                            for (level, text) in model::import_messages(&res) {
                                match level {
                                    Level::Success => this.ctx.stores.toast_success(text, cx),
                                    Level::Info => this.ctx.stores.toast_info(text, cx),
                                    Level::Warning => this.ctx.stores.toast_warning(text, cx),
                                    Level::Error => this.ctx.stores.toast_error(&text, "", cx),
                                }
                            }
                        }
                    }
                    Err(e) => this
                        .ctx
                        .stores
                        .toast_error(&e.message, "Failed to import", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn link_shared(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(set), Some(workspace_id)) = (self.config_set.clone(), self.ctx.workspace_id)
        else {
            return;
        };
        let own_keys = model::split_shared(&self.vars)
            .0
            .iter()
            .map(|v| v.key.clone())
            .collect();
        let weak = cx.entity().downgrade();
        let handle = window.window_handle();
        let params = LinkSharedParams {
            workspace_id,
            config_set_id: set.id,
            config_set_name: set.name.clone(),
            current_set_id: set.shared_set_id,
            own_keys,
            on_linked: std::rc::Rc::new(move |cx| {
                let weak = weak.clone();
                let _ = cx.update_window(handle, move |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| this.load(true, window, cx));
                });
            }),
        };
        open_link_shared(&self.ctx.stores, params, window, cx);
    }

    fn open_unlink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(set) = self.config_set.clone() else {
            return;
        };
        let count = self.shared_rows.len();
        unlink_dialog::open(
            self.ctx.stores.clone(),
            set.id,
            count,
            set.shared_set_name.unwrap_or_default(),
            cx.entity().downgrade(),
            window,
            cx,
        );
    }

    /// Called by the unlink dialog once the daemon unlinked.
    pub(crate) fn after_unlink(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.load(true, window, cx);
        self.ctx.stores.toast_success(
            if keep {
                "Unlinked; the variables are now this app's own"
            } else {
                "Unlinked"
            },
            cx,
        );
    }
}

impl Render for EnvVarsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.loading {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading…")
                .into_any_element();
        }
        let muted = theme.muted_foreground;
        let query = input_value(&self.search, cx);
        let (own, shared) = model::split_shared(&self.vars);
        let filtered = model::filter_vars(&own, &query);
        let filtered_shared = model::filter_vars(&shared, &query);
        let linked = self
            .config_set
            .as_ref()
            .is_some_and(|c| c.shared_set_id.is_some());
        let weak = cx.entity().downgrade();

        let add_form = v_flex()
            .p_3()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_3()
                    .items_end()
                    .child(
                        div()
                            .flex_1()
                            .child(field("Key", Input::new(&self.key).disabled(self.adding))),
                    )
                    .child(
                        div().flex_1().child(field(
                            "Value",
                            secret_input(&self.value, self.is_private, self.adding, false),
                        )),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().child("Private"))
                            .child(
                                div().h(px(32.)).flex().items_center().child(
                                    Checkbox::new("env-private")
                                        .checked(self.is_private)
                                        .tooltip(
                                            "Private: masked here, and never shown to AI or agents",
                                        )
                                        .on_click(move |checked, window, cx| {
                                            let checked = *checked;
                                            weak.update(cx, |p, cx| {
                                                p.set_private(checked, window, cx)
                                            })
                                            .ok();
                                        }),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("env-add")
                                    .primary()
                                    .icon(IconName::Plus)
                                    .label(if self.adding { "Adding…" } else { "Add" })
                                    .disabled(self.adding)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("env-import")
                                    .outline()
                                    .icon(IconName::FileUp)
                                    .label(if self.importing {
                                        "Importing…"
                                    } else {
                                        "Import file"
                                    })
                                    .tooltip(
                                        "Import variables and create a template from a .env, .yaml or .yml file",
                                    )
                                    .disabled(self.importing)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.import(window, cx)
                                    })),
                            )
                            .when(!linked && self.config_set.is_some(), |d| {
                                d.child(
                                    Button::new("env-link")
                                        .outline()
                                        .icon(IconName::Link2)
                                        .label("Link shared variables")
                                        .tooltip("Take variables from the workspace's shared config")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.link_shared(window, cx)
                                        })),
                                )
                            }),
                    ),
            );

        let body = if self.vars.is_empty() {
            div()
                .border_1()
                .border_color(theme.border)
                .rounded(px(10.))
                .p_6()
                .child(empty_state(
                    Some(IconName::KeyRound),
                    "No environment variables",
                    Some("Add keys available to templates and run commands. Use Save on a row after editing."),
                    [],
                ))
                .into_any_element()
        } else {
            let mut col = v_flex().gap_4().child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div().flex_1().max_w(px(384.)).child(
                            Input::new(&self.search)
                                .prefix(Icon::new(IconName::Search))
                                .cleanable(true),
                        ),
                    )
                    .child(div().text_xs().text_color(muted).child(model::count_label(
                        filtered.len() + filtered_shared.len(),
                        self.vars.len(),
                    ))),
            );

            if linked && let Some(set) = &self.config_set {
                let mut list = v_flex().gap_2();
                if filtered_shared.is_empty() {
                    list = list.child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(model::no_match_text(shared.is_empty(), &query, "shared")),
                    );
                }
                for v in &filtered_shared {
                    if let Some(row) = self.shared_rows.get(&v.id) {
                        list = list.child(row.clone());
                    }
                }
                col = col.child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .items_center()
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .text_sm()
                                        .font_medium()
                                        .child("Shared from workspace")
                                        .child(div().text_color(muted).child("·"))
                                        .child(
                                            div()
                                                .font_family(theme.mono_font_family.clone())
                                                .child(SharedString::from(
                                                    set.shared_set_name.clone().unwrap_or_default(),
                                                )),
                                        ),
                                )
                                .child(div().flex_1())
                                .children(self.shared_script.clone())
                                .child(
                                    Button::new("env-change-set")
                                        .outline()
                                        .small()
                                        .icon(IconName::Link2)
                                        .label("Change set")
                                        .tooltip("Link another shared set")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.link_shared(window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("env-unlink")
                                        .outline()
                                        .small()
                                        .icon(IconName::Link2Off)
                                        .label("Unlink")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_unlink(window, cx)
                                        })),
                                ),
                        )
                        .child(list),
                );
            }

            let mut own_list = v_flex().gap_2();
            if filtered.is_empty() {
                own_list = own_list.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(model::no_match_text(own.is_empty(), &query, "own")),
                );
            }
            for v in &filtered {
                if let Some(row) = self.rows.get(&v.id) {
                    own_list = own_list.child(row.clone());
                }
            }
            col.child(
                v_flex()
                    .gap_2()
                    .when(linked, |d| {
                        d.child(div().text_sm().font_medium().child("App variables"))
                    })
                    .child(own_list),
            )
            .into_any_element()
        };

        v_flex()
            .gap_4()
            .children(self.provider.clone())
            .child(add_form)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
