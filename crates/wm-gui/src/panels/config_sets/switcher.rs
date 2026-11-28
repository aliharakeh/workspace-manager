//! The config set switcher under the app's name (`config-set-switcher.tsx`).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    Window, div,
};
use wm_api::types::ConfigSet;

use super::PanelCtx;
use super::{compare, set_dialogs};
use crate::state::{AppStoreEvent, Stores};
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem};

/// What the strip says about a run that uses another set than the active one.
pub fn running_note(sets: &[ConfigSet], running_id: i64, active_id: Option<i64>) -> String {
    let name = sets
        .iter()
        .find(|s| s.id == running_id)
        .map(|s| s.name.clone())
        .unwrap_or_else(|| format!("config set {running_id}"));
    let tail = if Some(running_id) != active_id {
        " The active set applies to the next start or reload."
    } else {
        ""
    };
    format!("Running with {name}.{tail}")
}

/// The set shown as active: the app's active one, else the first.
pub fn active_set(sets: &[ConfigSet], active_id: Option<i64>) -> Option<&ConfigSet> {
    sets.iter()
        .find(|s| Some(s.id) == active_id)
        .or_else(|| sets.first())
}

pub struct ConfigSetSwitcher {
    stores: Stores,
    app_id: i64,
    sets: Vec<ConfigSet>,
    loading: bool,
    _subs: Vec<Subscription>,
}

impl ConfigSetSwitcher {
    pub fn new(ctx: &PanelCtx, cx: &mut Context<Self>) -> Self {
        let stores = ctx.stores.clone();
        let subs = vec![
            cx.observe(&stores.apps, |_, _, cx| cx.notify()),
            cx.observe(&stores.runner, |_, _, cx| cx.notify()),
            cx.subscribe(&stores.apps, |this, _, ev: &AppStoreEvent, cx| {
                if let AppStoreEvent::AppDataChanged { entity } = ev
                    && (entity == "configSet" || entity == "app")
                {
                    this.reload(cx);
                }
            }),
        ];
        let mut this = Self {
            stores,
            app_id: ctx.app_id(),
            sets: vec![],
            loading: true,
            _subs: subs,
        };
        this.reload(cx);
        this
    }

    /// Fetches the app's config sets (`load`).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        let app_id = self.app_id;
        cx.spawn(async move |this, cx| {
            let result = api.config_sets().list(app_id).await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(sets) => this.sets = sets,
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to load config sets", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn active_id(&self, cx: &gpui::App) -> Option<i64> {
        self.stores
            .apps
            .read(cx)
            .find(self.app_id)
            .and_then(|a| a.active_config_set_id)
    }

    fn activate(&mut self, id: i64, cx: &mut Context<Self>) {
        activate_set(&self.stores, id, cx);
    }

    fn open_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = active_set(&self.sets, self.active_id(cx)).cloned();
        set_dialogs::open_create(
            &self.stores,
            cx.weak_entity(),
            self.app_id,
            self.sets.clone(),
            active,
            window,
            cx,
        );
    }

    fn open_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(set) = active_set(&self.sets, self.active_id(cx)).cloned() {
            set_dialogs::open_rename(&self.stores, cx.weak_entity(), self.app_id, set, window, cx);
        }
    }

    fn open_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(set) = active_set(&self.sets, self.active_id(cx)).cloned() {
            set_dialogs::open_copy_into(
                &self.stores,
                cx.weak_entity(),
                set,
                self.sets.clone(),
                window,
                cx,
            );
        }
    }

    fn open_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(set) = active_set(&self.sets, self.active_id(cx)).cloned() {
            compare::open(&self.stores, self.sets.clone(), set, window, cx);
        }
    }

    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(set) = active_set(&self.sets, self.active_id(cx)).cloned() else {
            return;
        };
        let stores = self.stores.clone();
        let app_id = self.app_id;
        let this = cx.weak_entity();
        dialogs::confirm(
            window,
            cx,
            "Delete config set?",
            format!(
                "This permanently deletes “{}” and all of its env vars, templates, and run configurations.",
                set.name
            ),
            "Delete",
            true,
            move |_, cx| {
                let stores = stores.clone();
                let this = this.clone();
                cx.spawn(async move |cx| {
                    let result = match stores.api.config_sets().delete(set.id).await {
                        Ok(_) => stores.api.apps().get(app_id).await,
                        Err(e) => Err(e),
                    };
                    cx.update(|cx| match result {
                        Ok(app) => {
                            stores.apps.update(cx, |a, cx| a.upsert(app, cx));
                            let _ = this.update(cx, |s, cx| s.reload(cx));
                            stores.toast_success("Config set deleted", cx);
                        }
                        Err(e) => stores.toast_error(&e.message, "Failed to delete", cx),
                    });
                })
                .detach();
            },
        );
    }
}

