//! Settings tab: rebinding of the search and theme shortcuts
//! (`keyboard-shortcuts-panel.tsx`).
//!
//! Recording works like the web app: clicking a shortcut starts listening, the
//! next key combination with a modifier is saved, Esc cancels. While
//! recording, an application-wide keystroke interceptor swallows every key so
//! the combination being recorded does not also run its action.

use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, Keystroke, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};

use super::{PanelCtx, PanelDef, Placement, SettingsTab};
use crate::shortcuts::{
    SEARCH_SHORTCUT_KEY, THEME_SHORTCUT_KEY, default_shortcut, format_shortcut, is_valid_shortcut,
    keystroke_to_shortcut, shortcut_parts,
};
use crate::ui::prelude::*;

pub static PANEL: PanelDef = PanelDef {
    id: "shortcuts",
    title: "Keyboard shortcuts",
    icon: IconName::Keyboard,
    placement: Placement::Settings(SettingsTab::Shortcuts),
    build,
};

fn build(ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| ShortcutsPanel::new(ctx, cx)).into()
}

/// A rebindable shortcut.
pub struct Definition {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
}

pub const DEFINITIONS: [Definition; 2] = [
    Definition {
        key: SEARCH_SHORTCUT_KEY,
        label: "Search workspaces and apps",
        description: "Open the global search palette.",
    },
    Definition {
        key: THEME_SHORTCUT_KEY,
        label: "Toggle light/dark theme",
        description: "Switch between the light and dark theme.",
    },
];

/// What a keystroke does to a recording in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// Esc: stop recording, keep the shortcut.
    Cancel,
    /// A valid combination to save.
    Save(String),
    /// A bare modifier or a combination without a modifier: keep listening.
    Ignore,
}

/// Interprets a keystroke while recording (the handler of `ShortcutRecorder`).
pub fn interpret(k: &Keystroke) -> Recorded {
    if k.key == "escape" {
        return Recorded::Cancel;
    }
    match keystroke_to_shortcut(k) {
        Some(combo) if is_valid_shortcut(&combo) => Recorded::Save(combo),
        _ => Recorded::Ignore,
    }
}

pub struct ShortcutsPanel {
    ctx: PanelCtx,
    /// The setting key being recorded.
    recording: Option<&'static str>,
    /// The interceptor that lives while recording.
    interceptor: Option<Subscription>,
    _subs: Vec<Subscription>,
}

impl ShortcutsPanel {
    pub fn new(ctx: PanelCtx, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&ctx.stores.settings, |_, _, cx| cx.notify());
        Self {
            ctx,
            recording: None,
            interceptor: None,
            _subs: vec![sub],
        }
    }

    /// Whether `key` is being recorded.
    pub fn is_recording(&self, key: &str) -> bool {
        self.recording == Some(key)
    }

    pub fn start_recording(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.stop_recording(cx);
        self.recording = Some(key);
        let me = cx.entity().downgrade();
        self.interceptor = Some(cx.intercept_keystrokes(move |event, _, cx| {
            // Nothing else may see the key while recording.
            cx.stop_propagation();
            let outcome = interpret(&event.keystroke);
            me.update(cx, |this, cx| this.handle(outcome, cx)).ok();
        }));
        cx.notify();
    }

    pub fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.recording = None;
        self.interceptor = None;
        cx.notify();
    }

    fn handle(&mut self, outcome: Recorded, cx: &mut Context<Self>) {
        let Some(key) = self.recording else { return };
        match outcome {
            Recorded::Ignore => {}
            Recorded::Cancel => self.stop_recording(cx),
            Recorded::Save(combo) => {
                self.ctx
                    .stores
                    .settings
                    .update(cx, |s, cx| s.set(key, &combo, cx));
                self.stop_recording(cx);
            }
        }
    }

    fn row(&mut self, def: &'static Definition, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let default = default_shortcut(def.key).unwrap_or("");
        let value = self
            .ctx
            .stores
            .settings
            .read(cx)
            .get(def.key)
            .map(str::to_string);
        let is_default = value.as_deref() == Some(default);
        let recording = self.is_recording(def.key);
        let key = def.key;

        let current = value.clone().unwrap_or_default();
        let recorder = if recording {
            Button::new(SharedString::from(format!("rec-{key}")))
                .small()
                .label("Press keys…")
                .tooltip("Click to cancel, or press Esc")
                .on_click(cx.listener(|this, _, _, cx| this.stop_recording(cx)))
        } else {
            // Nothing stored that parses: show the default.
            let parts = match shortcut_parts(&current) {
                p if p.is_empty() => shortcut_parts(default),
                p => p,
            };
            Button::new(SharedString::from(format!("rec-{key}")))
                .small()
                .outline()
                .child(kbd_row(parts))
                .tooltip(format!(
                    "Click to rebind (current: {})",
                    format_shortcut(&current)
                ))
                .on_click(cx.listener(move |this, _, _, cx| this.start_recording(key, cx)))
        };

        h_flex()
            .gap_4()
            .px_3()
            .py_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_sm()
                            .font_medium()
                            .child(
                                Icon::new(IconName::Keyboard)
                                    .size(px(16.))
                                    .text_color(theme.muted_foreground),
                            )
                            .child(def.label),
                    )
                    .child(
                        div()
                            .mt_0p5()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(def.description),
                    ),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .when(!is_default, |d| {
                        d.child(
                            Button::new(SharedString::from(format!("reset-{key}")))
                                .ghost()
                                .xsmall()
                                .icon(IconName::RotateCcw)
                                .tooltip("Reset to default")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ctx
                                        .stores
                                        .settings
                                        .update(cx, |s, cx| s.reset(key, cx));
                                })),
                        )
                    })
                    .child(recorder),
            )
    }
}

