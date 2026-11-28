//! The compact activate-only picker of the workspace page's app rows
//! (`config-set-picker.tsx`).

use gpui::{App, Context, IntoElement, Render, RenderOnce, SharedString, Subscription, Window};
use wm_api::types::ConfigSet;

use crate::state::{AppStoreEvent, Stores};
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem};

/// The name shown on the button: the app's own copy first, else the list's.
pub fn picker_label(
    active_name: Option<&str>,
    sets: &[ConfigSet],
    active_id: Option<i64>,
) -> String {
    active_name
        .map(str::to_string)
        .or_else(|| {
            sets.iter()
                .find(|s| Some(s.id) == active_id)
                .map(|s| s.name.clone())
        })
        .unwrap_or_else(|| "—".into())
}

/// The picker as an element for a card: its state lives in the window under a
/// key per app, so the card can be rebuilt every frame.
#[derive(IntoElement)]
pub struct ConfigSetPickerView {
    stores: Stores,
    app_id: i64,
}

impl ConfigSetPickerView {
    pub fn new(stores: Stores, app_id: i64) -> Self {
        Self { stores, app_id }
    }
}

impl RenderOnce for ConfigSetPickerView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (stores, app_id) = (self.stores, self.app_id);
        window.use_keyed_state(
            SharedString::from(format!("config-set-picker-{app_id}")),
            cx,
            move |_, cx| ConfigSetPicker::new(stores, app_id, cx),
        )
    }
}

pub struct ConfigSetPicker {
    stores: Stores,
    app_id: i64,
    sets: Vec<ConfigSet>,
    loading: bool,
    /// The active set the list was loaded for (reload when it changes).
    loaded_for: Option<Option<i64>>,
    _subs: Vec<Subscription>,
}

impl ConfigSetPicker {
    pub fn new(stores: Stores, app_id: i64, cx: &mut Context<Self>) -> Self {
        let subs = vec![
            cx.observe(&stores.apps, |_, _, cx| cx.notify()),
            cx.subscribe(&stores.apps, |this, _, ev: &AppStoreEvent, cx| {
                if let AppStoreEvent::AppDataChanged { entity } = ev
                    && entity == "configSet"
                {
                    this.reload(cx);
                }
            }),
        ];
        Self {
            stores,
            app_id,
            sets: vec![],
            loading: true,
            loaded_for: None,
            _subs: subs,
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let api = self.stores.api.clone();
        let app_id = self.app_id;
        cx.spawn(async move |this, cx| {
            let r = api.config_sets().list(app_id).await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match r {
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
}

impl Render for ConfigSetPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app = self.stores.apps.read(cx).find(self.app_id);
        let active_id = app.as_ref().and_then(|a| a.active_config_set_id);
        if self.loaded_for != Some(active_id) {
            self.loaded_for = Some(active_id);
            self.reload(cx);
        }
        let label = picker_label(
            app.as_ref()
                .and_then(|a| a.active_config_set_name.as_deref()),
            &self.sets,
            active_id,
        );
        let sets = self.sets.clone();
        let stores = self.stores.clone();
        Button::new(SharedString::from(format!("cs-picker-{}", self.app_id)))
            .xsmall()
            .outline()
            .label(SharedString::from(label))
            .dropdown_caret(true)
            .disabled(self.loading)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.label("Config set");
                for set in &sets {
                    let stores = stores.clone();
                    let id = set.id;
                    let mut item = PopupMenuItem::new(set.name.clone())
                        .checked(Some(id) == active_id)
                        .on_click(move |_, _, cx| activate_picker(&stores, id, cx));
                    if set.shared_set_id.is_some() {
                        item = item.icon(IconName::Link2);
                    }
                    menu = menu.item(item);
                }
                menu
            })
    }
}

/// The picker activates silently (no toast), as in React.
fn activate_picker(stores: &Stores, id: i64, cx: &mut gpui::App) {
    let stores = stores.clone();
    cx.spawn(
        async move |cx| match stores.api.config_sets().activate(id).await {
            Ok(r) => cx.update(|cx| stores.apps.update(cx, |a, cx| a.upsert(r.app, cx))),
            Err(e) => cx.update(|cx| stores.toast_error(&e.message, "Failed to activate", cx)),
        },
    )
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_prefers_the_apps_name() {
        let sets = vec![ConfigSet {
            id: 2,
            name: "staging".into(),
            ..Default::default()
        }];
        assert_eq!(picker_label(Some("dev"), &sets, Some(2)), "dev");
        assert_eq!(picker_label(None, &sets, Some(2)), "staging");
        assert_eq!(picker_label(None, &sets, Some(9)), "—");
    }
}