/// Activates a set and updates the app row (`activate`). Shared with the
/// workspace page's picker.
pub fn activate_set(stores: &Stores, id: i64, cx: &mut gpui::App) {
    let stores = stores.clone();
    cx.spawn(async move |cx| {
        let result = stores.api.config_sets().activate(id).await;
        cx.update(|cx| match result {
            Ok(r) => {
                stores.apps.update(cx, |a, cx| a.upsert(r.app, cx));
                stores.toast_success("Config set activated", cx);
            }
            Err(e) => stores.toast_error(&e.message, "Failed to activate", cx),
        });
    })
    .detach();
}

impl Render for ConfigSetSwitcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active_id = self.active_id(cx);
        let active = active_set(&self.sets, active_id).cloned();
        if self.loading && active.is_none() {
            return div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Loading config sets…")
                .into_any_element();
        }
        let running = self
            .stores
            .runner
            .read(cx)
            .status_of(self.app_id)
            .filter(|s| s.running && s.config_set_id != 0)
            .map(|s| s.config_set_id);

        let this = cx.entity();
        let sets = self.sets.clone();
        let many = sets.len() >= 2;
        let can_delete = sets.len() > 1;
        let has_active = active.is_some();
        let label = active
            .as_ref()
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "—".into());
        let shared_name = active.as_ref().and_then(|a| {
            a.shared_set_id
                .map(|_| a.shared_set_name.clone().unwrap_or_default())
        });
        let current_id = active_id;

        let trigger = Button::new("config-set-menu")
            .small()
            .outline()
            .label(SharedString::from(label))
            .when(shared_name.is_some(), |b| b.icon(IconName::Link2))
            .when_some(shared_name.clone(), |b, n| {
                b.tooltip(format!("Shares variables from {n}"))
            })
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.label("Switch set");
                for set in &sets {
                    let this = this.clone();
                    let id = set.id;
                    let mut item = PopupMenuItem::new(set.name.clone())
                        .checked(Some(id) == current_id)
                        .on_click(move |_, _, cx| this.update(cx, |t, cx| t.activate(id, cx)));
                    if set.shared_set_id.is_some() {
                        item = item.icon(IconName::Link2);
                    }
                    menu = menu.item(item);
                }
                let (t1, t2, t3, t4, t5) = (
                    this.clone(),
                    this.clone(),
                    this.clone(),
                    this.clone(),
                    this.clone(),
                );
                menu.separator()
                    .item(
                        PopupMenuItem::new("New set…")
                            .icon(IconName::Plus)
                            .on_click(move |_, window, cx| {
                                t1.update(cx, |t, cx| t.open_create(window, cx))
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Rename…")
                            .icon(IconName::Pencil)
                            .disabled(!has_active)
                            .on_click(move |_, window, cx| {
                                t2.update(cx, |t, cx| t.open_rename(window, cx))
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Copy into current…")
                            .icon(IconName::Copy)
                            .disabled(!has_active || !many)
                            .on_click(move |_, window, cx| {
                                t3.update(cx, |t, cx| t.open_copy(window, cx))
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Compare with…")
                            .icon(IconName::GitCompare)
                            .disabled(!has_active || !many)
                            .on_click(move |_, window, cx| {
                                t4.update(cx, |t, cx| t.open_compare(window, cx))
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Delete current")
                            .icon(IconName::Trash)
                            .disabled(!has_active || !can_delete)
                            .on_click(move |_, window, cx| {
                                t5.update(cx, |t, cx| t.confirm_delete(window, cx))
                            }),
                    )
            });

        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Config set"),
                    )
                    .child(trigger),
            )
            .when_some(running, |d, id| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(running_note(&self.sets, id, active_id)),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(id: i64, name: &str) -> ConfigSet {
        ConfigSet {
            id,
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn active_set_falls_back_to_the_first() {
        let sets = vec![set(1, "default"), set(2, "staging")];
        assert_eq!(active_set(&sets, Some(2)).unwrap().name, "staging");
        assert_eq!(active_set(&sets, Some(9)).unwrap().name, "default");
        assert_eq!(active_set(&sets, None).unwrap().name, "default");
        assert!(active_set(&[], Some(1)).is_none());
    }

    #[test]
    fn running_note_mentions_a_different_active_set() {
        let sets = vec![set(1, "default"), set(2, "staging")];
        assert_eq!(running_note(&sets, 1, Some(1)), "Running with default.");
        assert_eq!(
            running_note(&sets, 1, Some(2)),
            "Running with default. The active set applies to the next start or reload."
        );
        assert_eq!(
            running_note(&sets, 7, Some(7)),
            "Running with config set 7."
        );
    }
}