use gpui::prelude::FluentBuilder as _;

impl Render for ShortcutsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut list = v_flex()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .overflow_hidden();
        for def in &DEFINITIONS {
            list = list.child(self.row(def, cx));
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_4()
            .child(div().text_sm().font_medium().child("Keyboard shortcuts"))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &str) -> Keystroke {
        Keystroke::parse(Box::leak(s.to_string().into_boxed_str())).unwrap()
    }

    #[test]
    fn escape_cancels() {
        assert_eq!(interpret(&ks("escape")), Recorded::Cancel);
    }

    #[test]
    fn a_modified_key_is_saved() {
        assert_eq!(
            interpret(&ks("ctrl-shift-k")),
            Recorded::Save("ctrl+shift+k".into())
        );
        assert_eq!(
            interpret(&ks("alt-up")),
            Recorded::Save("alt+arrowup".into())
        );
    }

    #[test]
    fn bare_keys_and_modifiers_keep_listening() {
        assert_eq!(interpret(&ks("k")), Recorded::Ignore);
        assert_eq!(interpret(&ks("shift")), Recorded::Ignore);
        assert_eq!(interpret(&ks("enter")), Recorded::Ignore);
    }

    #[gpui::test]
    async fn recording_saves_a_valid_combo_and_reset_restores_the_default(
        cx: &mut gpui::TestAppContext,
    ) {
        let calls: std::sync::Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>> =
            Default::default();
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
            stores: stores.clone(),
            workspace_id: None,
            app_id: None,
        };
        let (panel, vcx) = cx.add_window_view(|_, cx| ShortcutsPanel::new(ctx, cx));
        let value = |cx: &App| {
            stores
                .settings
                .read(cx)
                .get(SEARCH_SHORTCUT_KEY)
                .map(str::to_string)
        };
        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                p.start_recording(SEARCH_SHORTCUT_KEY, cx);
                assert!(p.is_recording(SEARCH_SHORTCUT_KEY));
                // A bare key keeps listening.
                p.handle(interpret(&ks("k")), cx);
                assert!(p.is_recording(SEARCH_SHORTCUT_KEY));
                p.handle(interpret(&ks("ctrl-shift-k")), cx);
                assert!(!p.is_recording(SEARCH_SHORTCUT_KEY));
            });
            assert_eq!(value(cx).as_deref(), Some("ctrl+shift+k"));
            // Esc leaves the shortcut as it is.
            panel.update(cx, |p, cx| {
                p.start_recording(SEARCH_SHORTCUT_KEY, cx);
                p.handle(interpret(&ks("escape")), cx);
            });
            assert_eq!(value(cx).as_deref(), Some("ctrl+shift+k"));
            stores
                .settings
                .update(cx, |s, cx| s.reset(SEARCH_SHORTCUT_KEY, cx));
            assert_eq!(value(cx).as_deref(), Some("ctrl+p"));
        });
        vcx.run_until_parked();
        let sent: Vec<_> = calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == "settings.set")
            .map(|(_, p)| p["value"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(sent, ["ctrl+shift+k", "ctrl+p"]);
    }

    #[test]
    fn definitions_have_defaults() {
        for d in &DEFINITIONS {
            assert!(default_shortcut(d.key).is_some(), "{}", d.key);
        }
    }
}
