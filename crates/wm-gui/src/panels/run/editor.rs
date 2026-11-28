//! The editor of one run configuration (`CommandConfigPanel`): name,
//! readiness detection, execution mode and the list of commands, with the
//! package.json script picker, Save and Save & run.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Entity, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, px,
};
use wm_api::types::{PackageScript, RunConfig};

use super::logic::{self, Draft, DraftCommand};
use crate::state::{AppStoreEvent, Stores};
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenu, PopupMenuItem};

struct CmdRow {
    label: Entity<InputState>,
    command: Entity<InputState>,
    _subs: Vec<Subscription>,
}

pub struct CommandConfigPanel {
    stores: Stores,
    app_id: i64,
    kind: String,
    /// The configuration is being run (everything is read-only).
    running: bool,
    /// Some run is going, so Save & run is unavailable.
    any_running: bool,
    name: Entity<InputState>,
    detect_ready: bool,
    mode: String,
    rows: Vec<CmdRow>,
    original: Option<Draft>,
    scripts: Vec<PackageScript>,
    query: Entity<InputState>,
    loading: bool,
    load_error: Option<String>,
    saving: bool,
    _subs: Vec<Subscription>,
}

impl CommandConfigPanel {
    pub fn new(
        stores: Stores,
        app_id: i64,
        kind: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = text_input(window, cx, "", "");
        let query = text_input(window, cx, "Search label or command…", "");
        let subs = vec![
            cx.subscribe(&name, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&query, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            // Another client changed the configuration: take it unless there
            // are unsaved edits.
            cx.subscribe_in(
                &stores.apps,
                window,
                |this, _, ev: &AppStoreEvent, window, cx| {
                    if let AppStoreEvent::AppDataChanged { entity } = ev
                        && entity == "runConfig"
                        && !this.loading
                        && !this.is_dirty(cx)
                    {
                        this.load(window, cx);
                    }
                },
            ),
        ];
        let mut panel = Self {
            stores,
            app_id,
            kind,
            running: false,
            any_running: false,
            name,
            detect_ready: false,
            mode: "parallel".into(),
            rows: Vec::new(),
            original: None,
            scripts: Vec::new(),
            query,
            loading: true,
            load_error: None,
            saving: false,
            _subs: subs,
        };
        panel.load(window, cx);
        panel.load_scripts(cx);
        panel
    }

    #[cfg(test)]
    pub fn draft_for_test(&self, cx: &gpui::App) -> Draft {
        self.draft(cx)
    }

    /// Renames the configuration and appends an empty command.
    #[cfg(test)]
    pub fn edit_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.name
            .update(cx, |s, cx| s.set_value("Dev edited", window, cx));
        self.add_command("", "", window, cx);
    }

    #[cfg(test)]
    pub fn fill_new_command_for_test(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self.rows.last() {
            row.command
                .update(cx, |s, cx| s.set_value(command.to_string(), window, cx));
        }
    }

