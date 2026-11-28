//! Settings tab: which runner events raise OS notifications
//! (`notifications-panel.tsx`). The keys are the `NOTIFY_*` constants of
//! `crate::state`, which match the daemon's notifier.

use gpui::{
    AnyView, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};

use super::{PanelCtx, PanelDef, Placement, SettingsTab};
use crate::state::{
    NOTIFY_ENABLED_KEY, NOTIFY_IDLE_SECONDS_KEY, NOTIFY_ON_ERROR_KEY, NOTIFY_ON_FINISHED_KEY,
    NOTIFY_ON_IDLE_KEY, NOTIFY_ON_READY_KEY, SettingsChanged,
};
use crate::ui::prelude::*;

pub static PANEL: PanelDef = PanelDef {
    id: "notifications",
    title: "Notifications",
    icon: IconName::BellRing,
    placement: Placement::Settings(SettingsTab::Notifications),
    build,
};

fn build(ctx: &PanelCtx, window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| NotificationsPanel::new(ctx, window, cx)).into()
}

/// One checkbox row of the event list.
pub struct EventRow {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
}

pub const EVENT_ROWS: [EventRow; 4] = [
    EventRow {
        key: NOTIFY_ON_READY_KEY,
        label: "App is ready",
        description: "A ready-URL pattern matched the logs.",
    },
    EventRow {
        key: NOTIFY_ON_IDLE_KEY,
        label: "App is running (no URL detected)",
        description: "Output went quiet without a ready URL.",
    },
    EventRow {
        key: NOTIFY_ON_FINISHED_KEY,
        label: "App finished",
        description: "All run commands exited successfully.",
    },
    EventRow {
        key: NOTIFY_ON_ERROR_KEY,
        label: "App failed",
        description: "A command failed to start or exited non-zero.",
    },
];

/// The longest idle delay the field accepts.
pub const MAX_IDLE_SECONDS: i64 = 600;

/// What the idle-delay field saves: the text rounded to a whole number of
/// seconds, at least 1 and at most [`MAX_IDLE_SECONDS`]; `None` when it is not
/// a number or below 1 (the field then goes back to the stored value).
pub fn parse_idle_seconds(text: &str) -> Option<i64> {
    let n: f64 = text.trim().parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    let n = n.round();
    if n < 1.0 {
        return None;
    }
    Some((n as i64).min(MAX_IDLE_SECONDS))
}

pub struct NotificationsPanel {
    ctx: PanelCtx,
    idle: Entity<InputState>,
    /// The stored value the field was last set from.
    synced: String,
    _subs: Vec<Subscription>,
}

