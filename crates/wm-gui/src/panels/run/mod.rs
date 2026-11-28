//! Run panel (`run-configurations-panel.tsx`, `command-config-panel.tsx`,
//! `script-run-buttons.tsx`): the app's named run configurations and the
//! editor of the selected one (name, readiness detection, sequential or
//! parallel commands, package.json scripts, Save and Save & run).

mod editor;
pub mod logic;
pub mod script_buttons;
#[cfg(test)]
mod view_tests;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::RunConfig;

use super::{PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem};
use editor::CommandConfigPanel;
use script_buttons::AppScriptButtons;

pub static PANEL: PanelDef = PanelDef {
    id: "run",
    title: "Run config",
    icon: IconName::Play,
    placement: Placement::AppTab(AppTab::Run),
    build,
};

fn build(ctx: &PanelCtx, window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| RunPanel::new(ctx, window, cx)).into()
}

struct RunPanel {
    ctx: PanelCtx,
    /// The editor of the selected configuration, and the key it was built for.
    editor: Option<(String, Entity<CommandConfigPanel>)>,
    scripts: Option<Entity<AppScriptButtons>>,
    busy: bool,
    _subs: Vec<Subscription>,
}

impl RunPanel {
    fn new(ctx: PanelCtx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let app_id = ctx.app_id();
        ctx.stores
            .runner
            .update(cx, |r, cx| r.ensure_run_configs(app_id, cx));
        let subs = vec![
            cx.observe(&ctx.stores.runner, |_, _, cx| cx.notify()),
            cx.observe(&ctx.stores.local, |_, _, cx| cx.notify()),
        ];
        let scripts = ctx.app(cx).and_then(|a| a.active_config_set_id).map(|set| {
            let stores = ctx.stores.clone();
            cx.new(|cx| AppScriptButtons::new(stores, app_id, set, window, cx))
        });
        Self {
            ctx,
            editor: None,
            scripts,
            busy: false,
            _subs: subs,
        }
    }

    fn stores(&self) -> &Stores {
        &self.ctx.stores
    }

