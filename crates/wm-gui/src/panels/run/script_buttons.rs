//! The script actions of a config set (`script-run-buttons.tsx`): run the
//! dynamic environment script and save its output as variables. Each button
//! shows only while its set has a script; while running, the same button stops
//! it.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, RenderOnce,
    SharedString, Styled as _, Subscription, Window,
};

use crate::state::{AppStoreEvent, Stores};
use crate::ui::prelude::*;

/// The tooltip / label of a script button (`label` and `hint` in React).
pub fn script_label(shared: bool, set_name: Option<&str>) -> String {
    if shared {
        match set_name {
            Some(n) if !n.is_empty() => format!("Run linked script ({n})"),
            _ => "Run linked script".to_string(),
        }
    } else {
        "Run script".to_string()
    }
}

pub fn script_hint(shared: bool) -> &'static str {
    if shared {
        "Run the script of the linked shared config set and refresh its variables"
    } else {
        "Run this config set's script and refresh its variables"
    }
}

pub fn success_message(shared: bool) -> &'static str {
    if shared {
        "Linked script ran; variables refreshed"
    } else {
        "Script ran; variables refreshed"
    }
}

/// One script button. Renders nothing while the set has no script.
pub struct ScriptRunButton {
    stores: Stores,
    shared: bool,
    set_id: i64,
    set_name: Option<String>,
    /// Icon only (for cards) or icon with a label (for the variables panel).
    icon_only: bool,
    configured: bool,
    busy: bool,
    _subs: Vec<Subscription>,
}

impl ScriptRunButton {
    pub fn new(
        stores: Stores,
        shared: bool,
        set_id: i64,
        set_name: Option<String>,
        icon_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subs = vec![
            cx.subscribe(&stores.apps, |this, _, ev: &AppStoreEvent, cx| match ev {
                AppStoreEvent::AppDataChanged { entity }
                    if entity == "envVar" || entity == "configSet" =>
                {
                    this.load(cx)
                }
                AppStoreEvent::SharedChanged { .. } => this.load(cx),
                _ => {}
            }),
        ];
        let _ = window;
        let mut button = Self {
            stores,
            shared,
            set_id,
            set_name,
            icon_only,
            configured: false,
            busy: false,
            _subs: subs,
        };
        button.load(cx);
        button
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        let (shared, id) = (self.shared, self.set_id);
        cx.spawn(async move |this, cx| {
            let configured = api
                .env_provider()
                .get(shared, id)
                .await
                .map(|p| !p.command.trim().is_empty())
                .unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                this.configured = configured;
                cx.notify();
            });
        })
        .detach();
    }

    fn click(&mut self, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        if self.busy {
            cx.spawn(async move |this, cx| {
                if let Err(e) = api.env_provider().stop().await {
                    let _ = this.update(cx, |this, cx| {
                        this.stores.toast_error(&e.message, "Failed to stop", cx)
                    });
                }
            })
            .detach();
            return;
        }
        self.busy = true;
        cx.notify();
        let (shared, id) = (self.shared, self.set_id);
        cx.spawn(async move |this, cx| {
            let result = api.env_provider().run(shared, id).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(_) => this.stores.toast_success(success_message(shared), cx),
                    Err(e) => this.stores.toast_error(&e.message, "Script failed", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ScriptRunButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.configured {
            return gpui::div().into_any_element();
        }
        let label = script_label(self.shared, self.set_name.as_deref());
        let icon = if self.busy {
            IconName::Square
        } else if self.shared {
            IconName::CloudDownload
        } else {
            IconName::Zap
        };
        let id = SharedString::from(format!("script-{}-{}", self.shared, self.set_id));
        let b = Button::new(id)
            .outline()
            .small()
            .icon(icon)
            .tooltip(if self.busy {
                SharedString::from(if self.icon_only {
                    "Running… click to stop"
                } else {
                    "Stop the running script"
                })
            } else if self.icon_only {
                SharedString::from(label.clone())
            } else {
                SharedString::from(script_hint(self.shared))
            })
            .when(!self.icon_only, |b| {
                b.label(if self.busy {
                    "Stop script".to_string()
                } else {
                    label
                })
            })
            .on_click(cx.listener(|this, _, _, cx| this.click(cx)));
        b.into_any_element()
    }
}

/// The script actions of an app as an element for a header or a card. The
/// state lives in the window under a key per app and active config set, so the
/// caller can be rebuilt every frame and the buttons follow a set switch.
#[derive(IntoElement)]
pub struct AppScriptButtonsView {
    stores: Stores,
    app_id: i64,
}

impl AppScriptButtonsView {
    pub fn new(stores: Stores, app_id: i64) -> Self {
        Self { stores, app_id }
    }
}

impl RenderOnce for AppScriptButtonsView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (stores, app_id) = (self.stores, self.app_id);
        let set = stores
            .apps
            .read(cx)
            .find(app_id)
            .and_then(|a| a.active_config_set_id);
        match set {
            Some(set) => window
                .use_keyed_state(
                    SharedString::from(format!("app-scripts-{app_id}-{set}")),
                    cx,
                    move |window, cx| AppScriptButtons::new(stores, app_id, set, window, cx),
                )
                .into_any_element(),
            None => gpui::div().into_any_element(),
        }
    }
}