impl NotificationsPanel {
    pub fn new(ctx: PanelCtx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let stores = ctx.stores.clone();
        let stored = stores
            .settings
            .read(cx)
            .get_or(NOTIFY_IDLE_SECONDS_KEY, "15")
            .to_string();
        let idle = text_input(window, cx, "15", &stored);
        let subs = vec![
            cx.subscribe_in(
                &idle,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Blur | InputEvent::PressEnter { .. } => this.commit(window, cx),
                    _ => {}
                },
            ),
            // The stored value changed (saved, rolled back, or set elsewhere).
            cx.subscribe_in(
                &stores.settings,
                window,
                |this, _, _: &SettingsChanged, window, cx| this.sync(window, cx),
            ),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            ctx,
            idle,
            synced: stored,
            _subs: subs,
        }
    }

    fn stored_idle(&self, cx: &App) -> String {
        self.ctx
            .stores
            .settings
            .read(cx)
            .get_or(NOTIFY_IDLE_SECONDS_KEY, "15")
            .to_string()
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stored = self.stored_idle(cx);
        if stored != self.synced {
            self.synced = stored.clone();
            self.idle
                .update(cx, |i, cx| i.set_value(stored, window, cx));
        }
    }

    /// Saves the idle delay, or restores the stored one when the text is not
    /// a valid number of seconds.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = input_value(&self.idle, cx);
        let stored = self.stored_idle(cx);
        match parse_idle_seconds(&text) {
            Some(n) => {
                let value = n.to_string();
                if value != text {
                    self.idle
                        .update(cx, |i, cx| i.set_value(value.clone(), window, cx));
                }
                if value != stored {
                    self.synced = value.clone();
                    self.ctx
                        .stores
                        .settings
                        .update(cx, |s, cx| s.set(NOTIFY_IDLE_SECONDS_KEY, &value, cx));
                }
            }
            None => self
                .idle
                .update(cx, |i, cx| i.set_value(stored, window, cx)),
        }
    }

    fn toggle(&self, key: &'static str, on: bool, cx: &mut App) {
        self.ctx
            .stores
            .settings
            .update(cx, |s, cx| s.set(key, if on { "1" } else { "0" }, cx));
    }

    fn check_row(
        &self,
        key: &'static str,
        label: &'static str,
        description: Option<&'static str>,
        enabled: bool,
        icon: Option<IconName>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let on = self.ctx.stores.settings.read(cx).is_on(key);
        let me = cx.entity().downgrade();
        let me2 = me.clone();
        h_flex()
            .id(SharedString::from(format!("row-{key}")))
            .gap_3()
            .px_3()
            .py_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Checkbox::new(SharedString::from(key))
                    .checked(on)
                    .disabled(!enabled)
                    .on_click(move |checked: &bool, _, cx| {
                        let checked = *checked;
                        me.update(cx, |this, cx| this.toggle(key, checked, cx)).ok();
                    }),
            )
            .child(
                v_flex()
                    .id(SharedString::from(format!("label-{key}")))
                    .flex_1()
                    .min_w_0()
                    .when(enabled, |d| d.cursor_pointer())
                    .on_click(move |_, _, cx| {
                        if enabled {
                            me2.update(cx, |this, cx| {
                                let now = this.ctx.stores.settings.read(cx).is_on(key);
                                this.toggle(key, !now, cx)
                            })
                            .ok();
                        }
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_sm()
                            .font_medium()
                            .when(!enabled, |d| d.text_color(theme.muted_foreground))
                            .when_some(icon, |d, i| {
                                d.child(
                                    Icon::new(i)
                                        .size(px(16.))
                                        .text_color(theme.muted_foreground),
                                )
                            })
                            .child(label),
                    )
                    .when_some(description, |d, text| {
                        d.child(
                            div()
                                .mt_0p5()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(text),
                        )
                    }),
            )
    }
}

use gpui::prelude::FluentBuilder as _;