    fn dirty(&self, cx: &gpui::App) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|(_, e)| e.read(cx).is_dirty(cx))
    }

    fn select(&mut self, kind: &str, cx: &mut Context<Self>) {
        let app_id = self.ctx.app_id();
        self.stores()
            .runner
            .update(cx, |r, cx| r.select_run_config(app_id, kind, cx));
    }

    fn request_select(&mut self, kind: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty(cx) {
            let this = cx.entity();
            dialogs::confirm(
                window,
                cx,
                "Discard unsaved changes?",
                "Save your changes before switching to keep them.",
                "Discard changes",
                false,
                move |_, cx| {
                    this.update(cx, |this, cx| this.select(&kind, cx));
                },
            );
        } else {
            self.select(&kind, cx);
        }
    }

    fn open_create(
        &mut self,
        from: Option<RunConfig>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = from
            .as_ref()
            .map(|c| logic::duplicate_name(&c.name))
            .unwrap_or_default();
        let title = if from.is_some() {
            "Duplicate configuration"
        } else {
            "Add run configuration"
        };
        let input = text_input(window, cx, "", &name);
        let focus = gpui::Focusable::focus_handle(input.read(cx), cx);
        let panel = cx.entity();
        let stores = self.stores().clone();
        let app_id = self.ctx.app_id();
        let dialog = cx.new(|cx| CreateDialog::new(stores, app_id, from, input, panel, window, cx));
        dialogs::open_view_dialog(
            window,
            cx,
            Some(title.into()),
            px(448.),
            dialog,
            Some(focus),
        );
    }

    fn confirm_delete(&mut self, config: RunConfig, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        dialogs::confirm(
            window,
            cx,
            format!("Delete “{}”?", config.name),
            "This permanently deletes this configuration and its commands.",
            "Delete configuration",
            true,
            move |_, cx| {
                let kind = config.kind.clone();
                this.update(cx, |this, cx| this.delete(kind, cx));
            },
        );
    }

    fn delete(&mut self, kind: String, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        let stores = self.stores().clone();
        let app_id = self.ctx.app_id();
        cx.spawn(async move |this, cx| {
            let result = stores.api.run_config().delete(app_id, &kind).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(_) => this
                        .stores()
                        .runner
                        .update(cx, |r, cx| r.reload_run_configs(app_id, cx)),
                    Err(e) => {
                        this.stores()
                            .toast_error(&e.message, "Failed to delete configuration", cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_other(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        let stores = self.stores().clone();
        let app_id = self.ctx.app_id();
        cx.spawn(async move |this, cx| {
            let result = stores.api.runner().stop(app_id).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(st) => this.stores().runner.update(cx, |r, cx| r.on_status(st, cx)),
                    Err(e) => this.stores().toast_error(&e.message, "Failed to stop", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for RunPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stores = self.ctx.stores.clone();
        let app_id = self.ctx.app_id();
        let theme = cx.theme().clone();
        let runner = stores.runner.read(cx);
        let entry = runner.run_configs.get(&app_id).cloned().unwrap_or_default();
        let selected = runner.selected_run_config(app_id, cx);
        let status = runner.status_of(app_id).cloned();

        if !entry.loaded {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading configurations…")
                .into_any_element();
        }
        if let Some(err) = entry.error {
            return div()
                .text_sm()
                .text_color(theme.danger)
                .child(SharedString::from(err))
                .into_any_element();
        }

        let any_running = status.as_ref().is_some_and(|s| s.running);
        let active = status.as_ref().is_some_and(|s| {
            s.running
                && selected
                    .as_ref()
                    .is_some_and(|c| s.kind == c.kind && s.config_set_id == c.config_set_id)
        });
        let dirty = self.dirty(cx);

        // Keep the editor in step with the selection (React keys it on the kind).
        match (&selected, &self.editor) {
            (Some(c), Some((k, _))) if *k == c.kind => {}
            (Some(c), _) => {
                let (stores, kind) = (stores.clone(), c.kind.clone());
                let e =
                    cx.new(|cx| CommandConfigPanel::new(stores, app_id, kind.clone(), window, cx));
                self.editor = Some((kind, e));
            }
            (None, _) => self.editor = None,
        }
        if let Some((_, e)) = &self.editor {
            e.update(cx, |e, _| e.set_running(active, any_running));
        }

        let running_other = (any_running && !active).then(|| {
            let s = status.clone().unwrap_or_default();
            h_flex()
                .gap_3()
                .items_center()
                .child(div().text_sm().child(SharedString::from(format!(
                    "Running {}",
                    if s.config_name.is_empty() {
                        &s.kind
                    } else {
                        &s.config_name
                    }
                ))))
                .child(
                    Button::new("run-other-stop")
                        .danger()
                        .icon(IconName::Square)
                        .label("Stop")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.stop_other(cx))),
                )
        });

        let selector = selected.clone().map(|sel| {
            let this = cx.entity();
            let configs = entry.configs.clone();
            let current = sel.kind.clone();
            v_flex()
                .gap_1p5()
                .w(px(320.))
                .child(div().text_sm().font_medium().child("Run config"))
                .child(
                    Button::new("run-config-selector")
                        .outline()
                        .w_full()
                        .label(SharedString::from(sel.name.clone()))
                        .icon(IconName::ChevronDown)
                        .dropdown_menu(move |menu, _, _| {
                            let mut menu = menu;
                            for c in &configs {
                                let this = this.clone();
                                let kind = c.kind.clone();
                                let label = if c.kind == current {
                                    format!("{} ✓", c.name)
                                } else {
                                    c.name.clone()
                                };
                                let current = current.clone();
                                menu = menu.item(PopupMenuItem::new(label).on_click(
                                    move |_, window, cx| {
                                        if kind == current {
                                            return;
                                        }
                                        let kind = kind.clone();
                                        this.update(cx, |this, cx| {
                                            this.request_select(kind, window, cx)
                                        });
                                    },
                                ));
                            }
                            menu
                        }),
                )
        });

        let toolbar = h_flex()
            .flex_wrap()
            .items_end()
            .gap_2()
            .when_some(selector, |d, s| d.child(s))
            .child(
                Button::new("run-add")
                    .outline()
                    .icon(IconName::Plus)
                    .label("Add configuration")
                    .disabled(dirty)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_create(None, window, cx)),
                    ),
            )
            .when_some(selected.clone(), |d, sel| {
                let dup = sel.clone();
                let del = sel.clone();
                d.child(
                    Button::new("run-duplicate")
                        .outline()
                        .icon(IconName::Copy)
                        .label("Duplicate")
                        .disabled(dirty)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_create(Some(dup.clone()), window, cx)
                        })),
                )
                .child(
                    Button::new("run-delete")
                        .ghost()
                        .icon(IconName::Trash)
                        .tooltip("Delete configuration")
                        .disabled(active || self.busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirm_delete(del.clone(), window, cx)
                        })),
                )
            })
            .when_some(self.scripts.clone(), |d, s| d.child(s));

        let body = match &self.editor {
            Some((_, e)) => e.clone().into_any_element(),
            None => div()
                .rounded(px(10.))
                .border_1()
                .border_color(theme.border)
                .p_6()
                .child(empty_state(
                    Some(IconName::Terminal),
                    "No run configurations yet",
                    Some("Add a configuration with your own name and commands. Run its commands together or one after another."),
                    [],
                ))
                .into_any_element(),
        };

        v_flex()
            .gap_5()
            .when_some(running_other, |d, r| d.child(r))
            .child(toolbar)
            .child(body)
            .into_any_element()
    }
}

