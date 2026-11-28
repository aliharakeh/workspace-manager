//! `env-provider-editor.tsx`: the dynamic environment script of a config set
//! (or of a workspace shared set): configure it, run it, stop it.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px,
};
use wm_api::types::EnvProvider;

use super::secret::set_text;
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;

/// What the Save of the dialog sends, from its raw inputs.
pub fn provider_from_inputs(
    command: &str,
    directory: &str,
    timeout: &str,
) -> Result<EnvProvider, &'static str> {
    let timeout = timeout
        .trim()
        .parse::<i64>()
        .map_err(|_| "Timeout must be a number of seconds")?;
    Ok(EnvProvider {
        command: command.to_string(),
        directory: directory.to_string(),
        timeout,
    })
}

pub struct EnvProviderEditor {
    stores: Stores,
    shared: bool,
    set_id: i64,
    saved_command: String,
    busy: bool,
    loaded: bool,
    running: bool,
}

impl EnvProviderEditor {
    pub fn new(stores: Stores, shared: bool, set_id: i64, cx: &mut Context<Self>) -> Self {
        let editor = Self {
            stores,
            shared,
            set_id,
            saved_command: String::new(),
            busy: true,
            loaded: false,
            running: false,
        };
        let (api, shared, id) = (editor.stores.api.clone(), shared, set_id);
        cx.spawn(async move |this, cx| {
            let result = api.env_provider().get(shared, id).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(p) => {
                        this.saved_command = p.command.trim().to_string();
                        this.loaded = true;
                    }
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to load script", cx),
                }
                cx.notify();
            });
        })
        .detach();
        editor
    }

    fn saved(&mut self, command: &str, cx: &mut Context<Self>) {
        self.saved_command = command.trim().to_string();
        cx.notify();
    }

    fn run_now(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.running = true;
        cx.notify();
        let (api, shared, id) = (self.stores.api.clone(), self.shared, self.set_id);
        cx.spawn(async move |this, cx| {
            let result = api.env_provider().run(shared, id).await;
            let _ = this.update(cx, |this, cx| {
                this.running = false;
                this.busy = false;
                match result {
                    Ok(_) => this
                        .stores
                        .toast_success("Dynamic values refreshed and saved to the variables.", cx),
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to run the script", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_now(&mut self, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        cx.spawn(async move |this, cx| {
            if let Err(e) = api.env_provider().stop().await {
                let _ = this.update(cx, |this, cx| {
                    this.stores
                        .toast_error(&e.message, "Failed to stop the script", cx)
                });
            }
        })
        .detach();
    }

    fn configure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.entity().downgrade();
        let (stores, shared, set_id) = (self.stores.clone(), self.shared, self.set_id);
        let dialog = cx.new(|cx| ProviderDialog::new(stores, shared, set_id, editor, window, cx));
        let focus = gpui::Focusable::focus_handle(dialog.read(cx).command.read(cx), cx);
        dialogs::open_view_dialog(
            window,
            cx,
            Some("Dynamic environment script".into()),
            px(672.),
            dialog,
            Some(focus),
        );
    }
}

impl Render for EnvProviderEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_stop = self.busy && self.loaded && self.running;
        h_flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(if show_stop {
                Button::new("env-provider-stop")
                    .outline()
                    .label("Stop script")
                    .on_click(cx.listener(|this, _, _, cx| this.stop_now(cx)))
            } else {
                Button::new("env-provider-run")
                    .outline()
                    .label("Run script now")
                    .disabled(self.busy || !self.loaded || self.saved_command.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.run_now(cx)))
            })
            .child(
                Button::new("env-provider-configure")
                    .outline()
                    .label("Configure script")
                    .disabled(self.busy || !self.loaded)
                    .on_click(cx.listener(|this, _, window, cx| this.configure(window, cx))),
            )
    }
}

struct ProviderDialog {
    stores: Stores,
    shared: bool,
    set_id: i64,
    editor: WeakEntity<EnvProviderEditor>,
    command: Entity<InputState>,
    directory: Entity<InputState>,
    timeout: Entity<InputState>,
    /// A per-app script has no directory input; its stored value is sent back.
    kept_directory: String,
    busy: bool,
    loaded: bool,
    help_open: bool,
}

