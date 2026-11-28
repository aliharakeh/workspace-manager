//! `script-run-buttons.tsx` (`ScriptRunButton`, labelled variant): runs the
//! dynamic script of a set and saves its output as variables. Shown only
//! while the set has a script; while it runs the same button stops it.

use gpui::{Context, IntoElement, Render, Window};

use crate::state::Stores;
use crate::ui::prelude::*;

pub struct ScriptRunButton {
    stores: Stores,
    shared: bool,
    set_id: i64,
    set_name: Option<String>,
    configured: bool,
    busy: bool,
}

pub fn label(shared: bool, set_name: Option<&str>) -> String {
    if shared {
        match set_name {
            Some(n) if !n.is_empty() => format!("Run linked script ({n})"),
            _ => "Run linked script".into(),
        }
    } else {
        "Run script".into()
    }
}

impl ScriptRunButton {
    pub fn new(
        stores: Stores,
        shared: bool,
        set_id: i64,
        set_name: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let b = Self {
            stores,
            shared,
            set_id,
            set_name,
            configured: false,
            busy: false,
        };
        b.load(cx);
        b
    }

    pub fn set_id(&self) -> i64 {
        self.set_id
    }

    /// Re-reads whether the set has a script (after a write to the set).
    pub fn load(&self, cx: &mut Context<Self>) {
        let (api, shared, id) = (self.stores.api.clone(), self.shared, self.set_id);
        cx.spawn(async move |this, cx| {
            let result = api.env_provider().get(shared, id).await;
            let _ = this.update(cx, |this, cx| {
                this.configured = result
                    .map(|p| !p.command.trim().is_empty())
                    .unwrap_or(false);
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
                        this.stores
                            .toast_error(&e.message, "Failed to stop the script", cx)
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
                    Ok(_) => this.stores.toast_success(
                        if shared {
                            "Linked script ran; variables refreshed"
                        } else {
                            "Script ran; variables refreshed"
                        },
                        cx,
                    ),
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to run the script", cx),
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
        let text = if self.busy {
            "Stop script".to_string()
        } else {
            label(self.shared, self.set_name.as_deref())
        };
        let hint = if self.busy {
            "Stop the running script"
        } else if self.shared {
            "Run the script of the linked shared config set and refresh its variables"
        } else {
            "Run this config set's script and refresh its variables"
        };
        Button::new("script-run")
            .outline()
            .small()
            .icon(if self.busy {
                IconName::Square
            } else if self.shared {
                IconName::CloudDownload
            } else {
                IconName::Zap
            })
            .label(text)
            .tooltip(hint)
            .on_click(cx.listener(|this, _, _, cx| this.click(cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(label(true, Some("Prod")), "Run linked script (Prod)");
        assert_eq!(label(true, None), "Run linked script");
        assert_eq!(label(false, Some("x")), "Run script");
    }
}
