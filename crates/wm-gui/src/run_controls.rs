//! The run/stop/restart buttons of an app (`app-run-controls.tsx`), used in
//! the sidebar, on app cards, in the app header and in the run panel.

use gpui::prelude::FluentBuilder as _;
use gpui::{App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window};

use crate::route::AppTab;
use crate::state::{RunAction, Stores};
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem, Tone};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunVariant {
    /// The run button shows the configuration's name.
    Default,
    /// Sidebar rows: tiny ghost icon buttons.
    Compact,
    /// Icon-only buttons.
    Icon,
}

#[derive(IntoElement)]
pub struct RunControls {
    id: SharedString,
    app_id: i64,
    variant: RunVariant,
    /// Switch to the Logs tab once a run is going (what the app header and the
    /// run panel do with the started status).
    go_logs: bool,
}

impl RunControls {
    pub fn new(id: impl Into<SharedString>, app_id: i64) -> Self {
        Self {
            id: id.into(),
            app_id,
            variant: RunVariant::Default,
            go_logs: false,
        }
    }

    pub fn variant(mut self, v: RunVariant) -> Self {
        self.variant = v;
        self
    }

    pub fn go_logs(mut self) -> Self {
        self.go_logs = true;
        self
    }
}

impl RenderOnce for RunControls {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let stores = cx.global::<Stores>().clone();
        let app_id = self.app_id;
        stores
            .runner
            .update(cx, |r, cx| r.ensure_run_configs(app_id, cx));
        let runner = stores.runner.read(cx);
        let running = runner.is_running(app_id);
        let busy = runner.busy.contains(&app_id);
        // Borrowed, not cloned: this renders once per sidebar row and card.
        let entry = runner.run_configs.get(&app_id);
        let configs: &[wm_api::types::RunConfig] = entry.map_or(&[], |e| &e.configs);
        let loading = !entry.is_some_and(|e| e.loaded);
        let error = entry.and_then(|e| e.error.as_ref());
        // Same choice as `RunnerStore::selected_run_config`, without cloning
        // the configuration and its commands.
        let selected = entry.and_then(|_| {
            crate::state::choose_run_config(configs, stores.local.read(cx).run_config(app_id))
        });
        let selected_name: Option<SharedString> = selected.map(|s| s.name.clone().into());
        let selected_empty = selected.is_some_and(|s| s.commands.is_empty());
        let compact = self.variant == RunVariant::Compact;
        let icon_only = compact || running || selected.is_none();
        let label = if running {
            "Stop".to_string()
        } else if let Some(s) = selected {
            format!("Run {}", s.name)
        } else {
            "Add a run configuration first".to_string()
        };
        let title = error.cloned().unwrap_or(label);
        let disabled = busy
            || (!running && (loading || selected.is_none() || error.is_some() || selected_empty));
        // The dropdown only needs keys and names, not the commands.
        let choices: Option<Vec<(String, String)>> = (!running && !configs.is_empty()).then(|| {
            configs
                .iter()
                .map(|c| (c.kind.clone(), c.name.clone()))
                .collect()
        });
        let chosen = selected.map(|s| s.kind.clone());

        let go_logs = self.go_logs;
        let on_run = {
            let stores = stores.clone();
            move |action: RunAction| {
                let stores = stores.clone();
                move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                    let task = stores
                        .runner
                        .update(cx, |r, cx| r.run_action(app_id, action, cx));
                    let stores = stores.clone();
                    cx.spawn(async move |cx| {
                        if let Some(st) = task.await
                            && st.running
                            && go_logs
                        {
                            cx.update(|cx| stores.go_tab(AppTab::Logs, cx));
                        }
                    })
                    .detach();
                }
            }
        };

        let main = Button::new(SharedString::from(format!("{}-0", self.id)))
            .icon(if running {
                IconName::Square
            } else {
                IconName::Play
            })
            .when(!icon_only, |b| b.label(selected_name.unwrap_or_default()))
            .when(compact, |b| b.ghost().xsmall())
            .when(!compact, |b| b.small())
            .when(!compact && running, |b| b.danger())
            .when(!compact && !running, |b| b.success())
            .when(compact && running, |b| b.danger())
            .disabled(disabled)
            .tooltip(title)
            .on_click(on_run(if running {
                RunAction::Stop
            } else {
                RunAction::Start
            }));

        let choose = choices.map(|configs| {
            let stores = stores.clone();
            Button::new(SharedString::from(format!("{}-1", self.id)))
                .icon(IconName::ChevronDown)
                .ghost()
                .when(compact, |b| b.xsmall())
                .when(!compact, |b| b.small())
                .disabled(busy || loading)
                .tooltip("Choose run configuration")
                .dropdown_menu(move |menu, _, _| {
                    let mut menu = menu;
                    for (kind, name) in &configs {
                        let stores = stores.clone();
                        let label = if chosen.as_deref() == Some(kind.as_str()) {
                            format!("{name} ✓")
                        } else {
                            name.clone()
                        };
                        let kind = kind.clone();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            stores
                                .runner
                                .update(cx, |r, cx| r.select_run_config(app_id, &kind, cx));
                        }));
                    }
                    menu
                })
        });

        let restart = (running && !compact).then(|| {
            Button::new(SharedString::from(format!("{}-2", self.id)))
                .icon(IconName::RefreshCw)
                .small()
                .disabled(busy)
                .tooltip("Restart this configuration")
                .on_click(on_run(RunAction::Reload))
        });

        h_flex()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .child(main)
            .children(choose)
            .children(restart)
    }
}

/// The tone of an app's state, for pills and dots.
pub fn tone_of(status: Option<&wm_api::types::StatusEvent>) -> Tone {
    crate::app_state::visual_state_of(status).into()
}