    #[cfg(test)]
    pub fn save_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save(false, window, cx);
    }

    /// Set by the parent on every render.
    pub fn set_running(&mut self, running: bool, any_running: bool) {
        self.running = running;
        self.any_running = any_running;
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        let (app_id, kind) = (self.app_id, self.kind.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = api.run_config().get(app_id, &kind).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                match result {
                    Ok(config) => this.accept(&config, window, cx),
                    Err(e) => {
                        this.load_error = Some(if e.message.is_empty() {
                            "Failed to load configuration".into()
                        } else {
                            e.message
                        })
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_scripts(&mut self, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        let app_id = self.app_id;
        cx.spawn(async move |this, cx| {
            // The picker is a shortcut only; manual entry always works.
            if let Ok(result) = api.package_scripts().list(app_id).await {
                let _ = this.update(cx, |this, cx| {
                    this.scripts = result.scripts;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Replaces the draft with a stored configuration (`acceptConfig`).
    fn accept(&mut self, config: &RunConfig, window: &mut Window, cx: &mut Context<Self>) {
        let draft = Draft::from_config(config);
        self.name
            .update(cx, |s, cx| s.set_value(draft.name.clone(), window, cx));
        self.detect_ready = draft.detect_ready;
        self.mode = draft.mode.clone();
        self.rows = draft
            .commands
            .iter()
            .map(|c| self.make_row(c, window, cx))
            .collect();
        self.original = Some(draft);
    }

    fn make_row(&self, c: &DraftCommand, window: &mut Window, cx: &mut Context<Self>) -> CmdRow {
        let label = text_input(window, cx, "Label", &c.label);
        let command = text_input(window, cx, "e.g. npm run dev", &c.command);
        let subs = [&label, &command]
            .into_iter()
            .map(|e| {
                cx.subscribe(e, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .collect();
        CmdRow {
            label,
            command,
            _subs: subs,
        }
    }

    fn draft(&self, cx: &gpui::App) -> Draft {
        Draft {
            name: input_value(&self.name, cx),
            detect_ready: self.detect_ready,
            mode: self.mode.clone(),
            commands: self
                .rows
                .iter()
                .map(|r| DraftCommand {
                    label: input_value(&r.label, cx),
                    command: input_value(&r.command, cx),
                })
                .collect(),
        }
    }

    /// Whether there are unsaved edits.
    pub fn is_dirty(&self, cx: &gpui::App) -> bool {
        !self.loading && self.original.as_ref().is_some_and(|o| *o != self.draft(cx))
    }

    fn add_command(
        &mut self,
        command: &str,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self.make_row(
            &DraftCommand {
                label: label.into(),
                command: command.into(),
            },
            window,
            cx,
        );
        self.rows.push(row);
        cx.notify();
    }

    fn apply_script(
        &mut self,
        ix: usize,
        script: &PackageScript,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows.get(ix) else { return };
        let mut cmd = DraftCommand {
            label: input_value(&row.label, cx),
            command: input_value(&row.command, cx),
        };
        logic::apply_script(&mut cmd, script);
        row.label
            .update(cx, |s, cx| s.set_value(cmd.label, window, cx));
        row.command
            .update(cx, |s, cx| s.set_value(cmd.command, window, cx));
        cx.notify();
    }

    fn confirm_remove(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix) else { return };
        let cmd = DraftCommand {
            label: input_value(&row.label, cx),
            command: input_value(&row.command, cx),
        };
        let this = cx.entity();
        let key = (row.label.entity_id(), row.command.entity_id());
        dialogs::confirm(
            window,
            cx,
            "Remove command?",
            logic::remove_description(&cmd),
            "Remove",
            true,
            move |_, cx| {
                this.update(cx, |this, cx| {
                    this.rows
                        .retain(|r| (r.label.entity_id(), r.command.entity_id()) != key);
                    cx.notify();
                });
            },
        );
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.saving = true;
        cx.notify();
        let api = self.stores.api.clone();
        let app_id = self.app_id;
        cx.spawn(async move |this, cx| {
            let result = api.runner().stop(app_id).await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(st) => {
                        this.stores.runner.update(cx, |r, cx| r.on_status(st, cx));
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to stop", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let body = match self.draft(cx).to_save_input() {
            Ok(b) => b,
            Err(msg) => {
                self.stores.toast_error(msg, "", cx);
                return;
            }
        };
        self.saving = true;
        cx.notify();
        let api = self.stores.api.clone();
        let (app_id, kind) = (self.app_id, self.kind.clone());
        cx.spawn_in(window, async move |this, cx| {
            let saved = api.run_config().save(app_id, &kind, &body).await;
            let started = match (&saved, run) {
                (Ok(_), true) => Some(api.runner().start(app_id, &kind, 0).await),
                _ => None,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match saved {
                    Ok(config) => {
                        this.accept(&config, window, cx);
                        this.stores
                            .runner
                            .update(cx, |r, cx| r.reload_run_configs(app_id, cx));
                        match started {
                            Some(Ok(st)) => {
                                this.stores.runner.update(cx, |r, cx| r.on_status(st, cx))
                            }
                            Some(Err(e)) => {
                                this.stores.toast_error(&e.message, "Failed to save", cx)
                            }
                            None => this.stores.toast_success("Run configuration saved", cx),
                        }
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to save", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The package.json script menu of a button; `on_pick` gets the script.
    fn script_menu(
        &self,
        scripts: Vec<PackageScript>,
        on_pick: impl Fn(&PackageScript, &mut Window, &mut gpui::App) + Clone + 'static,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        move |menu, _, _| {
            let mut menu = menu.label("package.json scripts");
            for script in &scripts {
                let s = script.clone();
                let on_pick = on_pick.clone();
                menu = menu.item(
                    PopupMenuItem::new(format!("{}   {}", script.name, script.script))
                        .on_click(move |_, window, cx| on_pick(&s, window, cx)),
                );
            }
            menu
        }
    }
}

impl Render for CommandConfigPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.loading {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading…")
                .into_any_element();
        }
        if let Some(err) = &self.load_error {
            return div()
                .text_sm()
                .text_color(theme.danger)
                .child(SharedString::from(err.clone()))
                .into_any_element();
        }

        let editable = !self.running && !self.saving;
        let query = input_value(&self.query, cx);
        let drafts: Vec<DraftCommand> = self.draft(cx).commands;
        let visible: Vec<usize> = (0..self.rows.len())
            .filter(|&i| logic::command_matches(&drafts[i], &query))
            .collect();
        let total = self.rows.len();
        let has_scripts = !self.scripts.is_empty();
        let name_now = input_value(&self.name, cx);

        let running_bar = self.running.then(|| {
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .text_sm()
                        .child(SharedString::from(format!("Running {name_now}"))),
                )
                .child(
                    Button::new("cmd-stop")
                        .danger()
                        .icon(IconName::Square)
                        .label("Stop")
                        .disabled(self.saving)
                        .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                )
        });

        let mode_buttons = h_flex()
            .gap_2()
            .child(
                Button::new("mode-parallel")
                    .outline()
                    .label("Parallel")
                    .selected(self.mode == "parallel")
                    .disabled(!editable)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mode = "parallel".into();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("mode-sequential")
                    .outline()
                    .label("Sequential")
                    .selected(self.mode == "sequential")
                    .disabled(!editable)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mode = "sequential".into();
                        cx.notify();
                    })),
            );

        let search = (total > 0).then(|| {
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div().max_w(px(384.)).flex_1().child(
                        Input::new(&self.query)
                            .prefix(Icon::new(IconName::Search).size(px(16.)))
                            .cleanable(true)
                            .aria_label("Search commands"),
                    ),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child(
                    SharedString::from(format!("{} of {}", visible.len(), total)),
                ))
        });

        let list = if visible.is_empty() {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(if total == 0 {
                    SharedString::from("Add a command below to get started.")
                } else {
                    SharedString::from(format!("No commands match “{}”.", query.trim()))
                })
                .into_any_element()
        } else {
            let this = cx.entity();
            v_flex()
                .gap_2()
                .children(visible.iter().enumerate().map(|(pos, &ix)| {
                    let row = &self.rows[ix];
                    let this_pick = this.clone();
                    let this_remove = cx.entity();
                    h_flex()
                        .gap_2()
                        .items_center()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .p_3()
                        .child(
                            div()
                                .w(px(24.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from((pos + 1).to_string())),
                        )
                        .child(
                            div().w(px(160.)).flex_shrink_0().child(
                                Input::new(&row.label)
                                    .disabled(!editable)
                                    .aria_label(format!("Command {} label", pos + 1)),
                            ),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&row.command)
                                    .disabled(!editable)
                                    .aria_label(format!("Command {}", pos + 1)),
                            ),
                        )
                        .when(has_scripts, |d| {
                            d.child(
                                Button::new(("cmd-script", ix))
                                    .ghost()
                                    .icon(IconName::Terminal)
                                    .tooltip("Use a package.json script")
                                    .disabled(!editable)
                                    .dropdown_menu(self.script_menu(
                                        self.scripts.clone(),
                                        move |script, window, cx| {
                                            let script = script.clone();
                                            this_pick.update(cx, |this, cx| {
                                                this.apply_script(ix, &script, window, cx)
                                            });
                                        },
                                    )),
                            )
                        })
                        .child(
                            Button::new(("cmd-remove", ix))
                                .ghost()
                                .icon(IconName::Trash)
                                .tooltip("Remove command")
                                .disabled(!editable)
                                .on_click(move |_, window, cx| {
                                    this_remove
                                        .update(cx, |this, cx| this.confirm_remove(ix, window, cx))
                                }),
                        )
                }))
                .into_any_element()
        };

        let this_add = cx.entity();
        let actions = h_flex()
            .flex_wrap()
            .gap_2()
            .child(
                Button::new("cmd-add")
                    .outline()
                    .icon(IconName::Plus)
                    .label("Add command")
                    .disabled(!editable)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.add_command("", "", window, cx)),
                    ),
            )
            .when(has_scripts, |d| {
                d.child(
                    Button::new("cmd-add-script")
                        .outline()
                        .icon(IconName::Terminal)
                        .label("Add from package.json")
                        .disabled(!editable)
                        .dropdown_menu(self.script_menu(
                            self.scripts.clone(),
                            move |script, window, cx| {
                                let script = script.clone();
                                this_add.update(cx, |this, cx| {
                                    this.add_command(&script.command, &script.name, window, cx)
                                });
                            },
                        )),
                )
            })
            .child(
                Button::new("cmd-save")
                    .primary()
                    .label(if self.saving {
                        "Saving…"
                    } else {
                        "Save configuration"
                    })
                    .disabled(!editable)
                    .on_click(cx.listener(|this, _, window, cx| this.save(false, window, cx))),
            );

        let save_run = (!self.running).then(|| {
            Button::new("cmd-save-run")
                .success()
                .icon(IconName::Play)
                .label("Save & run")
                .disabled(self.saving || self.any_running || total == 0)
                .on_click(cx.listener(|this, _, window, cx| this.save(true, window, cx)))
        });

        v_flex()
            .gap_4()
            .when_some(running_bar, |d, b| d.child(b))
            .child(
                v_flex()
                    .gap_4()
                    .child(crate::ui::field(
                        "Name",
                        Input::new(&self.name).disabled(!editable),
                    ))
                    .child(
                        Checkbox::new("run-detect-ready")
                            .label("Detect ready URLs and idle activity")
                            .checked(self.detect_ready)
                            .disabled(!editable)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.detect_ready = *checked;
                                cx.notify();
                            })),
                    )
                    .child(crate::ui::field(
                        "Execution mode",
                        v_flex().gap_1p5().child(mode_buttons).child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(logic::mode_hint(&self.mode)),
                        ),
                    ))
                    .when_some(search, |d, s| d.child(s))
                    .child(list)
                    .child(actions),
            )
            .when_some(save_run, |d, b| d.child(div().self_start().child(b)))
            .into_any_element()
    }
}