/// The script actions of an app's active config set: its own script and the
/// script of the shared set it links to, each shown only when configured.
pub struct AppScriptButtons {
    stores: Stores,
    app_id: i64,
    set_id: i64,
    own: Entity<ScriptRunButton>,
    linked: Option<(i64, Entity<ScriptRunButton>)>,
    _subs: Vec<Subscription>,
}

impl AppScriptButtons {
    pub fn new(
        stores: Stores,
        app_id: i64,
        active_config_set_id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let own = cx.new(|cx| {
            ScriptRunButton::new(
                stores.clone(),
                false,
                active_config_set_id,
                None,
                true,
                window,
                cx,
            )
        });
        let subs = vec![cx.subscribe_in(
            &stores.apps,
            window,
            |this, _, ev: &AppStoreEvent, window, cx| match ev {
                AppStoreEvent::AppDataChanged { entity } if entity == "configSet" => {
                    this.load(window, cx)
                }
                AppStoreEvent::SharedChanged { .. } => this.load(window, cx),
                _ => {}
            },
        )];
        let mut buttons = Self {
            stores,
            app_id,
            set_id: active_config_set_id,
            own,
            linked: None,
            _subs: subs,
        };
        buttons.load(window, cx);
        buttons
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        let (app_id, set_id) = (self.app_id, self.set_id);
        cx.spawn_in(window, async move |this, cx| {
            let sets = api.config_sets().list(app_id).await;
            let linked = sets.ok().and_then(|sets| {
                sets.into_iter()
                    .find(|s| s.id == set_id)
                    .and_then(|s| s.shared_set_id.map(|id| (id, s.shared_set_name)))
            });
            let _ = this.update_in(cx, |this, window, cx| {
                match linked {
                    Some((id, name)) => {
                        if this.linked.as_ref().map(|(i, _)| *i) != Some(id) {
                            let stores = this.stores.clone();
                            let button = cx.new(|cx| {
                                ScriptRunButton::new(stores, true, id, name, true, window, cx)
                            });
                            this.linked = Some((id, button));
                        }
                    }
                    None => this.linked = None,
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for AppScriptButtons {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_1()
            .items_center()
            .child(self.own.clone())
            .when_some(self.linked.as_ref(), |d, (_, b)| d.child(b.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_follow_the_kind_of_script() {
        assert_eq!(script_label(false, None), "Run script");
        assert_eq!(script_label(true, None), "Run linked script");
        assert_eq!(script_label(true, Some("")), "Run linked script");
        assert_eq!(script_label(true, Some("Prod")), "Run linked script (Prod)");
        assert!(script_hint(true).contains("linked shared"));
        assert!(script_hint(false).contains("this config set"));
        assert_eq!(success_message(false), "Script ran; variables refreshed");
        assert_eq!(
            success_message(true),
            "Linked script ran; variables refreshed"
        );
    }
}