impl ProviderDialog {
    fn new(
        stores: Stores,
        shared: bool,
        set_id: i64,
        editor: WeakEntity<EnvProviderEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let command = crate::ui::text_input(window, cx, "node scripts/runtime-env.mjs", "");
        let directory = crate::ui::text_input(window, cx, "", "");
        let timeout = crate::ui::text_input(window, cx, "", "30");
        // Fresh from the daemon on every open.
        let api = stores.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = api.env_provider().get(shared, set_id).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(p) => {
                        set_text(&this.command, &p.command, window, cx);
                        set_text(&this.directory, &p.directory, window, cx);
                        set_text(&this.timeout, &p.timeout.to_string(), window, cx);
                        this.kept_directory = p.directory;
                        this.loaded = true;
                    }
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to load script", cx),
                }
                cx.notify();
            });
        })
        .detach();
        Self {
            stores,
            shared,
            set_id,
            editor,
            command,
            directory,
            timeout,
            kept_directory: String::new(),
            busy: true,
            loaded: false,
            help_open: false,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = input_value(&self.command, cx);
        let directory = if self.shared {
            input_value(&self.directory, cx)
        } else {
            self.kept_directory.clone()
        };
        let body = match provider_from_inputs(&command, &directory, &input_value(&self.timeout, cx))
        {
            Ok(b) => b,
            Err(msg) => {
                self.stores.toast_error(msg, "", cx);
                return;
            }
        };
        self.busy = true;
        cx.notify();
        let (api, shared, id) = (self.stores.api.clone(), self.shared, self.set_id);
        cx.spawn_in(window, async move |this, cx| {
            let result = api.env_provider().save(shared, id, &body).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        this.editor.update(cx, |e, cx| e.saved(&command, cx)).ok();
                        dialogs::close(window, cx);
                        this.stores.toast_success("Dynamic environment saved", cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to save", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn labelled(
    label: &'static str,
    input: impl IntoElement,
    help: &'static str,
    muted: gpui::Hsla,
) -> impl IntoElement {
    v_flex()
        .gap_1p5()
        .child(div().text_sm().font_medium().child(label))
        .child(input)
        .child(div().text_xs().text_color(muted).child(help))
}

impl Render for ProviderDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let off = self.busy || !self.loaded;
        let what = if self.shared {
            "workspace shared"
        } else {
            "app"
        };
        let muted = theme.muted_foreground;
        let help = if self.help_open {
            Some(
                v_flex()
                    .gap_3()
                    .mt_3()
                    .text_sm()
                    .text_color(muted)
                    .child(div().child(
                        "Print a JSON object of string values to stdout. All returned keys are merged into the runtime environment; matching keys are overwritten.",
                    ))
                    .child(
                        div()
                            .p_3()
                            .rounded(px(6.))
                            .bg(theme.muted)
                            .text_xs()
                            .text_color(theme.foreground)
                            .font_family(theme.mono_font_family.clone())
                            .child(
                                "{\"API_TOKEN\":\"fresh-token\",\"API_URL\":\"https://api.example.test\"}",
                            ),
                    )
                    .child(div().child(
                        "App starts use the latest successful result. Running apps keep their current values. Run shared scripts before app scripts that depend on them. App output overrides matching runtime keys.",
                    ))
                    .child(div().child(
                        "Results are cleared when the daemon restarts. Run the script again afterward.",
                    )),
            )
        } else {
            None
        };
        v_flex()
            .gap_4()
            .child(div().text_sm().text_color(muted).child(format!(
                "Manually refresh {what} variables with a script. Save your settings, then choose Run script now."
            )))
            .child(labelled(
                "Script command",
                Input::new(&self.command).disabled(off),
                "Leave empty to disable the script. Use private variables for credentials.",
                muted,
            ))
            .when(self.shared, |d| {
                d.child(labelled(
                    "Working directory",
                    Input::new(&self.directory).disabled(off),
                    "Optional. Absolute, or relative to the project folder of the first linked app. Empty uses that folder.",
                    muted,
                ))
            })
            .child(labelled(
                "Timeout (seconds)",
                Input::new(&self.timeout).disabled(off),
                "1–600 seconds.",
                muted,
            ))
            .child(
                v_flex()
                    .p_3()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .id("provider-help-toggle")
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .text_sm()
                            .font_medium()
                            .child(Icon::new(if self.help_open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            }))
                            .child("Output format and usage")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.help_open = !this.help_open;
                                cx.notify();
                            })),
                    )
                    .children(help),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("provider-cancel")
                            .outline()
                            .label("Cancel")
                            .disabled(self.busy)
                            .on_click(|_, window, cx| dialogs::close(window, cx)),
                    )
                    .child(
                        Button::new("provider-save")
                            .primary()
                            .label(if self.busy && self.loaded {
                                "Saving…"
                            } else {
                                "Save changes"
                            })
                            .disabled(off)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_become_a_provider() {
        let p = provider_from_inputs("node x.mjs", "", " 45 ").unwrap();
        assert_eq!(p.command, "node x.mjs");
        assert_eq!(p.timeout, 45);
        assert!(provider_from_inputs("", "", "abc").is_err());
        assert!(provider_from_inputs("", "", "").is_err());
    }
}