/// The Add / Duplicate dialog (`creating` in `RunConfigurationsPanel`).
struct CreateDialog {
    stores: Stores,
    app_id: i64,
    from: Option<RunConfig>,
    name: Entity<InputState>,
    panel: Entity<RunPanel>,
    busy: bool,
    _sub: Subscription,
}

impl CreateDialog {
    fn new(
        stores: Stores,
        app_id: i64,
        from: Option<RunConfig>,
        name: Entity<InputState>,
        panel: Entity<RunPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe_in(&name, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.create(window, cx);
            }
        });
        Self {
            stores,
            app_id,
            from,
            name,
            panel,
            busy: false,
            _sub: sub,
        }
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = input_value(&self.name, cx);
        if name.trim().is_empty() {
            self.stores
                .toast_error("Give the configuration a name", "", cx);
            return;
        }
        self.busy = true;
        cx.notify();
        let key = logic::new_custom_key();
        let body = logic::create_input(&name, self.from.as_ref());
        let (stores, app_id) = (self.stores.clone(), self.app_id);
        cx.spawn_in(window, async move |this, cx| {
            let result = stores.api.run_config().save(app_id, &key, &body).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        this.stores
                            .runner
                            .update(cx, |r, cx| r.reload_run_configs(app_id, cx));
                        this.panel.update(cx, |p, cx| p.select(&key, cx));
                        this.stores.toast_success("Run configuration created", cx);
                        dialogs::close(window, cx);
                    }
                    Err(e) => {
                        this.stores
                            .toast_error(&e.message, "Failed to create configuration", cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for CreateDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Choose a name such as Development, Tests, or Install dependencies."),
            )
            .child(crate::ui::field("Name", Input::new(&self.name)))
            .child(
                Button::new("run-create")
                    .primary()
                    .w_full()
                    .label(if self.busy {
                        "Creating…"
                    } else {
                        "Create configuration"
                    })
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
            )
    }
}