impl Render for NotificationsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let enabled = self.ctx.stores.settings.read(cx).is_on(NOTIFY_ENABLED_KEY);

        let mut list = v_flex()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(self.check_row(
                NOTIFY_ENABLED_KEY,
                "Enable notifications",
                None,
                true,
                Some(IconName::BellRing),
                cx,
            ));
        for row in &EVENT_ROWS {
            list = list.child(self.check_row(
                row.key,
                row.label,
                Some(row.description),
                enabled,
                None,
                cx,
            ));
        }
        list = list.child(
            h_flex()
                .gap_3()
                .px_3()
                .py_3()
                .items_center()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().font_medium().child("Idle delay (seconds)"))
                        .child(
                            div()
                                .mt_0p5()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(
                                    "Assume the app is running after this long without new log output.",
                                ),
                        ),
                )
                .child(
                    div()
                        .w(px(96.))
                        .child(Input::new(&self.idle).disabled(!enabled)),
                ),
        );

        v_flex()
            .flex_1()
            .min_h_0()
            .gap_4()
            .child(div().text_sm().font_medium().child("System notifications"))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_seconds_are_rounded_and_clamped() {
        assert_eq!(parse_idle_seconds("15"), Some(15));
        assert_eq!(parse_idle_seconds(" 20 "), Some(20));
        assert_eq!(parse_idle_seconds("12.5"), Some(13));
        assert_eq!(parse_idle_seconds("12.4"), Some(12));
        assert_eq!(parse_idle_seconds("1"), Some(1));
        assert_eq!(parse_idle_seconds("0.6"), Some(1));
        assert_eq!(parse_idle_seconds("601"), Some(600));
        assert_eq!(parse_idle_seconds("99999"), Some(600));
    }

    #[test]
    fn idle_seconds_reject_non_numbers_and_small_values() {
        for bad in ["", "abc", "0", "-5", "0.4", "NaN", "inf"] {
            assert_eq!(parse_idle_seconds(bad), None, "{bad:?}");
        }
    }

    type Calls = std::sync::Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>;

    fn ctx(cx: &mut gpui::TestAppContext) -> (PanelCtx, Calls, tempfile::TempDir) {
        let calls: Calls = Default::default();
        let c = calls.clone();
        let link = crate::Link::fake(move |m, p| {
            c.lock().unwrap().push((m.to_string(), p));
            Ok(serde_json::json!({}))
        });
        let dir = tempfile::tempdir().unwrap();
        let local = crate::local::LocalStore::load(dir.path());
        let stores = cx.update(|cx| {
            gpui_component::init(cx);
            crate::state::Stores::new(link, local, cx)
        });
        let ctx = PanelCtx {
            stores,
            workspace_id: None,
            app_id: None,
        };
        (ctx, calls, dir)
    }

    fn saved(calls: &Calls) -> Vec<(String, String)> {
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == "settings.set")
            .map(|(_, p)| {
                (
                    p["key"].as_str().unwrap().to_string(),
                    p["value"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    #[gpui::test]
    async fn idle_delay_is_clamped_and_bad_text_is_restored(cx: &mut gpui::TestAppContext) {
        let (ctx, calls, _dir) = ctx(cx);
        let stores = ctx.stores.clone();
        let (panel, vcx) =
            cx.add_window_view(|window, cx| NotificationsPanel::new(ctx, window, cx));
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.idle.update(cx, |i, cx| i.set_value("900", window, cx));
                p.commit(window, cx);
            });
        });
        vcx.run_until_parked();
        assert_eq!(
            saved(&calls),
            [("notifications.idle_seconds".to_string(), "600".to_string())]
        );
        vcx.update(|window, cx| {
            assert_eq!(panel.read(cx).idle.read(cx).value().to_string(), "600");
            panel.update(cx, |p, cx| {
                p.idle.update(cx, |i, cx| i.set_value("nope", window, cx));
                p.commit(window, cx);
            });
            assert_eq!(panel.read(cx).idle.read(cx).value().to_string(), "600");
            assert_eq!(
                stores.settings.read(cx).get(NOTIFY_IDLE_SECONDS_KEY),
                Some("600")
            );
        });
        assert_eq!(saved(&calls).len(), 1, "a rejected value saves nothing");
    }

    #[gpui::test]
    async fn toggling_saves_one_and_zero(cx: &mut gpui::TestAppContext) {
        let (ctx, calls, _dir) = ctx(cx);
        let stores = ctx.stores.clone();
        let (panel, vcx) =
            cx.add_window_view(|window, cx| NotificationsPanel::new(ctx, window, cx));
        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| p.toggle(NOTIFY_ON_READY_KEY, false, cx));
            assert!(!stores.settings.read(cx).is_on(NOTIFY_ON_READY_KEY));
            panel.update(cx, |p, cx| p.toggle(NOTIFY_ON_READY_KEY, true, cx));
        });
        vcx.run_until_parked();
        assert_eq!(
            saved(&calls),
            [
                ("notifications.on_ready".to_string(), "0".to_string()),
                ("notifications.on_ready".to_string(), "1".to_string())
            ]
        );
    }

    #[test]
    fn rows_use_the_daemon_keys() {
        let keys: Vec<_> = EVENT_ROWS.iter().map(|r| r.key).collect();
        assert_eq!(
            keys,
            [
                "notifications.on_ready",
                "notifications.on_idle",
                "notifications.on_finished",
                "notifications.on_error"
            ]
        );
        assert_eq!(NOTIFY_ENABLED_KEY, "notifications.enabled");
        assert_eq!(NOTIFY_IDLE_SECONDS_KEY, "notifications.idle_seconds");
    }
}
